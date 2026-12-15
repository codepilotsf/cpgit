//! Durable URL-import intent; credentials live only in bounded process memory.
use crate::{
    api::Reply,
    config::Config,
    git, id, jobs, now,
    policy::{Core, Shared},
    store::{self, Caller},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    time::Duration,
};

// Deliberately no Debug/Serialize: never log or persist these fields.
pub struct Credentials {
    pub username: String,
    pub token: String,
    pub expires: i64,
}
impl Credentials {
    fn parse(body: &Value) -> Result<Self> {
        let username = body
            .get("username")
            .map(|v| v.as_str().context("invalid_input"))
            .transpose()?
            .unwrap_or("git");
        let token = body
            .get("token")
            .map(|v| v.as_str().context("invalid_input"))
            .transpose()?
            .unwrap_or("");
        ensure!(
            username.len() <= 256
                && token.len() <= 8192
                && !username.chars().any(char::is_control)
                && !token.chars().any(char::is_control),
            "invalid_input"
        );
        Ok(Self {
            username: if username.is_empty() {
                "git".into()
            } else {
                username.into()
            },
            token: token.into(),
            expires: now() + 900,
        })
    }
}

pub fn source_url(raw: &str) -> Result<url::Url> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 2048
            && !raw.chars().any(char::is_control)
            && !raw.contains('\\'),
        "invalid_source_url"
    );
    let url = url::Url::parse(raw).map_err(|_| anyhow::anyhow!("invalid_source_url"))?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.host_str().is_some()
            && url.port_or_known_default().is_some_and(|p| p > 0)
            && url.path() != "/",
        "invalid_source_url"
    );
    // URL parser normalizes numeric, escaped and internationalized hosts before
    // the worker checks every resolved address. Userinfo and signed URLs are not retained.
    Ok(url)
}

