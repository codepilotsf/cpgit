use crate::{
    config::Config,
    git, id, now,
    policy::{Core, Shared},
    store::{self, Caller},
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub repository_id: String,
    pub name: String,
    pub object_format: String,
    pub default_branch: String,
    pub refs: BTreeMap<String, String>,
    pub state: String,
    pub created_at: i64,
    pub bundle_sha256: String,
    pub bundle_bytes: u64,
}
pub fn hash_file(path: &Path) -> Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    let mut f = File::open(path)?;
    let mut buf = [0; 65536];
    let mut bytes = 0;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
        bytes += n as u64;
    }
    Ok((hex::encode(digest.finalize()), bytes))
}
pub fn stage(cfg: &Config, bundle: &Path, manifest: &Path) -> Result<Value> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(manifest)?)?;
    validate_manifest(cfg, &manifest)?;
    let (hash, bytes) = hash_file(bundle)?;
    ensure!(
        hash == manifest.bundle_sha256 && bytes == manifest.bundle_bytes,
        "bundle checksum mismatch"
    );
    git::capacity(cfg, 0, bytes.saturating_mul(2))?;
    let upload = id();
    let dir = cfg.data_root.join("uploads").join(&upload);
    fs::create_dir(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    let mut src = File::open(bundle)?;
    let mut out = crate::config::nofollow(&dir.join("bundle"), true)?;
    std::io::copy(&mut src, &mut out)?;
    out.sync_all()?;
    File::open(&dir)?.sync_all()?;
    Ok(json!({"upload_id":upload,"manifest":manifest}))
}
pub fn register(core: &mut Core, body: &Value) -> Result<Value> {
    let upload = body["upload_id"].as_str().context("invalid_input")?;
    ensure!(crate::valid_id(upload), "invalid_input");
    let owned_elsewhere: bool = core.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM web_uploads WHERE id=?) OR EXISTS(SELECT 1 FROM url_imports WHERE operation_id=?)",
        params![upload, upload],
        |r| r.get(0),
    )?;
    ensure!(!owned_elsewhere, "conflict");
    let manifest: Manifest = serde_json::from_value(body["manifest"].clone())
        .map_err(|_| anyhow::anyhow!("invalid_input"))?;
    validate_manifest(&core.cfg, &manifest).map_err(|_| anyhow::anyhow!("invalid_input"))?;
    let file = core
        .cfg
        .data_root
        .join("uploads")
        .join(upload)
        .join("bundle");
    let meta = fs::symlink_metadata(&file)?;
    ensure!(
        meta.is_file()
            && !meta.file_type().is_symlink()
            && meta.nlink() == 1
            && meta.len() == manifest.bundle_bytes,
        "invalid_input"
    );
    // Full checksum and bundle validation run in the bounded import job.
    core.db.execute(
        "INSERT INTO uploads(id,manifest,bytes,created_at) VALUES(?,?,?,?)",
        params![
            upload,
            json!(manifest).to_string(),
            manifest.bundle_bytes as i64,
            now()
        ],
    )?;
    Ok(json!({"upload_id":upload,"bytes":manifest.bundle_bytes}))
}
pub(crate) fn validate_manifest(cfg: &Config, m: &Manifest) -> Result<()> {
    ensure!(
        m.version == 1
            && crate::valid_id(&m.repository_id)
            && ["sha1", "sha256"].contains(&m.object_format.as_str())
            && m.refs.len() <= cfg.max_refs,
        "invalid manifest"
    );
    crate::label(&m.name)?;
    git::valid_branch(cfg, &m.default_branch)?;
    ensure!(
        m.bundle_sha256.len() == 64 && m.bundle_sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid checksum"
    );
    for (name, oid) in &m.refs {
        let width = if m.object_format == "sha256" { 64 } else { 40 };
        ensure!(
            git::valid_ref(name)
                && oid.len() == width
                && oid.bytes().all(|b| b.is_ascii_hexdigit()),
            "unsupported manifest ref"
        );
    }
    Ok(())
}
pub fn request_import(
    core: &mut Core,
    caller: &Caller,
    body: &Value,
    request: &str,
) -> Result<Value> {
    ensure!(caller.admin, "forbidden");
    let upload = body["upload_id"].as_str().context("invalid_input")?;
    let web_upload: Option<(String, bool)> = core
        .db
        .query_row(
            "SELECT user_id,finished FROM web_uploads WHERE id=?",
            [upload],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    ensure!(
        web_upload
            .as_ref()
            .is_none_or(|(owner, finished)| owner == &caller.user_id && *finished),
        "not_found"
    );
    let (manifest, consumed): (String, Option<String>) = core
        .db
        .query_row(
            "SELECT manifest,consumed_by FROM uploads WHERE id=?",
            [upload],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .context("not_found")?;
    ensure!(consumed.is_none(), "conflict");
    let m: Manifest = serde_json::from_str(&manifest)?;
    let quota = body
        .get("quota_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(core.cfg.default_repository_bytes);
    ensure!(quota > 0 && quota <= i64::MAX as u64, "invalid_input");
    git::capacity(
        &core.cfg,
        core.reserved(),
        m.bundle_bytes.saturating_mul(4).saturating_add(1 << 20),
    )?;
    let repo = id();
    let op = id();
    core.db.execute("INSERT INTO repositories(id,name,state,default_branch,object_format,quota_bytes,created_at) VALUES(?,?,'provisioning',?,?,?,?)",params![repo,m.name,m.default_branch,m.object_format,quota as i64,now()])?;
    let clone_name = store::reserve_clone_name(
        &core.db,
        &repo,
        &m.name,
        body.get("clone_name")
            .map(|v| v.as_str().context("invalid_input"))
            .transpose()?,
    )?;
    core.db.execute(
        "INSERT INTO memberships VALUES(?,?,'admin')",
        params![repo, caller.user_id],
    )?;
    crate::api::operation_insert(core, &op, "import", &repo, "pending")?;
    core.db.execute(
        "UPDATE operations SET artifact=? WHERE id=?",
        params![upload, op],
    )?;
    core.db.execute(
        "UPDATE uploads SET consumed_by=? WHERE id=?",
        params![op, upload],
    )?;
    // Browser resume metadata is temporary. The existing durable import/upload
    // records own the retained bytes after consumption, including purge scope.
    core.db
        .execute("DELETE FROM web_uploads WHERE id=?", [upload])?;
    store::audit(
        &core.db,
        &caller.user_id,
        "import.create",
        &repo,
        "intent",
        request,
        json!({"operation_id":op,"upload_id":upload,"clone_name":clone_name}),
    )?;
    Ok(
        json!({"operation_id":op,"repository_id":repo,"clone_name":clone_name,"state":"provisioning"}),
    )
}
pub fn recover(shared: &Shared) -> Result<()> {
    let mut core = shared.lock().unwrap();
    // Do not guess what an orphaned SSH worker has done. Keep those repositories
    // blocked until an operator stops the listener/workers and runs offline reconcile.
    let old = {
        let mut s = core
            .db
            .prepare("SELECT DISTINCT repository_id FROM sessions WHERE ended_at IS NULL")?;
        s.query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    let tx = core.db.transaction()?;
    // A restarted daemon has no live handle for any prior wrapper. Preserve
    // the reason for the fence through lifecycle jobs that allow readers.
    tx.execute(
        "UPDATE sessions SET status='owner_lost' WHERE ended_at IS NULL",
        [],
    )?;
    for repo in old {
        tx.execute("UPDATE repositories SET barrier='all' WHERE id=?", [&repo])?;
        store::bump(&tx)?;
        store::audit(
            &tx,
            "service",
            "session.recovery_required",
            &repo,
            "unknown",
            &id(),
            json!({}),
        )?;
    }
    tx.execute(
        "UPDATE operations SET status='pending' WHERE status='running'",
        [],
    )?;
    tx.commit()?;
    let stable = {
        let mut stmt = core
            .db
            .prepare("SELECT id FROM repositories WHERE state IN('active','archived','deleted')")?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for repo_id in stable {
        // A durable purge intent deliberately removes these bytes. Missing or
        // partial storage is the expected state until the intent completes, even
        // after a failed attempt, so do not relabel the previous lifecycle.
        if store::purge_fence(&core.db, &repo_id)? {
            continue;
        }
        let repo = store::repository(&core.db, &repo_id)?.context("repository missing")?;
        if git::verify_identity(&core.cfg, &repo).is_err() {
            let tx = core.db.transaction()?;
            tx.execute(
                "UPDATE repositories SET state='error',barrier='all',version=version+1 WHERE id=?",
                [&repo_id],
            )?;
            store::bump(&tx)?;
            store::audit(
                &tx,
                "service",
                "storage.identity_failure",
                &repo_id,
                "blocked",
                &id(),
                json!({}),
            )?;
            tx.commit()?;
        }
    }
    for shard in fs::read_dir(core.cfg.data_root.join("repos"))? {
        let shard = shard?;
        let meta = fs::symlink_metadata(shard.path())?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            store::audit(
                &core.db,
                "service",
                "storage.unmanaged",
                "service",
                "quarantined",
                &id(),
                json!({"code":"unexpected_shard_entry"}),
            )?;
            continue;
        }
        for entry in fs::read_dir(shard.path())? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().unwrap_or("");
            let repo_id = name.strip_suffix(".git").unwrap_or("");
            let known = crate::valid_id(repo_id)
                && store::repository(&core.db, repo_id)?.is_some()
                && core.cfg.repo(repo_id)? == entry.path();
            if !known {
                store::audit(
                    &core.db,
                    "service",
                    "storage.unmanaged",
                    "service",
                    "quarantined",
                    &id(),
                    json!({"code":"unmanaged_repository_entry"}),
                )?;
            }
        }
    }
    Ok(())
}
fn job_denied(db: &rusqlite::Connection, op: &str, repo: &str) -> Result<bool> {
    if store::denied(db, "repository", repo)? {
        return Ok(true);
    }
    let actor: Option<String> = db
        .query_row(
            "SELECT actor FROM operation_actors WHERE operation_id=?",
            [op],
            |r| r.get(0),
        )
        .optional()?;
    match actor {
        Some(user) => store::denied(db, "user", &user),
        None => Ok(false), // Pre-upgrade jobs without a recorded actor.
    }
}

fn job_guard<'a>(
    shared: &'a Shared,
    op: &str,
    repo: &str,
) -> Result<std::sync::MutexGuard<'a, Core>> {
    let core = shared.lock().unwrap();
    ensure!(!job_denied(&core.db, op, repo)?, "operation_denied");
    Ok(core)
}
fn check_job(shared: &Shared, op: &str, repo: &str) -> Result<()> {
    job_guard(shared, op, repo).map(drop)
}

// Only for the current, unpublished export attempt. A retry and a revoked
// attempt use the same ownership check. Completed artifacts keep their lease.
fn reset_export(cfg: &Config, op: &str) -> Result<()> {
    ensure!(crate::valid_id(op), "invalid export ID");
    let dest = cfg.data_root.join("exports").join(op);
    if dest.try_exists()? {
        ensure!(
            fs::read_to_string(dest.join("gitsvc-operation"))? == op,
            "unrecognized export"
        );
        git::remove_owned_dir(&cfg.data_root.join("exports"), op)?;
    }
    Ok(())
}

pub fn tick(shared: &Shared) -> Result<()> {
    let selected = {
        let mut core = shared.lock().unwrap();
        core.reap()?;
        core.import_credentials.retain(|_, c| c.expires > now());
        if core.shutting_down {
            return Ok(());
        }
        core.cfg.verify_volume()?;
        let mut pending = {
            let mut stmt = core.db.prepare(
                "SELECT id,kind,repository_id,artifact FROM operations WHERE status='pending' ORDER BY created_at,id",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };
        // Prefer another repository over the one that just ran so no single
        // repository can starve other tenants' pending operations.
        if let Some(prev) = &core.last_job_repo {
            pending.sort_by_key(|item| &item.2 == prev);
        }
        let mut selected = None;
        for (op, kind, repo, artifact) in pending {
            if kind != "url-import" && job_denied(&core.db, &op, &repo)? {
                continue;
            }
            if kind == "purge" {
                // Never delete while another durable job could still touch this
                // repository. The lone purge intent waits for every sibling job.
                let busy: bool = core.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM operations WHERE repository_id=? AND id<>? AND status IN('pending','running'))",
                    params![repo, op],
                    |r| r.get(0),
                )?;
                if busy {
                    continue;
                }
            }
            if crate::pulls::pending(&core.db, &repo)? {
                continue;
            }
            let affected = core
                .sessions
                .values()
                .any(|s| s.repo == repo && (kind != "archive" || s.write));
            if affected {
                continue;
            }
            let unresolved: bool = core.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE repository_id=? AND ended_at IS NULL AND (?!='archive' OR operation='write'))",
                params![repo,kind],
                |r| r.get(0),
            )?;
            if unresolved {
                continue;
            }
            let lock = match git::lock(&core.cfg, &repo, kind != "archive") {
                Ok(l) => l,
                Err(_) => continue,
            };
            let repository = store::repository(&core.db, &repo)?.context("repository missing")?;
            let budget = match kind.as_str() {
                "export" | "maintenance-repack" => repository.measured_bytes.saturating_mul(3),
                "import" => {
                    let bytes: i64 = core.db.query_row(
                        "SELECT bytes FROM uploads WHERE consumed_by=?",
                        [&op],
                        |r| r.get(0),
                    )?;
                    (bytes as u64).saturating_mul(4)
                }
                "provision" => 1 << 20,
                "url-import" => repository
                    .quota_bytes
                    .min(core.cfg.max_receive_pack_bytes)
                    .saturating_mul(6),
                _ => 0,
            };
            // Purge is the only destructive job and only releases storage. Applying
            // the non-destructive free-space/inode floor here would deadlock the
            // low-capacity case an operator purges for, so it is exempt; the mount
            // identity was verified before selection and the exclusive repository
            // lock is still required. The exemption is recorded in audit once.
            let below_floor = git::capacity(&core.cfg, core.reserved(), budget).is_err();
            if kind == "purge" {
                if below_floor {
                    let recorded: bool = core.db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM audit_events WHERE action='storage.floor_exempt' AND correlation_id=?)",
                        [&op],
                        |r| r.get(0),
                    )?;
                    if !recorded {
                        store::audit(
                            &core.db,
                            "service",
                            "storage.floor_exempt",
                            &repo,
                            "admitted",
                            &op,
                            json!({"operation_kind":kind}),
                        )?;
                    }
                }
            } else if below_floor {
                let changed=core.db.execute("UPDATE operations SET phase='waiting_for_storage',updated_at=? WHERE id=? AND phase!='waiting_for_storage'",params![now(),op])?;
                if changed == 1 {
                    store::audit(
                        &core.db,
                        "service",
                        "storage.block",
                        &repo,
                        "deferred",
                        &op,
                        json!({"operation_kind":kind}),
                    )?;
                }
                continue;
            }
            core.db.execute(
                "UPDATE operations SET status='running',phase='executing',updated_at=?,reserved_bytes=? WHERE id=?",
                params![now(), i64::try_from(budget)?, op],
            )?;
            core.job_reservation = budget;
            core.last_job_repo = Some(repo.clone());
            let mut cfg = core.cfg.clone();
            cfg.job_deadline = Some(
                std::time::Instant::now()
                    + std::time::Duration::from_secs(cfg.receive_timeout_seconds),
            );
            selected = Some((cfg, op, kind, repository, artifact, lock));
            break;
        }
        selected
    };
    if let Some((cfg, op, kind, repo, artifact, _lock)) = selected {
        let outcome = execute(&cfg, &op, &kind, &repo, artifact.as_deref(), shared);
        let mut core = shared.lock().unwrap();
        let tx = core.db.transaction()?;
        // Once deletion has completed, record that fact even if a deny
        // arrived during the last removal. Never replay irreversible work.
        let deferred = outcome
            .as_ref()
            .is_err_and(|e| e.to_string() == "operation_denied")
            || ((outcome.is_ok() || kind == "export")
                && !matches!(kind.as_str(), "purge" | "url-import")
                && job_denied(&tx, &op, &repo.id)?);
        if deferred {
            if kind == "export" {
                reset_export(&cfg, &op)?;
            }
            // A sibling that was already running when purge committed must
            // not re-enter the queue behind its fence.
            let cancelled = kind != "purge" && store::purge_fence(&tx, &repo.id)?;
            let (status, phase, error) = if cancelled {
                ("failed", "cancelled", Some("superseded_by_purge"))
            } else {
                ("pending", "blocked_by_deny", None)
            };
            tx.execute("UPDATE operations SET status=?,phase=?,error=?,reserved_bytes=0,updated_at=? WHERE id=?",params![status,phase,error,now(),op])?;
            store::audit(
                &tx,
                "service",
                &format!("operation.{kind}"),
                &repo.id,
                phase,
                &op,
                json!({"code":error.unwrap_or("operation_denied")}),
            )?;
            tx.commit()?;
            core.job_reservation = 0;
            return Ok(());
        }
        let owner_lost: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE repository_id=? AND status='owner_lost' AND ended_at IS NULL)",
            [&repo.id],
            |r| r.get(0),
        )?;
        match outcome {
            Ok(artifact) => {
                let state = match kind.as_str() {
                    "provision" | "import" | "url-import" | "unarchive" => "active",
                    "archive" | "restore" => "archived",
                    "delete" => "deleted",
                    "purge" => "purged",
                    _ => &repo.state,
                };
                if !matches!(
                    kind.as_str(),
                    "export" | "maintenance-check" | "maintenance-repack"
                ) {
                    // A sibling lifecycle completion must never clear the admission
                    // fence of a committed purge intent or an owner-lost session.
                    let keep_all =
                        (kind != "purge" && store::purge_fence(&tx, &repo.id)?) || owner_lost;
                    let barrier = keep_all.then_some("all");
                    tx.execute(
                        "UPDATE repositories SET state=?,barrier=?,version=version+1 WHERE id=?",
                        params![state, barrier, repo.id],
                    )?;
                }
                if kind == "purge" {
                    tx.execute(
                        "DELETE FROM pull_requests WHERE repository_id=?",
                        [&repo.id],
                    )?;
                    tx.execute("DELETE FROM memberships WHERE repository_id=?", [&repo.id])?;
                    tx.execute("DELETE FROM url_imports WHERE repository_id=?", [&repo.id])?;
                    tx.execute(
                        "DELETE FROM uploads WHERE consumed_by IN (SELECT id FROM operations WHERE repository_id=?)",
                        [&repo.id],
                    )?;
                    tx.execute(
                        "DELETE FROM receive_intents WHERE session_id IN (SELECT id FROM sessions WHERE repository_id=?)",
                        [&repo.id],
                    )?;
                    tx.execute("DELETE FROM sessions WHERE repository_id=?", [&repo.id])?;
                    tx.execute(
                        "DELETE FROM admission_usage WHERE subject=? AND class LIKE '%:repo'",
                        [&repo.id],
                    )?;
                    // Erase sibling response metadata, but keep caller/key/digest
                    // through the normal retry window. A delayed creation retry
                    // must never provision a second repository after purge.
                    tx.execute(
                        "UPDATE idempotency_records SET status=404,response='{}' WHERE json_extract(response,'$.operation_id') IN
                         (SELECT id FROM operations WHERE repository_id=? AND kind<>'purge')
                         OR (json_extract(response,'$.id')=? AND json_extract(response,'$.operation_id') IS NULL)",
                        params![repo.id,repo.id])?;
                    tx.execute(
                        "DELETE FROM operations WHERE repository_id=? AND id<>? AND kind<>'purge'",
                        params![repo.id, op],
                    )?;
                    // The tombstone keeps identity, display name, reserved routes,
                    // audit history and the purge operation/replay record.
                    tx.execute(
                        "UPDATE repositories SET measured_bytes=0,measured_at=?,purged_at=? WHERE id=?",
                        params![now(), now(), repo.id],
                    )?;
                }
                if kind == "set-head" {
                    tx.execute(
                        "UPDATE repositories SET default_branch=? WHERE id=?",
                        params![artifact, repo.id],
                    )?;
                }
                if !matches!(
                    kind.as_str(),
                    "export" | "maintenance-check" | "maintenance-repack"
                ) {
                    store::bump(&tx)?;
                }
                tx.execute("UPDATE operations SET status='completed',phase='completed',reserved_bytes=0,artifact=?,updated_at=? WHERE id=?",params![artifact,now(),op])?;
                store::audit(
                    &tx,
                    "service",
                    &format!("operation.{kind}"),
                    &repo.id,
                    "completed",
                    &op,
                    json!({}),
                )?;
            }
            Err(error) => {
                let code = error_code(&error);
                // A failed purge keeps its own fence below; a sibling failure must
                // not clear an unfinished purge intent or an owner-lost barrier either.
                let keep_all =
                    (kind != "purge" && store::purge_fence(&tx, &repo.id)?) || owner_lost;
                tx.execute("UPDATE operations SET status='failed',phase='validation_failed',reserved_bytes=0,error=?,updated_at=? WHERE id=?",params![code,now(),op])?;
                if kind == "purge" {
                    // Keep the previous lifecycle label but stay fail-closed behind
                    // the intent barrier. No success is claimed and retry is explicit.
                    tx.execute(
                        "UPDATE repositories SET barrier='all' WHERE id=?",
                        [&repo.id],
                    )?;
                } else if !matches!(
                    kind.as_str(),
                    "export" | "maintenance-check" | "maintenance-repack"
                ) && code != "default_branch_missing"
                {
                    tx.execute("UPDATE repositories SET state='error',barrier='all',version=version+1 WHERE id=?",[&repo.id])?;
                } else if code == "default_branch_missing" {
                    let barrier = keep_all.then_some("all");
                    tx.execute(
                        "UPDATE repositories SET barrier=?,version=version+1 WHERE id=?",
                        params![barrier, repo.id],
                    )?;
                }
                if !matches!(
                    kind.as_str(),
                    "export" | "maintenance-check" | "maintenance-repack"
                ) {
                    store::bump(&tx)?;
                }
                store::audit(
                    &tx,
                    "service",
                    &format!("operation.{kind}"),
                    &repo.id,
                    "failed",
                    &op,
                    json!({"code":code}),
                )?;
                eprintln!("gitsvc: operation {op} failed: {code}");
            }
        }
        tx.commit()?;
        core.job_reservation = 0;
        // A failed purge may have removed part of the tree; measuring it would
        // turn a safe fail-closed stop into a misleading reconciliation error.
        if kind != "purge" && cfg.repo(&repo.id)?.exists() {
            core.measure(&repo.id)?;
        }
    }
    cleanup(shared)?;
    Ok(())
}
fn execute(
    cfg: &Config,
    op: &str,
    kind: &str,
    repo: &store::Repository,
    artifact: Option<&str>,
    shared: &Shared,
) -> Result<Option<String>> {
    let guard = || job_guard(shared, op, &repo.id);
    match kind {
        "url-import" => {
            let (repo, upload) = crate::url_import::execute(cfg, op, repo, shared)?;
            execute(cfg, op, "import", &repo, Some(&upload), shared)
        }
        "provision" | "import" => {
            check_job(shared, op, &repo.id)?;
            let path = cfg.repo(&repo.id)?;
            if path.exists() {
                git::verify_identity(cfg, repo)?;
                git::run(cfg, &path, &["fsck", "--full", "--strict"])?;
                return Ok(None);
            }
            let stage = git::initialize_guarded(cfg, repo, op, guard)?;
            if kind == "import" {
                let upload = artifact.context("missing upload")?;
                ensure!(crate::valid_id(upload), "invalid upload");
                let m: Manifest = {
                    let core = shared.lock().unwrap();
                    let text: String = core.db.query_row(
                        "SELECT manifest FROM uploads WHERE id=?",
                        [upload],
                        |r| r.get(0),
                    )?;
                    serde_json::from_str(&text)?
                };
                let bundle = cfg.data_root.join("uploads").join(upload).join("bundle");
                ensure!(
                    hash_file(&bundle)? == (m.bundle_sha256.clone(), m.bundle_bytes),
                    "checksum mismatch"
                );
                git::capacity(
                    cfg,
                    {
                        let c = shared.lock().unwrap();
                        c.reserved().saturating_sub(c.job_reservation)
                    },
                    m.bundle_bytes.saturating_mul(4),
                )?;
                if !m.refs.is_empty() {
                    let mut cmd = git::command(cfg);
                    cmd.arg("--git-dir")
                        .arg(&stage)
                        .args(["bundle", "verify"])
                        .arg(&bundle);
                    git::capture_guarded(cmd, None, 60, 65536, guard)?;
                    let mut cmd = git::command(cfg);
                    cmd.args(["bundle", "list-heads"]).arg(&bundle);
                    let advertised = git::capture_guarded(cmd, None, 30, 2 << 20, guard)?;
                    let mut observed = BTreeMap::new();
                    for line in std::str::from_utf8(&advertised)?.lines() {
                        let (oid, name) = line.split_once(' ').context("invalid bundle refs")?;
                        ensure!(
                            name.starts_with("refs/heads/") || name.starts_with("refs/tags/"),
                            "unsupported bundle refs"
                        );
                        observed.insert(name.to_string(), oid.to_string());
                    }
                    ensure!(observed == m.refs, "bundle ref manifest mismatch");
                    let mut cmd = git::command(cfg);
                    cmd.args(["-c", "protocol.file.allow=always"])
                        .env("GITSVC_WORK_ROOT", &stage)
                        .env(
                            "GITSVC_WORK_BYTES",
                            m.bundle_bytes
                                .saturating_mul(4)
                                .max(1 << 20)
                                .min(repo.quota_bytes)
                                .to_string(),
                        )
                        .arg("--git-dir")
                        .arg(&stage)
                        .args([
                            "fetch",
                            "--no-tags",
                            "--no-write-fetch-head",
                            "--no-recurse-submodules",
                            "--stdin",
                        ])
                        .arg(&bundle);
                    let refspecs = m
                        .refs
                        .keys()
                        .map(|name| format!("{name}:{name}\n"))
                        .collect::<String>();
                    git::capture_guarded(
                        cmd,
                        Some(refspecs.as_bytes()),
                        cfg.receive_timeout_seconds,
                        65536,
                        guard,
                    )?;
                } else {
                    ensure!(
                        m.bundle_bytes == 0,
                        "empty repository must have an empty bundle artifact"
                    );
                }
                check_job(shared, op, &repo.id)?;
                git::run(cfg, &stage, &["fsck", "--full", "--strict"])?;
                ensure!(git::refs(cfg, &stage)? == m.refs, "import ref mismatch");
                git::require_no_lfs(cfg, &stage)?;
            }
            ensure!(
                git::allocated(&stage)? <= repo.quota_bytes,
                "repository quota exceeded"
            );
            // Check authority and emergency denies again after native analysis,
            // and keep policy mutations serialized through atomic publication.
            check_job(shared, op, &repo.id)?;
            git::prepare_publication(cfg, repo, &stage)?;
            let core = shared.lock().unwrap();
            crate::url_import::authorize(&core, op, &repo.id)?;
            ensure!(!job_denied(&core.db, op, &repo.id)?, "operation_denied");
            git::publish_prepared(cfg, repo, &stage)?;
            Ok(None)
        }
        "archive" | "delete" | "restore" | "unarchive" => {
            git::verify_identity(cfg, repo)?;
            if kind == "unarchive" {
                git::capacity(
                    cfg,
                    {
                        let c = shared.lock().unwrap();
                        c.reserved().saturating_sub(c.job_reservation)
                    },
                    0,
                )?;
                ensure!(
                    git::allocated(&cfg.repo(&repo.id)?)? <= repo.quota_bytes,
                    "quota exceeded"
                );
            }
            Ok(None)
        }
        "set-head" => {
            let branch = artifact.context("missing default branch")?;
            git::valid_branch(cfg, branch)?;
            let path = git::verify_identity(cfg, repo)?;
            let refs = git::refs(cfg, &path)?;
            ensure!(
                refs.is_empty() || refs.contains_key(&format!("refs/heads/{branch}")),
                "default_branch_missing"
            );
            check_job(shared, op, &repo.id)?;
            git::run(
                cfg,
                &path,
                &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
            )?;
            File::open(path.join("HEAD"))?.sync_all()?;
            File::open(&path)?.sync_all()?;
            Ok(Some(branch.to_owned()))
        }
        "maintenance-check" | "maintenance-repack" => {
            let path = git::verify_identity(cfg, repo)?;
            git::capacity(
                cfg,
                {
                    let c = shared.lock().unwrap();
                    c.reserved().saturating_sub(c.job_reservation)
                },
                repo.measured_bytes.saturating_mul(3),
            )?;
            check_job(shared, op, &repo.id)?;
            if kind == "maintenance-check" {
                git::run(cfg, &path, &["fsck", "--full", "--strict"])?;
            } else {
                git::run(cfg, &path, &["repack", "-d"])?;
            }
            Ok(None)
        }
        "purge" => {
            let has_source: bool = {
                let core = shared.lock().unwrap();
                ensure!(!job_denied(&core.db, op, &repo.id)?, "operation_denied");
                core.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM url_imports WHERE repository_id=?)",
                    [&repo.id],
                    |r| r.get(0),
                )?
            };
            if has_source {
                crate::url_import::purge(cfg, &repo.id)?;
            }
            // Collect every artifact owned by this repository before removing any
            // bytes. New export chunks are denied from the committed intent; a
            // chunk already being served is not drained or recalled.
            let (operations, uploads) = {
                let core = shared.lock().unwrap();
                let mut stmt = core
                    .db
                    .prepare("SELECT id,kind FROM operations WHERE repository_id=?")?;
                let operations = stmt
                    .query_map([&repo.id], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let mut stmt = core.db.prepare(
                    "SELECT u.id FROM uploads u JOIN operations o ON o.id=u.consumed_by WHERE o.repository_id=?",
                )?;
                let uploads = stmt
                    .query_map([&repo.id], |r| r.get::<_, String>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                (operations, uploads)
            };
            for (operation, kind) in operations {
                check_job(shared, op, &repo.id)?;
                if kind == "url-import" {
                    // Also covers a receipt interrupted before registration.
                    git::remove_owned_dir(&cfg.data_root.join("uploads"), &operation)?;
                }
                if kind == "export" {
                    git::remove_owned_dir(&cfg.data_root.join("exports"), &operation)?;
                }
                git::remove_owned_dir(&cfg.data_root.join("staging"), &operation)?;
            }
            for upload in uploads {
                check_job(shared, op, &repo.id)?;
                git::remove_owned_dir(&cfg.data_root.join("uploads"), &upload)?;
            }
            check_job(shared, op, &repo.id)?;
            git::purge_repository_storage(cfg, &repo.id)?;
            Ok(None)
        }
        "export" => {
            let source = git::verify_identity(cfg, repo)?;
            git::capacity(
                cfg,
                {
                    let c = shared.lock().unwrap();
                    c.reserved().saturating_sub(c.job_reservation)
                },
                git::allocated(&source)?.saturating_mul(3),
            )?;
            let refs = git::refs(cfg, &source)?;
            let dest = cfg.data_root.join("exports").join(op);
            let bundle = dest.join("bundle");
            {
                let _guard = guard()?;
                reset_export(cfg, op)?;
                fs::create_dir(&dest)?;
                fs::write(dest.join("gitsvc-operation"), op)?;
                if refs.is_empty() {
                    File::create(&bundle)?.sync_all()?;
                }
            }
            if !refs.is_empty() {
                let mut cmd = git::command(cfg);
                cmd.arg("--git-dir")
                    .arg(&source)
                    .args(["bundle", "create", "--version=3"])
                    .arg(&bundle);
                cmd.args(["--branches", "--tags"]);
                git::capture_guarded(cmd, None, cfg.receive_timeout_seconds, 65536, guard)?;
                let mut cmd = git::command(cfg);
                cmd.arg("--git-dir")
                    .arg(&source)
                    .args(["bundle", "verify"])
                    .arg(&bundle);
                git::capture_guarded(cmd, None, 60, 65536, guard)?;
            }
            check_job(shared, op, &repo.id)?;
            let (bundle_sha256, bundle_bytes) = hash_file(&bundle)?;
            File::open(&bundle)?.sync_all()?;
            let m = Manifest {
                version: 1,
                repository_id: repo.id.clone(),
                name: repo.name.clone(),
                object_format: repo.object_format.clone(),
                default_branch: repo.default_branch.clone(),
                refs,
                state: repo.state.clone(),
                created_at: now(),
                bundle_sha256,
                bundle_bytes,
            };
            let _guard = guard()?;
            let mut file = File::create(dest.join("manifest.json"))?;
            file.write_all(&serde_json::to_vec_pretty(&m)?)?;
            file.sync_all()?;
            File::open(&dest)?.sync_all()?;
            Ok(Some(op.to_string()))
        }
        _ => bail!("unsupported operation"),
    }
}
fn error_code(error: &anyhow::Error) -> &'static str {
    for cause in error.chain() {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            match io.raw_os_error() {
                Some(libc::ENOSPC) | Some(libc::EDQUOT) => return "storage_exhausted",
                _ => {}
            }
        }
    }
    match error.to_string().as_str() {
        "source_credentials_required" => "source_credentials_required",
        "source_address_blocked" => "source_address_blocked",
        "source_authorization_changed" => "source_authorization_changed",
        "source_fetch_failed" => "source_fetch_failed",
        "source_fetch_unavailable" | "source_purge_failed" => "source_worker_unavailable",
        "source_receipt_incomplete" => "source_receipt_incomplete",
        "default_branch_missing" => "default_branch_missing",
        "checksum mismatch" | "bundle checksum mismatch" => "checksum_mismatch",
        "bundle ref manifest mismatch" | "import ref mismatch" => "ref_manifest_mismatch",
        "unsupported bundle refs" => "unsupported_ref_namespace",
        "repository quota exceeded" | "quota exceeded" => "quota_exceeded",
        "import blob exceeds limit" | "blob exceeds configured limit" => "blob_limit",
        "import object limit" | "too many objects" => "object_limit",
        "LFS pointer requires an explicit external-data decision" => "lfs_requires_decision",
        "storage safety threshold" => "storage_safety",
        "Git analysis limit exceeded" => "resource_limit",
        "native Git validation failed" => "git_validation_failed",
        _ => "validation_failed",
    }
}
pub fn download(core: &Core, caller: &Caller, op: &str, offset: u64) -> Result<Value> {
    ensure!(crate::valid_id(op), "not_found");
    let repo:String=core.db.query_row("SELECT repository_id FROM operations WHERE id=? AND kind='export' AND status='completed' AND artifact IS NOT NULL",[op],|r|r.get(0)).optional()?.context("not_found")?;
    let r = core.caller_access(caller, &repo, true)?;
    ensure!(
        matches!(r.state.as_str(), "active" | "archived") && r.barrier.as_deref() != Some("all"),
        "not_found"
    );
    // Any purge operation that has not completed is a durable, restart-safe
    // fence: a failed or partial attempt may still leave export bytes, and the
    // caller already authorized irreversible destruction. Deny future chunks.
    let purging: bool = store::purge_fence(&core.db, &repo)?;
    ensure!(!purging, "not_found");
    let path = core.cfg.data_root.join("exports").join(op);
    let m: Manifest = serde_json::from_slice(&fs::read(path.join("manifest.json"))?)?;
    ensure!(m.repository_id == repo, "invalid artifact");
    ensure!(offset <= m.bundle_bytes, "invalid_input");
    use std::io::{Seek, SeekFrom};
    let mut file = File::open(path.join("bundle"))?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(512 << 10).read_to_end(&mut bytes)?;
    let tx = core.db.unchecked_transaction()?;
    crate::admission::metadata(&tx, "download", &caller.user_id, Some(&repo), 1024)?;
    tx.execute(
        "UPDATE operations SET updated_at=? WHERE id=?",
        params![now(), op],
    )?;
    store::audit(
        &tx,
        &caller.user_id,
        "export.download",
        &repo,
        "chunk",
        op,
        json!({"offset":offset,"bytes":bytes.len()}),
    )?;
    tx.commit()?;
    use base64::Engine;
    Ok(
        json!({"manifest":m,"offset":offset,"next_offset":offset+bytes.len() as u64,"eof":offset+bytes.len() as u64==m.bundle_bytes,"data":base64::engine::general_purpose::STANDARD.encode(&bytes)}),
    )
}
fn cleanup(shared: &Shared) -> Result<()> {
    let mut core = shared.lock().unwrap();
    // Purge replay keys are retained indefinitely: they are the minimal durable
    // receipt for an irreversible action, not an ordinary seven-day mutation.
    core.db.execute("DELETE FROM idempotency_records WHERE created_at<? AND (json_extract(response,'$.operation_id') IS NULL OR EXISTS(SELECT 1 FROM operations WHERE id=json_extract(response,'$.operation_id') AND status IN('completed','failed'))) AND NOT EXISTS(SELECT 1 FROM operations WHERE id=json_extract(response,'$.operation_id') AND kind='purge')",[now()-7*86400])?;
    let expired = {
        let mut s=core.db.prepare("SELECT id FROM operations WHERE kind='export' AND status='completed' AND artifact IS NOT NULL AND updated_at<?")?;
        s.query_map([now() - core.cfg.export_expiry_seconds], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for op in expired {
        store::audit(
            &core.db,
            "service",
            "export.expire",
            &op,
            "intent",
            &op,
            json!({}),
        )?;
        let dir = core.cfg.data_root.join("exports").join(&op);
        if dir.exists() {
            ensure!(
                fs::read_to_string(dir.join("gitsvc-operation"))? == op,
                "unrecognized export"
            );
            fs::remove_dir_all(dir)?;
        }
        let tx = core.db.transaction()?;
        tx.execute("UPDATE operations SET artifact=NULL WHERE id=?", [&op])?;
        store::audit(
            &tx,
            "service",
            "export.expire",
            &op,
            "completed",
            &op,
            json!({}),
        )?;
        tx.commit()?;
    }
    Ok(())
}