pub fn request(
    core: &mut Core,
    caller: &Caller,
    body: &Value,
    retry: Option<(&str, i64)>,
    correlation: &str,
) -> Result<Reply> {
    ensure!(caller.admin, "forbidden");
    ensure!(core.cfg.fetch_socket.is_some(), "url_import_unavailable");
    core.import_credentials.retain(|_, c| c.expires > now());
    ensure!(core.import_credentials.len() < core.cfg.max_uploads, "busy");
    let credentials = Credentials::parse(body)?;
    let (op, repo, url, clone_name) = if let Some((op, version)) = retry {
        let row: Option<(String, String, String)> = core.db.query_row("SELECT u.repository_id,u.source_url,o.status FROM url_imports u JOIN operations o ON o.id=u.operation_id WHERE u.operation_id=?", [op], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let (repo_id, url, status) = row.context("not_found")?;
        let repo = core.caller_access(caller, &repo_id, true)?;
        ensure!(repo.version == version, "version_conflict");
        ensure!(
            status == "failed"
                && repo.state != "purged"
                && !store::purge_fence(&core.db, &repo_id)?,
            "conflict"
        );
        core.db.execute("UPDATE operations SET status='pending',phase='retry_requested',error=NULL,updated_at=? WHERE id=?",params![now(), op])?;
        core.db.execute("UPDATE repositories SET state='provisioning',barrier='all',version=version+1 WHERE id=?",[&repo_id])?;
        (op.to_owned(), repo_id, url, Value::Null)
    } else {
        let url = source_url(body["source_url"].as_str().context("invalid_input")?)?.to_string();
        let name = body["name"].as_str().context("invalid_input")?;
        crate::label(name).map_err(|_| anyhow::anyhow!("invalid_input"))?;
        let quota = core.cfg.default_repository_bytes;
        git::capacity(
            &core.cfg,
            core.reserved(),
            quota.min(core.cfg.max_receive_pack_bytes).saturating_mul(6),
        )?;
        let repo = id();
        let op = id();
        core.db.execute("INSERT INTO repositories(id,name,state,barrier,default_branch,object_format,quota_bytes,created_at) VALUES(?,?,'provisioning','all','main','sha1',?,?)",params![repo,name,quota as i64,now()])?;
        let clone_name = store::reserve_clone_name(
            &core.db,
            &repo,
            name,
            body.get("clone_name")
                .map(|v| v.as_str().context("invalid_input"))
                .transpose()?,
        )?;
        core.db.execute(
            "INSERT INTO memberships VALUES(?,?,'admin')",
            params![repo, caller.user_id],
        )?;
        crate::api::operation_insert(core, &op, "url-import", &repo, "queued")?;
        core.db.execute("INSERT INTO url_imports(operation_id,repository_id,source_url,actor,actor_version,created_at) VALUES(?,?,?,?,(SELECT version FROM users WHERE id=?),?)",params![op,repo,url,caller.user_id,caller.user_id,now()])?;
        (op, repo, url, json!(clone_name))
    };
    // A retry is authorized by the current administrator, not the former actor.
    core.db.execute("UPDATE url_imports SET actor=?,actor_version=(SELECT version FROM users WHERE id=?) WHERE operation_id=?",params![caller.user_id,caller.user_id,op])?;
    store::bump(&core.db)?;
    store::audit(
        &core.db,
        &caller.user_id,
        "import.url",
        &repo,
        "intent",
        correlation,
        json!({"operation_id":op,"source_host":source_url(&url)?.host_str()}),
    )?;
    // manage_as commits after this returns. A rollback leaves only an expiring,
    // unreachable memory entry; no runnable intent or credential survives it.
    core.import_credentials.insert(op.clone(), credentials);
    Ok(Reply(
        202,
        json!({"operation_id":op,"repository_id":repo,"clone_name":clone_name,"state":"provisioning"}),
    ))
}

fn connect(cfg: &Config) -> Result<UnixStream> {
    let path = cfg
        .fetch_socket
        .as_ref()
        .context("url_import_unavailable")?;
    if !cfg.development {
        let parent = fs::symlink_metadata(path.parent().context("invalid fetch socket")?)?;
        let socket = fs::symlink_metadata(path)?;
        ensure!(
            parent.is_dir()
                && parent.uid() == 0
                && parent.mode() & 0o022 == 0
                && socket.uid() == cfg.daemon_uid
                && socket.mode() & 0o077 == 0,
            "unsafe fetch socket"
        );
    }
    let stream = UnixStream::connect(path).context("source_fetch_unavailable")?;
    // A systemd Accept=yes listener was created by PID 1. Development fixtures
    // use a same-UID listener instead; the production parent is root-owned.
    let peer = crate::fetch::peer_uid(&stream)?;
    ensure!(
        peer == 0 || (cfg.development && peer == unsafe { libc::geteuid() }),
        "unsafe fetch peer"
    );
    stream.set_read_timeout(Some(Duration::from_secs(cfg.receive_timeout_seconds + 10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(15)))?;
    Ok(stream)
}
// Enforce an absolute deadline as well as idle socket timeouts. A response that
// trickles bytes cannot hold the single durable worker indefinitely.
struct Deadline(
    std::sync::mpsc::Sender<()>,
    Option<std::thread::JoinHandle<()>>,
);
impl Deadline {
    fn new(stream: &UnixStream, cfg: &Config) -> Result<Self> {
        let stream = stream.try_clone()?;
        let timeout = cfg
            .job_deadline
            .map(|end| end.saturating_duration_since(std::time::Instant::now()))
            .unwrap_or(Duration::from_secs(cfg.receive_timeout_seconds));
        let (cancel, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            if rx.recv_timeout(timeout).is_err() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        });
        Ok(Self(cancel, Some(worker)))
    }
}
impl Drop for Deadline {
    fn drop(&mut self) {
        let _ = self.0.send(());
        if let Some(worker) = self.1.take() {
            let _ = worker.join();
        }
    }
}
pub fn purge(cfg: &Config, repo: &str) -> Result<()> {
    let mut stream = connect(cfg)?;
    let _deadline = Deadline::new(&stream, cfg)?;
    writeln!(stream, "{}", json!({"action":"purge","repository_id":repo}))?;
    let reply = read_header(&mut BufReader::new(stream))?;
    ensure!(reply["ok"] == true, "source_purge_failed");
    Ok(())
}
pub fn authorize(core: &Core, op: &str, repo: &str) -> Result<()> {
    let actor: Option<(String, i64)> = core
        .db
        .query_row(
            "SELECT actor,actor_version FROM url_imports WHERE operation_id=?",
            [op],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((actor, version)) = actor {
        let authorized:bool=core.db.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND enabled=1 AND service_admin=1 AND version=?)",params![actor,version],|r|r.get(0))?;
        ensure!(
            authorized
                && !store::denied(&core.db, "user", &actor)?
                && !store::denied(&core.db, "repository", repo)?
                && !store::purge_fence(&core.db, repo)?,
            "source_authorization_changed"
        );
    }
    Ok(())
}
fn read_header(reader: &mut impl BufRead) -> Result<Value> {
    let mut line = Vec::new();
    reader.take(2 << 20).read_until(b'\n', &mut line)?;
    ensure!(
        line.last() == Some(&b'\n'),
        "invalid source worker response"
    );
    Ok(serde_json::from_slice(&line)?)
}
pub fn execute(
    cfg: &Config,
    op: &str,
    repo: &store::Repository,
    shared: &Shared,
) -> Result<(store::Repository, String)> {
    let (url, upload, credentials) = {
        let mut core = shared.lock().unwrap();
        // Recheck current actor/denies at execution, after any queue delay.
        let (url, upload): (String, Option<String>) = core.db.query_row(
            "SELECT source_url,upload_id FROM url_imports WHERE operation_id=?",
            [op],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        authorize(&core, op, &repo.id)?;
        let credentials = core.import_credentials.remove(op);
        (url, upload, credentials)
    };
    let upload = if let Some(upload) = upload {
        upload
    } else {
        // Completed worker output can be replayed without credentials. An
        // incomplete private fetch after restart requires explicit token reentry.
        let available = credentials.as_ref().is_some_and(|c| c.expires > now());
        let mut stream = connect(cfg)?;
        let _deadline = Deadline::new(&stream, cfg)?;
        let mut body = json!({"action":"fetch","repository_id":repo.id,"source_url":url,"name":repo.name,"max_bytes":repo.quota_bytes.min(cfg.max_receive_pack_bytes),"replay_only":!available});
        if let Some(c) = credentials.filter(|c| c.expires > now()) {
            body["username"] = json!(c.username);
            body["token"] = json!(c.token);
        }
        writeln!(stream, "{body}")?;
        drop(body);
        let mut reader = BufReader::new(stream);
        let header = read_header(&mut reader)?;
        ensure!(
            header["ok"] == true,
            "{}",
            match header["code"].as_str() {
                Some("credentials_required") => "source_credentials_required",
                Some("source_address_blocked") => "source_address_blocked",
                _ => "source_fetch_failed",
            }
        );
        let manifest: jobs::Manifest = serde_json::from_value(header["manifest"].clone())?;
        jobs::validate_manifest(cfg, &manifest)?;
        ensure!(
            manifest.repository_id == repo.id
                && manifest.name == repo.name
                && manifest.bundle_bytes <= repo.quota_bytes.min(cfg.max_receive_pack_bytes),
            "invalid source worker manifest"
        );
        git::capacity(cfg, 0, manifest.bundle_bytes.saturating_mul(4))?;
        // Use the durable operation ID: interrupted receipts are retained and
        // explicitly purged with their repository even before registration.
        let upload = op.to_owned();
        let dir = cfg.data_root.join("uploads").join(&upload);
        if !dir.exists() {
            fs::create_dir(&dir)?;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        let path = dir.join("bundle");
        if path.exists()
            && jobs::hash_file(&path)? != (manifest.bundle_sha256.clone(), manifest.bundle_bytes)
        {
            // Preserve an interrupted receipt. Retry never truncates retained bytes.
            fs::rename(&path, dir.join(format!("incomplete-{}", id())))?;
            File::open(&dir)?.sync_all()?;
        }
        if !path.exists() {
            let mut output = crate::config::nofollow(&path, true)?;
            let bytes = std::io::copy(&mut reader.take(manifest.bundle_bytes), &mut output)?;
            output.sync_all()?;
            File::open(&dir)?.sync_all()?;
            ensure!(
                bytes == manifest.bundle_bytes
                    && jobs::hash_file(&path)?
                        == (manifest.bundle_sha256.clone(), manifest.bundle_bytes),
                "source_receipt_incomplete"
            );
        }
        let mut core = shared.lock().unwrap();
        let tx = core.db.transaction()?;
        tx.execute(
            "INSERT INTO uploads(id,manifest,bytes,created_at,consumed_by) VALUES(?,?,?,?,?)",
            params![
                upload,
                json!(manifest).to_string(),
                manifest.bundle_bytes as i64,
                now(),
                op
            ],
        )?;
        tx.execute(
            "UPDATE url_imports SET upload_id=? WHERE operation_id=?",
            params![upload, op],
        )?;
        tx.execute(
            "UPDATE repositories SET default_branch=?,object_format=? WHERE id=?",
            params![manifest.default_branch, manifest.object_format, repo.id],
        )?;
        tx.execute(
            "UPDATE operations SET phase='validating',artifact=? WHERE id=?",
            params![upload, op],
        )?;
        tx.commit()?;
        upload
    };
    let core = shared.lock().unwrap();
    Ok((
        store::repository(&core.db, &repo.id)?.context("missing import repository")?,
        upload,
    ))
}
