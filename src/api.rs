use crate::{
    config::Config,
    git, id, now,
    policy::{Core, Shared},
    store::{self, Caller},
};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{ConnectInfo, State, connect_info::Connected},
    http::{HeaderMap, Request, StatusCode},
    response::{IntoResponse, Response},
};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::UnixStream,
    },
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Copy)]
pub struct Peer {
    pub uid: u32,
    pub pid: i32,
}
impl Connected<axum::serve::IncomingStream<'_, tokio::net::UnixListener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, tokio::net::UnixListener>) -> Self {
        let cred = stream.io().peer_cred().expect("Unix peer credentials");
        Self {
            uid: cred.uid(),
            pid: cred.pid().unwrap_or(-1),
        }
    }
}
#[derive(Clone)]
struct Endpoint {
    shared: Shared,
    kind: &'static str,
}
pub struct Reply(pub u16, pub Value);
impl IntoResponse for Reply {
    fn into_response(self) -> Response {
        let version = self.1.get("version").and_then(Value::as_i64);
        let mut res = (StatusCode::from_u16(self.0).unwrap(), Json(self.1)).into_response();
        if let Some(v) = version {
            res.headers_mut()
                .insert("etag", format!("\"{v}\"").parse().unwrap());
        }
        res
    }
}
fn failure(error: anyhow::Error, request: &str) -> Reply {
    let text = error.to_string();
    let (status, code) = match text.as_str() {
        "unauthorized" => (401, "unauthorized"),
        "forbidden" => (403, "forbidden"),
        "admin_managed" => (403, "admin_managed"),
        "not found" | "not_found" => (404, "not_found"),
        "stale_etag" => (412, "stale_version"),
        "etag_required" => (428, "version_required"),
        "idempotency_required" => (400, "idempotency_required"),
        "name_mismatch" => (409, "name_mismatch"),
        "already_purged" => (409, "already_purged"),
        "conflict" => (409, "conflict"),
        "invalid_input" => (422, "invalid_input"),
        "invalid_source_url" => (422, "invalid_source_url"),
        "url_import_unavailable" => (503, "url_import_unavailable"),
        "busy" => (429, "admission_limit"),
        "too_large" => (413, "too_large"),
        "rate_limited" => (429, "rate_limited"),
        "session admission limit" | "repository writer busy" => (429, "admission_limit"),
        "access denied" | "repository unavailable" | "repository transition in progress" => {
            (403, "access_denied")
        }
        _ => (503, "temporarily_unavailable"),
    };
    // No arbitrary error text crosses this boundary: filesystem paths, SQL errors,
    // client data, native Git stderr and secrets are deliberately excluded.
    Reply(status, json!({"error":{"code":code},"request_id":request}))
}
async fn handle(
    State(endpoint): State<Endpoint>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    req: Request<Body>,
) -> Response {
    let request = id();
    let method = req.method().to_string();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or("").to_owned();
    let headers = req.headers().clone();
    let limit = if path == "/pull" || path.contains("/pulls/") {
        65536
    } else {
        16 << 20
    };
    let body = match tokio::time::timeout(Duration::from_secs(5), to_bytes(req.into_body(), limit))
        .await
    {
        Ok(Ok(b)) => b,
        _ => return failure(anyhow::anyhow!("too_large"), &request).into_response(),
    };
    let input: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => return failure(anyhow::anyhow!("invalid_input"), &request).into_response(),
        }
    };
    let request_copy = request.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Reply> {
        if endpoint.kind == "web" {
            ensure!(method == "POST", "not_found");
            return crate::web_auth::dispatch(&endpoint.shared, &path, &input, peer.uid);
        }
        if endpoint.kind == "sessions" && method == "POST" && path == "/pre-receive" {
            return Ok(Reply(
                200,
                crate::ssh::pre_receive(&endpoint.shared, &input, peer.uid)?,
            ));
        }
        if endpoint.kind == "sessions" && method == "POST" && path == "/pull" && query.is_empty() {
            return crate::pulls::agent(&endpoint.shared, input, peer.uid, &request_copy);
        }
        if endpoint.kind == "management"
            && path.starts_with("/v1/repositories/")
            && path.contains("/pulls/")
        {
            ensure!(peer.uid == unsafe { libc::geteuid() }, "forbidden");
            ensure!(method == "POST" && query.is_empty(), "not_found");
            return crate::pulls::handle(&endpoint.shared, &path, &headers, input, &request_copy);
        }
        let mut core = endpoint
            .shared
            .lock()
            .map_err(|_| anyhow::anyhow!("service lock poisoned"))?;
        let expected = match endpoint.kind {
            "management" => unsafe { libc::geteuid() },
            "lookup" => core.cfg.lookup_uid,
            _ => core.cfg.git_uid,
        };
        ensure!(peer.uid == expected, "forbidden");
        if endpoint.kind != "management" {
            return internal(&mut core, endpoint.kind, &method, &path, &input, peer);
        }
        let mut reply = manage(
            &mut core,
            &method,
            &path,
            &query,
            &headers,
            input,
            &request_copy,
        )?;
        drop(core);
        if method == "GET"
            && path == "/v1/repositories"
            && let Some(actor) = page(&query, "acting_user_id")
        {
            crate::pulls::inventory(&endpoint.shared, &headers, &actor, &mut reply.1)?;
        }
        Ok(reply)
    })
    .await;
    match result {
        Ok(Ok(reply)) => reply.into_response(),
        Ok(Err(error)) => failure(error, &request).into_response(),
        Err(_) => failure(anyhow::anyhow!("worker failure"), &request).into_response(),
    }
}
pub async fn serve(cfg: Config) -> Result<()> {
    cfg.prepare()?;
    let _owner = cfg.ownership_lock()?;
    crate::ssh::verify_hooks(&cfg)?;
    let shared = Arc::new(Mutex::new(Core::new(cfg.clone())?));
    crate::jobs::recover(&shared)?;
    crate::pulls::recover(&shared)?;
    let mut handles = Vec::new();
    let (shutdown, rx) = tokio::sync::watch::channel(false);
    let kinds: Vec<_> = ["management", "lookup", "sessions", "web"]
        .into_iter()
        .filter(|kind| *kind != "web" || cfg.web_uid.is_some())
        .collect();
    if let Some(path) = &cfg.web_mail_file {
        crate::web_auth::MailConfig::load(path, cfg.development)?;
    }
    for kind in kinds.iter().copied() {
        let path = cfg.socket(kind);
        if path.exists() {
            ensure!(
                fs::symlink_metadata(&path)?.file_type().is_socket(),
                "refusing to replace non-socket runtime entry"
            );
            fs::remove_file(&path)?;
        }
        let listener = tokio::net::UnixListener::bind(&path)?;
        fs::set_permissions(
            &path,
            fs::Permissions::from_mode(if kind == "management" { 0o600 } else { 0o660 }),
        )?;
        if kind != "management"
            && let Some(gid) = if kind == "lookup" {
                cfg.lookup_gid
            } else if kind == "web" {
                cfg.web_gid
            } else {
                cfg.git_gid
            }
        {
            crate::config::group(&path, gid)?;
        }
        let router = Router::new().fallback(handle).with_state(Endpoint {
            shared: shared.clone(),
            kind,
        });
        let mut stop = rx.clone();
        handles.push(tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<Peer>(),
            )
            .with_graceful_shutdown(async move {
                let _ = stop.changed().await;
            })
            .await
        }));
    }
    let reviews = tokio::spawn(crate::pulls::external::run(shared.clone(), rx.clone()));
    let worker_shared = shared.clone();
    let mut worker_stop = rx.clone();
    let worker = tokio::spawn(async move {
        loop {
            tokio::select! {_=worker_stop.changed()=>break,_=tokio::time::sleep(Duration::from_millis(100))=>{let state=worker_shared.clone();let result=tokio::task::spawn_blocking(move||crate::jobs::tick(&state)).await;if !matches!(result,Ok(Ok(()))){eprintln!("gitsvc: background reconciliation failed; affected operations remain blocked");}}}
        }
    });
    eprintln!(
        "gitsvc: ready; SQLite {}; management on local Unix socket; development={}",
        rusqlite::version(),
        cfg.development
    );
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {_=tokio::signal::ctrl_c()=>{},_=term.recv()=>{}}
    shared.lock().unwrap().shutting_down = true;
    // Workers check the daemon every 250ms and kill their child groups on denial.
    for _ in 0..100 {
        if shared.lock().unwrap().sessions.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    shutdown.send(true)?;
    for h in handles {
        let _ = tokio::time::timeout(Duration::from_secs(5), h).await;
    }
    let _ = worker.await;
    reviews.await?;
    shared
        .lock()
        .unwrap()
        .db
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    for kind in kinds {
        fs::remove_file(cfg.socket(kind))?;
    }
    Ok(())
}
fn text<'a>(body: &'a Value, key: &str) -> Result<&'a str> {
    body.get(key)
        .and_then(Value::as_str)
        .context("invalid_input")
}
fn boolean(body: &Value, key: &str, default: bool) -> Result<bool> {
    match body.get(key) {
        None => Ok(default),
        Some(v) => v.as_bool().context("invalid_input"),
    }
}
// The bridge operates on behalf of staff. It may sync ordinary users but
// must never control a service administrator's sign-in, tokens or SSH keys.
// The caller holds the policy mutex through replay and transaction commit.
fn authorize_bridge(core: &Core, method: &str, parts: &[&str], body: &Value) -> Result<()> {
    let target = match (method, parts) {
        ("GET", ["v1", "me" | "users" | "repositories"])
        | ("GET", ["v1", "health", "ready"])
        | ("GET", ["v1", "keys" | "repositories" | "operations", _])
        | ("GET" | "PUT", ["v1", "repositories", _, "memberships"])
        | ("POST", ["v1", "repositories"] | ["v1", "repositories", _, "purge"]) => return Ok(()),
        ("PATCH", ["v1", "repositories", _]) => {
            ensure!(
                body.get("default_branch").is_none() && body.get("quota_bytes").is_none(),
                "forbidden"
            );
            return Ok(());
        }
        ("POST", ["v1", "users"]) if body.get("email").is_none() => return Ok(()),
        ("PATCH", ["v1", "users", uid])
            if body
                .as_object()
                .is_some_and(|b| b.len() == 1 && b.contains_key("enabled")) =>
        {
            (*uid).to_owned()
        }
        ("POST", ["v1", "users", uid, "keys"]) => (*uid).to_owned(),
        ("POST", ["v1", "keys", kid, "revoke"]) => core
            .db
            .query_row("SELECT user_id FROM ssh_keys WHERE id=?", [kid], |r| {
                r.get(0)
            })
            .optional()?
            .context("not_found")?,
        _ => bail!("forbidden"),
    };
    let is_admin: bool = core
        .db
        .query_row(
            "SELECT service_admin FROM users WHERE id=?",
            [target],
            |r| r.get(0),
        )
        .optional()?
        .context("not_found")?;
    ensure!(!is_admin, "admin_managed");
    Ok(())
}
fn admin(caller: &Caller) -> Result<()> {
    ensure!(caller.admin, "forbidden");
    Ok(())
}
pub(crate) fn etag(headers: &HeaderMap, version: i64) -> Result<()> {
    let h = headers.get("if-match").context("etag_required")?.to_str()?;
    ensure!(h == format!("\"{version}\""), "stale_etag");
    Ok(())
}
fn page(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .find_map(|p| p.strip_prefix(&format!("{key}=")).map(str::to_owned))
}
fn manage(
    core: &mut Core,
    method: &str,
    path: &str,
    query: &str,
    headers: &HeaderMap,
    body: Value,
    request: &str,
) -> Result<Reply> {
    if method == "GET" && path == "/v1/health/live" {
        return Ok(Reply(200, json!({"live":true})));
    }
    core.cfg.verify_volume()?;
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .context("unauthorized")?;
    let caller = store::authenticate(&core.db, token)?.context("unauthorized")?;
    manage_as(core, &caller, method, path, query, headers, body, request)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn manage_as(
    core: &mut Core,
    caller: &Caller,
    method: &str,
    path: &str,
    query: &str,
    headers: &HeaderMap,
    body: Value,
    request: &str,
) -> Result<Reply> {
    core.cfg.verify_volume()?;
    ensure!(
        !store::denied(&core.db, "user", &caller.user_id)?,
        "forbidden"
    );
    let parts: Vec<_> = path.trim_matches('/').split('/').collect();
    ensure!(parts.first() == Some(&"v1"), "not_found");
    if caller.scopes.iter().any(|s| s == "bridge") {
        admin(caller)?;
        if let Err(error) = authorize_bridge(core, method, &parts, &body) {
            if method != "GET" {
                audit_denial(core, caller, &parts, method, request)?;
            }
            return Err(error);
        }
    }
    if let ["v1", "repositories", repo, ..] = parts.as_slice()
        && method != "GET"
        && crate::pulls::pending(&core.db, repo)?
    {
        // Do not reveal an in-flight merge to unrelated management callers.
        core.caller_access(caller, repo, true)?;
        bail!("conflict");
    }
    if method == "GET" {
        return read(core, caller, &parts, query);
    }
    ensure!(["POST", "PUT", "PATCH"].contains(&method), "not_found");
    let needs_idem = matches!(
        parts.as_slice(),
        ["v1", "repositories"]
            | ["v1", "imports"]
            | ["v1", "url-imports"]
            | ["v1", "url-imports", _, "retry"]
            | [
                "v1",
                "repositories",
                _,
                "archive" | "unarchive" | "delete" | "restore" | "exports" | "purge"
            ]
    );
    let key = headers.get("idempotency-key").and_then(|v| v.to_str().ok());
    ensure!(!needs_idem || key.is_some(), "idempotency_required");
    if let Some(key) = key {
        ensure!(
            !key.is_empty()
                && key.len() <= 128
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
            "invalid_input"
        );
    }
    let hash = crate::digest(
        format!(
            "{method}\n{path}\n{}\n{}",
            headers
                .get("if-match")
                .and_then(|v| v.to_str().ok())
                .unwrap_or(""),
            body
        )
        .as_bytes(),
    );
    if let Some(key) = key {
        let prior: Option<(String, String, u16)> = core
            .db
            .query_row(
                "SELECT digest,response,status FROM idempotency_records WHERE caller=? AND key=?",
                params![caller.token_id, key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((digest, response, status)) = prior {
            if matches!(parts.as_slice(), ["v1", "users"] | ["v1", "users", _]) {
                admin(caller)?;
            }
            ensure!(digest == hash, "conflict");
            return Ok(Reply(status, serde_json::from_str(&response)?));
        }
    }
    if let ("PATCH", ["v1", "repositories", repo_id]) = (method, parts.as_slice())
        && let Some(branch) = body.get("default_branch")
    {
        let repo = core.caller_access(caller, repo_id, true)?;
        etag(headers, repo.version)?;
        let branch = branch.as_str().context("invalid_input")?;
        git::valid_branch(&core.cfg, branch).map_err(|_| anyhow::anyhow!("invalid_input"))?;
        let path = git::verify_identity(&core.cfg, &repo)?;
        let refs = git::refs(&core.cfg, &path)?;
        ensure!(
            refs.is_empty() || refs.contains_key(&format!("refs/heads/{branch}")),
            "invalid_input"
        );
    }
    core.db.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| {
        let reply = mutate(core, caller, method, &parts, headers, &body, request)?;
        if let Some(key) = key {
            ensure!(
                !matches!(parts.as_slice(), ["v1", "tokens"]),
                "invalid_input"
            );
            core.db.execute("INSERT INTO idempotency_records(caller,key,digest,response,status,created_at) VALUES(?,?,?,?,?,?)",params![caller.token_id,key,hash,reply.1.to_string(),reply.0,now()])?;
        }
        Ok(reply)
    })();
    match result {
        Ok(reply) => {
            if let Err(error) = core.db.execute_batch("COMMIT") {
                if !core.db.is_autocommit() {
                    let _ = core.db.execute_batch("ROLLBACK");
                }
                return Err(error.into());
            }
            Ok(reply)
        }
        Err(err) => {
            if !core.db.is_autocommit() {
                core.db.execute_batch("ROLLBACK")?;
            }
            audit_denial(core, caller, &parts, method, request)?;
            Err(err)
        }
    }
}
fn audit_denial(
    core: &Core,
    caller: &Caller,
    parts: &[&str],
    method: &str,
    request: &str,
) -> Result<()> {
    let target = parts
        .iter()
        .find(|p| crate::valid_id(p))
        .copied()
        .unwrap_or("service");
    store::audit(
        &core.db,
        &caller.user_id,
        "management.mutation",
        target,
        "denied",
        request,
        json!({"method":method}),
    )
}
fn read(core: &mut Core, caller: &Caller, parts: &[&str], query: &str) -> Result<Reply> {
    let data = match parts {
        ["v1", "me"] => {
            let (name, version): (String, i64) = core.db.query_row(
                "SELECT display_name,version FROM users WHERE id=?",
                [&caller.user_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            json!({"id":caller.user_id,"display_name":name,"version":version,"service_admin":caller.admin})
        }
        ["v1", "users", uid, "keys"] => {
            ensure!(caller.admin || *uid == caller.user_id, "not_found");
            let mut stmt=core.db.prepare("SELECT id,label,fingerprint,revoked_at FROM ssh_keys WHERE user_id=? AND id>? ORDER BY id LIMIT 101")?;
            let mut items=stmt.query_map(params![uid,page(query,"after").unwrap_or_default()],|r|Ok(json!({"id":r.get::<_,String>(0)?,"label":r.get::<_,String>(1)?,"fingerprint":r.get::<_,String>(2)?,"revoked_at":r.get::<_,Option<i64>>(3)?})))?.collect::<std::result::Result<Vec<_>,_>>()?;
            let next = if items.len() > 100 {
                items.get(99).map(|v| v["id"].clone())
            } else {
                None
            };
            items.truncate(100);
            json!({"items":items,"next_after":next})
        }
        ["v1", "users", user] => {
            admin(caller)?;
            core.db.query_row("SELECT u.id,u.display_name,u.enabled,u.service_admin,u.version,a.email FROM users u LEFT JOIN web_accounts a ON a.user_id=u.id WHERE u.id=?",[user],|r|Ok(json!({"id":r.get::<_,String>(0)?,"display_name":r.get::<_,String>(1)?,"enabled":r.get::<_,bool>(2)?,"service_admin":r.get::<_,bool>(3)?,"version":r.get::<_,i64>(4)?,"email":r.get::<_,Option<String>>(5)?}))).optional()?.context("not_found")?
        }
        ["v1", "web-uploads"] => {
            admin(caller)?;
            let mut stmt=core.db.prepare("SELECT w.id,w.manifest,w.expected_bytes,w.received_bytes,w.finished FROM web_uploads w WHERE w.user_id=? AND w.id>? AND NOT EXISTS(SELECT 1 FROM uploads u WHERE u.id=w.id AND u.consumed_by IS NOT NULL) ORDER BY w.id LIMIT 101")?;
            let mut items=stmt.query_map(params![caller.user_id,page(query,"after").unwrap_or_default()],|r|Ok(json!({"id":r.get::<_,String>(0)?,"manifest":serde_json::from_str::<Value>(&r.get::<_,String>(1)?).unwrap_or(Value::Null),"expected_bytes":r.get::<_,i64>(2)?,"received_bytes":r.get::<_,i64>(3)?,"finished":r.get::<_,bool>(4)?})))?.collect::<std::result::Result<Vec<_>,_>>()?;
            let next = if items.len() > 100 {
                items.get(99).map(|v| v["id"].clone())
            } else {
                None
            };
            items.truncate(100);
            json!({"items":items,"next_after":next})
        }
        ["v1", "operations"] => {
            let status = page(query, "status").unwrap_or_default();
            let repository = page(query, "repository_id");
            if let Some(repo) = &repository {
                ensure!(crate::valid_id(repo), "invalid_input");
                core.caller_access(caller, repo, true)?;
            }
            ensure!(
                ["", "pending", "running", "completed", "failed"].contains(&status.as_str()),
                "invalid_input"
            );
            let mut stmt=core.db.prepare("SELECT id,kind,repository_id,phase,status,error,updated_at FROM operations WHERE id>?1 AND (?2='' OR status=?2) AND (?3 IS NULL OR repository_id=?3) ORDER BY id LIMIT 101")?;
            let rows=stmt.query_map(params![page(query,"after").unwrap_or_default(),status,repository],|r|Ok(json!({"id":r.get::<_,String>(0)?,"kind":r.get::<_,String>(1)?,"repository_id":r.get::<_,Option<String>>(2)?,"phase":r.get::<_,String>(3)?,"status":r.get::<_,String>(4)?,"error":r.get::<_,Option<String>>(5)?,"updated_at":r.get::<_,i64>(6)?})))?.collect::<std::result::Result<Vec<_>,_>>()?;
            let next = if rows.len() > 100 {
                rows.get(99).map(|v| v["id"].clone())
            } else {
                None
            };
            let items: Vec<_> = rows
                .into_iter()
                .take(100)
                .filter(|v| {
                    caller.admin
                        || v["repository_id"]
                            .as_str()
                            .is_some_and(|repo| core.caller_access(caller, repo, true).is_ok())
                })
                .collect();
            json!({"items":items,"next_after":next})
        }
        ["v1", "repositories", repo_id, "member-candidates"] => {
            core.caller_access(caller, repo_id, true)?;
            let mut stmt = core.db.prepare(
                "SELECT id,display_name FROM users WHERE enabled=1 AND id>? ORDER BY id LIMIT 101",
            )?;
            let mut items = stmt
                .query_map([page(query, "after").unwrap_or_default()], |r| {
                    Ok(json!({"id":r.get::<_,String>(0)?,"display_name":r.get::<_,String>(1)?}))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let next = if items.len() > 100 {
                items.get(99).map(|v| v["id"].clone())
            } else {
                None
            };
            items.truncate(100);
            json!({"items":items,"next_after":next})
        }
        ["v1", "health", "ready"] => {
            admin(caller)?;
            ensure!(
                fs2::available_space(core.cfg.data_root.join("control"))? > 65536,
                "audit storage unavailable"
            );
            core.db
                .execute("UPDATE health_probe SET nonce=? WHERE id=1", [id()])?;
            let storage = git::capacity_report(&core.cfg, core.reserved())?;
            json!({"ready":!core.shutting_down && storage["safe"]==true,"read_available":!core.shutting_down,"write_available":!core.shutting_down && storage["safe"]==true,"policy_revision":store::revision(&core.db)?,"sqlite":rusqlite::version(),"sessions":core.sessions.len(),"storage":storage})
        }
        ["v1", "storage"] => {
            admin(caller)?;
            git::capacity_report(&core.cfg, core.reserved())?
        }
        ["v1", "sessions"] => {
            admin(caller)?;
            let items=core.sessions.values().map(|s|json!({"id":s.id,"user_id":s.user,"key_id":s.key,"repository_id":s.repo,"operation":if s.write{"write"}else{"read"},"policy_allows":core.access(&s.key,&s.repo,s.write).is_ok(),"heartbeat_age_seconds":s.heartbeat.elapsed().as_secs()})).collect::<Vec<_>>();
            json!({"items":items,"outstanding_sessions":items.len()})
        }
        ["v1", "keys", key] => {
            let row: (String, String, String, Option<i64>) = core
                .db
                .query_row(
                    "SELECT user_id,label,fingerprint,revoked_at FROM ssh_keys WHERE id=?",
                    [key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?
                .context("not_found")?;
            ensure!(caller.admin || row.0 == caller.user_id, "not_found");
            json!({"id":key,"user_id":row.0,"label":row.1,"fingerprint":row.2,"revoked_at":row.3,"enforcement":enforcement(core,|s|s.key==*key)})
        }
        ["v1", "exports", operation, "content"] => {
            let offset = page(query, "offset")
                .unwrap_or("0".into())
                .parse::<u64>()
                .context("invalid_input")?;
            crate::jobs::download(core, caller, operation, offset)?
        }
        ["v1", "users"] => {
            admin(caller)?;
            let condition = match page(query, "access").as_deref() {
                None => "",
                Some("enabled") => " AND u.enabled=1",
                Some("browser") => " AND u.enabled=1 AND a.user_id IS NOT NULL",
                Some("other") => " AND u.enabled=1 AND a.user_id IS NULL",
                Some("disabled") => " AND u.enabled=0",
                _ => bail!("invalid_input"),
            };
            let sql = format!(
                "SELECT u.id,u.display_name,u.enabled,u.service_admin,u.version,a.email,
                 EXISTS(SELECT 1 FROM ssh_keys k WHERE k.user_id=u.id AND k.revoked_at IS NULL),
                 EXISTS(SELECT 1 FROM api_tokens t WHERE t.user_id=u.id AND t.revoked_at IS NULL AND (t.expires_at IS NULL OR t.expires_at>?))
                 FROM users u LEFT JOIN web_accounts a ON a.user_id=u.id
                 WHERE u.id>?{condition} ORDER BY u.id LIMIT 101"
            );
            let mut stmt = core.db.prepare(&sql)?;
            let mut rows = stmt
                .query_map(
                    params![now(), page(query, "after").unwrap_or_default()],
                    |r| {
                        Ok(json!({
                            "id": r.get::<_, String>(0)?,
                            "display_name": r.get::<_, String>(1)?,
                            "enabled": r.get::<_, bool>(2)?,
                            "service_admin": r.get::<_, bool>(3)?,
                            "version": r.get::<_, i64>(4)?,
                            "email": r.get::<_, Option<String>>(5)?,
                            "has_ssh_key": r.get::<_, bool>(6)?,
                            "has_api_token": r.get::<_, bool>(7)?,
                        }))
                    },
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let next_after = if rows.len() > 100 {
                rows.get(99).map(|v| v["id"].clone())
            } else {
                None
            };
            rows.truncate(100);
            let counts = core.db.query_row(
                "SELECT
                 COUNT(*) FILTER (WHERE u.enabled=1 AND a.user_id IS NOT NULL),
                 COUNT(*) FILTER (WHERE u.enabled=1 AND a.user_id IS NULL),
                 COUNT(*) FILTER (WHERE u.enabled=0)
                 FROM users u LEFT JOIN web_accounts a ON a.user_id=u.id",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )?;
            json!({
                "items": rows,
                "next_after": next_after,
                "counts": {"browser":counts.0,"other":counts.1,"disabled":counts.2}
            })
        }
        ["v1", "repositories"] => {
            let mut stmt = core
                .db
                .prepare("SELECT id FROM repositories WHERE id>? ORDER BY id LIMIT 101")?;
            let ids = stmt
                .query_map([page(query, "after").unwrap_or_default()], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let scanned = ids.get(99).cloned();
            let has_more = ids.len() > 100;
            let mut items = Vec::new();
            for repo_id in ids.iter().take(100) {
                if let Ok(repo) = core.caller_access(caller, repo_id, false)
                    && repo.state != "purged"
                    && (repo.state != "deleted"
                        || page(query, "include_deleted").as_deref() == Some("true"))
                {
                    items.push(repository_json(core, &repo, caller)?);
                }
            }
            json!({"items":items,"next_after":if has_more{scanned}else{None}})
        }
        ["v1", "repositories", repo_id] => {
            repository_json(core, &core.caller_access(caller, repo_id, false)?, caller)?
        }
        ["v1", "repositories", repo_id, "memberships"] => {
            core.caller_access(caller, repo_id, true)?;
            let mut stmt = core.db.prepare(
                "SELECT m.user_id,m.role,u.display_name FROM memberships m JOIN users u ON u.id=m.user_id WHERE repository_id=? ORDER BY user_id",
            )?;
            let rows = stmt
                .query_map([repo_id], |r| {
                    Ok(json!({"user_id":r.get::<_,String>(0)?,"role":r.get::<_,String>(1)?,"display_name":r.get::<_,String>(2)?}))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            json!({"items":rows})
        }
        ["v1", "operations", operation] => {
            let (kind,repo_id,phase,status,error,artifact):(String,Option<String>,String,String,Option<String>,Option<String>)=core.db.query_row("SELECT kind,repository_id,phase,status,error,artifact FROM operations WHERE id=?",[operation],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?.context("not_found")?;
            if let Some(repo) = &repo_id {
                core.caller_access(caller, repo, true)?;
            } else {
                admin(caller)?;
            }
            let source = if kind == "url-import" && caller.admin {
                core.db
                    .query_row(
                        "SELECT source_url FROM url_imports WHERE operation_id=?",
                        [operation],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
            } else {
                None
            };
            json!({"id":operation,"kind":kind,"repository_id":repo_id,"phase":phase,"status":status,"error":error,"artifact":artifact,"source_url":source})
        }
        ["v1", "audit-events"] => {
            let repo = page(query, "repository_id");
            if let Some(repo) = &repo {
                core.caller_access(caller, repo, true)?;
            } else {
                admin(caller)?;
            }
            let after = page(query, "after")
                .unwrap_or("0".into())
                .parse::<i64>()
                .context("invalid_input")?;
            let mut stmt=core.db.prepare("SELECT id,timestamp,actor,action,target,result,correlation_id,policy_revision,details FROM audit_events WHERE id>? AND (? IS NULL OR target=?) ORDER BY id LIMIT 100")?;
            let items=stmt.query_map(params![after,repo,repo],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"timestamp":r.get::<_,i64>(1)?,"actor":r.get::<_,String>(2)?,"action":r.get::<_,String>(3)?,"target":r.get::<_,String>(4)?,"result":r.get::<_,String>(5)?,"correlation_id":r.get::<_,String>(6)?,"policy_revision":r.get::<_,i64>(7)?,"details":serde_json::from_str::<Value>(&r.get::<_,String>(8)?).unwrap_or(Value::Null)})))?.collect::<std::result::Result<Vec<_>,_>>()?;
            json!({"items":items,"next_after":items.last().map(|r|r["id"].clone())})
        }
        _ => bail!("not_found"),
    };
    Ok(Reply(200, data))
}
fn repository_json(core: &Core, repo: &store::Repository, caller: &Caller) -> Result<Value> {
    let mut v = serde_json::to_value(repo)?;
    let name = store::clone_name(&core.db, &repo.id)?;
    let port = if core.cfg.public_ssh_port == 22 {
        String::new()
    } else {
        format!(":{}", core.cfg.public_ssh_port)
    };
    v["clone_name"] = json!(name);
    let role = store::role(&core.db, &caller.user_id, &repo.id)?;
    v["role"] = json!(if caller.admin {
        "service_admin"
    } else {
        role.as_deref().unwrap_or("reader")
    });
    v["can_manage"] = json!(caller.admin || role.as_deref() == Some("admin"));
    v["ssh_url"] = json!(format!(
        "ssh://git@{}{}/{}.git",
        core.cfg.public_ssh_host, port, name
    ));
    Ok(v)
}
fn mutate(
    core: &mut Core,
    caller: &Caller,
    method: &str,
    parts: &[&str],
    headers: &HeaderMap,
    body: &Value,
    request: &str,
) -> Result<Reply> {
    let fields: &[&str] = match (method, parts) {
        ("POST", ["v1", "url-imports"]) => {
            &["source_url", "name", "clone_name", "username", "token"]
        }
        ("POST", ["v1", "url-imports", _, "retry"]) => &["username", "token"],
        ("POST", ["v1", "users"]) => &["display_name", "email"],
        ("PATCH", ["v1", "users", _]) => &["display_name", "enabled", "service_admin", "email"],
        ("POST", ["v1", "users", _, "keys"]) => &["label", "public_key"],
        ("POST", ["v1", "tokens"]) => &["user_id", "scopes", "repositories", "expires_at"],
        ("POST", ["v1", "repositories"]) => &[
            "name",
            "clone_name",
            "default_branch",
            "object_format",
            "quota_bytes",
        ],
        ("PATCH", ["v1", "repositories", _]) => &[
            "name",
            "clone_name",
            "default_branch",
            "quota_bytes",
            "acting_user_id",
        ],
        ("PUT", ["v1", "repositories", _, "memberships"]) => &["memberships"],
        ("POST", ["v1", "emergency-denies"]) => &["target_type", "target_id", "reason"],
        ("POST", ["v1", "uploads"]) => &["upload_id", "manifest"],
        ("POST", ["v1", "imports"]) => &["upload_id", "clone_name", "quota_bytes"],
        ("POST", ["v1", "repositories", _, "maintenance"]) => &["mode"],
        ("POST", ["v1", "repositories", _, "purge"]) => &["confirm_name"],
        _ => &[],
    };
    ensure!(
        body.as_object()
            .is_some_and(|map| map.keys().all(|k| fields.contains(&k.as_str()))),
        "invalid_input"
    );
    let actor = &caller.user_id;
    let mut result = 200;
    let output = match (method, parts) {
        ("POST", ["v1", "users"]) => {
            admin(caller)?;
            let name = text(body, "display_name")?;
            crate::label(name).map_err(|_| anyhow::anyhow!("invalid_input"))?;
            let uid = id();
            core.db.execute(
                "INSERT INTO users(id,display_name,enabled,created_at) VALUES(?,?,1,?)",
                params![uid, name, now()],
            )?;
            if let Some(email) = body.get("email") {
                crate::web_auth::enroll(&core.db, &uid, email.as_str().context("invalid_input")?)?;
            }
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "user.create",
                &uid,
                "completed",
                request,
                json!({}),
            )?;
            result = 201;
            json!({"id":uid,"version":1})
        }
        ("PATCH", ["v1", "users", uid]) => {
            admin(caller)?;
            let version = core
                .db
                .query_row("SELECT version FROM users WHERE id=?", [uid], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
                .context("not_found")?;
            etag(headers, version)?;
            if let Some(email) = body.get("email") {
                crate::web_auth::enroll(&core.db, uid, email.as_str().context("invalid_input")?)?;
            }
            let enabled = boolean(body, "enabled", true)?;
            if !enabled {
                ensure!(*uid != actor, "conflict");
            }
            if let Some(name) = body.get("display_name") {
                let name = name.as_str().context("invalid_input")?;
                crate::label(name).map_err(|_| anyhow::anyhow!("invalid_input"))?;
                core.db.execute(
                    "UPDATE users SET display_name=? WHERE id=?",
                    params![name, uid],
                )?;
            }
            if body.get("enabled").is_some() {
                core.db.execute(
                    "UPDATE users SET enabled=? WHERE id=?",
                    params![enabled, uid],
                )?;
            }
            if body.get("service_admin").is_some() {
                let promote = boolean(body, "service_admin", false)?;
                ensure!(promote || *uid != actor, "conflict");
                core.db.execute(
                    "UPDATE users SET service_admin=? WHERE id=?",
                    params![promote, uid],
                )?;
            }
            core.db
                .execute("UPDATE users SET version=version+1 WHERE id=?", [uid])?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "user.update",
                uid,
                "completed",
                request,
                json!({"enabled":body.get("enabled"),"service_admin":body.get("service_admin")}),
            )?;
            json!({"id":uid,"version":version+1,"enforcement":enforcement(core,|s|s.user==*uid)})
        }
        ("POST", ["v1", "users", uid, "keys"]) => {
            ensure!(
                caller.admin
                    || (*uid == actor
                        && caller.scopes.iter().any(|s| s == "keys")
                        && caller.repositories.is_empty()),
                "forbidden"
            );
            let (public, fingerprint) = crate::policy::parse_key(text(body, "public_key")?)
                .map_err(|_| anyhow::anyhow!("invalid_input"))?;
            let name = text(body, "label")?;
            crate::label(name).map_err(|_| anyhow::anyhow!("invalid_input"))?;
            let duplicate: bool = core.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM ssh_keys WHERE fingerprint=?)",
                [&fingerprint],
                |r| r.get(0),
            )?;
            ensure!(!duplicate, "conflict");
            let kid = id();
            core.db.execute("INSERT INTO ssh_keys(id,user_id,public_key,fingerprint,label,created_at) VALUES(?,?,?,?,?,?)",params![kid,uid,public,fingerprint,name,now()])?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "key.register",
                &kid,
                "completed",
                request,
                json!({"user_id":uid,"fingerprint":fingerprint}),
            )?;
            result = 201;
            json!({"id":kid,"fingerprint":fingerprint})
        }
        ("POST", ["v1", "keys", kid, "revoke"]) => {
            let owner: String = core
                .db
                .query_row("SELECT user_id FROM ssh_keys WHERE id=?", [kid], |r| {
                    r.get(0)
                })
                .optional()?
                .context("not_found")?;
            ensure!(
                caller.admin
                    || (owner == *actor
                        && caller.scopes.iter().any(|s| s == "keys")
                        && caller.repositories.is_empty()),
                "forbidden"
            );
            core.db.execute(
                "UPDATE ssh_keys SET revoked_at=COALESCE(revoked_at,?) WHERE id=?",
                params![now(), kid],
            )?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "key.revoke",
                kid,
                "completed",
                request,
                json!({}),
            )?;
            json!({"id":kid,"enforcement":enforcement(core,|s|s.key==*kid)})
        }
        ("POST", ["v1", "tokens"]) => {
            admin(caller)?;
            let user = text(body, "user_id")?;
            let target_admin: bool = core
                .db
                .query_row("SELECT service_admin FROM users WHERE id=?", [user], |r| {
                    r.get(0)
                })
                .optional()?
                .context("not_found")?;
            let scopes = body
                .get("scopes")
                .and_then(Value::as_array)
                .context("invalid_input")?;
            ensure!(
                !scopes.is_empty()
                    && scopes.iter().all(|s| s
                        .as_str()
                        .is_some_and(
                            |s| ["admin", "bridge", "read", "manage", "keys"].contains(&s)
                        )),
                "invalid_input"
            );
            let repos = body.get("repositories").cloned().unwrap_or(json!([]));
            ensure!(
                repos
                    .as_array()
                    .is_some_and(|a| a.iter().all(|r| r.as_str().is_some_and(crate::valid_id))),
                "invalid_input"
            );
            let token = crate::secret()?;
            ensure!(
                !scopes.iter().any(|s| s == "bridge") || scopes.len() == 1,
                "invalid_input"
            );
            ensure!(
                !scopes.iter().any(|s| s == "admin" || s == "bridge")
                    || (target_admin && repos.as_array().is_some_and(Vec::is_empty)),
                "invalid_input"
            );
            let tid = id();
            let expiry = body
                .get("expires_at")
                .and_then(Value::as_i64)
                .unwrap_or(now() + 7 * 86400);
            ensure!(expiry > now(), "invalid_input");
            core.db.execute("INSERT INTO api_tokens(id,digest,user_id,scopes,repositories,expires_at,created_at) VALUES(?,?,?,?,?,?,?)",params![tid,crate::digest(token.as_bytes()),user,json!(scopes).to_string(),repos.to_string(),expiry,now()])?;
            store::audit(
                &core.db,
                actor,
                "token.create",
                &tid,
                "completed",
                request,
                json!({"user_id":user,"expires_at":expiry,"scopes":scopes}),
            )?;
            json!({"id":tid,"token":token,"expires_at":expiry})
        }
        ("POST", ["v1", "tokens", tid, "revoke"]) => {
            admin(caller)?;
            ensure!(
                core.db.execute(
                    "UPDATE api_tokens SET revoked_at=COALESCE(revoked_at,?) WHERE id=?",
                    params![now(), tid]
                )? > 0,
                "not_found"
            );
            store::audit(
                &core.db,
                actor,
                "token.revoke",
                tid,
                "completed",
                request,
                json!({}),
            )?;
            json!({"id":tid,"revoked":true})
        }
        ("POST", ["v1", "repositories"]) => {
            admin(caller)?;
            let name = text(body, "name")?;
            crate::label(name).map_err(|_| anyhow::anyhow!("invalid_input"))?;
            let branch = body
                .get("default_branch")
                .and_then(Value::as_str)
                .unwrap_or("main");
            git::valid_branch(&core.cfg, branch).map_err(|_| anyhow::anyhow!("invalid_input"))?;
            let format = body
                .get("object_format")
                .and_then(Value::as_str)
                .unwrap_or("sha1");
            ensure!(["sha1", "sha256"].contains(&format), "invalid_input");
            let quota = body
                .get("quota_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(core.cfg.default_repository_bytes);
            ensure!(quota > 0 && quota <= i64::MAX as u64, "invalid_input");
            git::capacity(&core.cfg, core.reserved(), 1 << 20)?;
            let repo = id();
            let operation = id();
            core.db.execute("INSERT INTO repositories(id,name,state,default_branch,object_format,quota_bytes,created_at) VALUES(?,?,'provisioning',?,?,?,?)",params![repo,name,branch,format,quota as i64,now()])?;
            let clone_name = store::reserve_clone_name(
                &core.db,
                &repo,
                name,
                body.get("clone_name")
                    .map(|_| text(body, "clone_name"))
                    .transpose()?,
            )?;
            core.db.execute(
                "INSERT INTO memberships VALUES(?,?,'admin')",
                params![repo, actor],
            )?;
            operation_insert(core, &operation, "provision", &repo, "pending")?;
            store::audit(
                &core.db,
                actor,
                "repository.create",
                &repo,
                "intent",
                &operation,
                json!({"clone_name":clone_name}),
            )?;
            result = 202;
            json!({"repository_id":repo,"clone_name":clone_name,"operation_id":operation,"state":"provisioning","version":1})
        }
        ("PUT", ["v1", "repositories", repo_id, "memberships"]) => {
            let repo = core.caller_access(caller, repo_id, true)?;
            ensure!(repo.state != "purged", "conflict");
            etag(headers, repo.version)?;
            // A committed purge intent owns the repository until it finishes; do
            // not widen access while destruction is pending or failed.
            ensure!(repo.barrier.is_none(), "conflict");
            let memberships = body
                .get("memberships")
                .and_then(Value::as_array)
                .context("invalid_input")?;
            ensure!(memberships.len() <= 10000, "invalid_input");
            let mut seen = std::collections::HashSet::new();
            for member in memberships {
                let uid = text(member, "user_id")?;
                let role = text(member, "role")?;
                ensure!(
                    seen.insert(uid) && ["reader", "writer", "admin"].contains(&role),
                    "invalid_input"
                );
                ensure!(
                    core.db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM users WHERE id=?)",
                        [uid],
                        |r| r.get::<_, bool>(0)
                    )?,
                    "invalid_input"
                );
            }
            core.db
                .execute("DELETE FROM memberships WHERE repository_id=?", [repo_id])?;
            for member in memberships {
                core.db.execute(
                    "INSERT INTO memberships VALUES(?,?,?)",
                    params![repo_id, text(member, "user_id")?, text(member, "role")?],
                )?;
            }
            core.db.execute(
                "UPDATE repositories SET version=version+1 WHERE id=?",
                [repo_id],
            )?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "membership.replace",
                repo_id,
                "completed",
                request,
                json!({"membership_count":memberships.len()}),
            )?;
            for chunk in memberships.chunks(200) {
                store::audit(
                    &core.db,
                    actor,
                    "membership.snapshot",
                    repo_id,
                    "completed",
                    request,
                    json!({"memberships":chunk}),
                )?;
            }
            json!({"id":repo_id,"version":repo.version+1,"enforcement":enforcement(core,|s|s.repo==*repo_id)})
        }
        ("PATCH", ["v1", "repositories", repo_id]) => {
            let repo = core.caller_access(caller, repo_id, true)?;
            ensure!(repo.state != "purged", "conflict");
            etag(headers, repo.version)?;
            ensure!(repo.barrier.is_none(), "conflict");
            let update_actor = if let Some(user) = body.get("acting_user_id") {
                admin(caller)?;
                ensure!(
                    body.as_object()
                        .is_some_and(|fields| fields.keys().all(|key| [
                            "name",
                            "clone_name",
                            "acting_user_id"
                        ]
                        .contains(&key.as_str()))),
                    "invalid_input"
                );
                let user = user.as_str().context("invalid_input")?;
                ensure!(crate::valid_id(user), "invalid_input");
                let delegated = Caller {
                    user_id: user.into(),
                    token_id: caller.token_id.clone(),
                    admin: false,
                    scopes: vec!["manage".into()],
                    repositories: vec![(*repo_id).into()],
                };
                // Runs inside the same management transaction as the mutation:
                // enabled state, membership and emergency denies cannot race it.
                core.caller_access(&delegated, repo_id, true)?;
                user
            } else {
                actor
            };
            let previous_clone_name = store::clone_name(&core.db, repo_id)?;
            if let Some(name) = body.get("clone_name") {
                ensure!(
                    ["active", "archived"].contains(&repo.state.as_str()),
                    "conflict"
                );
                store::rename_clone_name(
                    &core.db,
                    repo_id,
                    name.as_str().context("invalid_input")?,
                )?;
            }
            if let Some(name) = body.get("name") {
                let name = name.as_str().context("invalid_input")?;
                crate::label(name).map_err(|_| anyhow::anyhow!("invalid_input"))?;
                core.db.execute(
                    "UPDATE repositories SET name=? WHERE id=?",
                    params![name, repo_id],
                )?;
            }
            if let Some(quota) = body.get("quota_bytes") {
                admin(caller)?;
                let quota = quota.as_u64().context("invalid_input")?;
                ensure!(quota > 0 && quota <= i64::MAX as u64, "invalid_input");
                core.db.execute(
                    "UPDATE repositories SET quota_bytes=? WHERE id=?",
                    params![quota as i64, repo_id],
                )?;
            }
            let head_op = if let Some(branch) = body.get("default_branch") {
                ensure!(
                    ["active", "archived"].contains(&repo.state.as_str()),
                    "conflict"
                );
                let branch = branch.as_str().context("invalid_input")?;
                let op = id();
                operation_insert(core, &op, "set-head", repo_id, "waiting_for_sessions")?;
                core.db.execute(
                    "UPDATE operations SET artifact=? WHERE id=?",
                    params![branch, op],
                )?;
                core.db.execute(
                    "UPDATE repositories SET barrier='all' WHERE id=?",
                    [repo_id],
                )?;
                result = 202;
                Some(op)
            } else {
                None
            };
            core.db.execute(
                "UPDATE repositories SET version=version+1 WHERE id=?",
                [repo_id],
            )?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                update_actor,
                "repository.update",
                repo_id,
                "completed",
                request,
                json!({"name":body.get("name"),"quota_bytes":body.get("quota_bytes"),"clone_name":body.get("clone_name"),"previous_clone_name":previous_clone_name}),
            )?;
            json!({"id":repo_id,"version":repo.version+1,"operation_id":head_op})
        }
        (
            "POST",
            [
                "v1",
                "repositories",
                repo_id,
                action @ ("archive" | "unarchive" | "delete" | "restore"),
            ],
        ) => {
            let repo = core.caller_access(caller, repo_id, true)?;
            etag(headers, repo.version)?;
            ensure!(repo.barrier.is_none(), "conflict");
            let allowed = match *action {
                "archive" => repo.state == "active",
                "unarchive" => repo.state == "archived",
                "delete" => ["active", "archived"].contains(&repo.state.as_str()),
                "restore" => repo.state == "deleted",
                _ => false,
            };
            ensure!(allowed, "conflict");
            let op = id();
            let barrier = if *action == "archive" {
                "writes"
            } else {
                "all"
            };
            core.db.execute(
                "UPDATE repositories SET barrier=?,version=version+1 WHERE id=?",
                params![barrier, repo_id],
            )?;
            operation_insert(core, &op, action, repo_id, "waiting_for_sessions")?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                &format!("repository.{action}"),
                repo_id,
                "intent",
                &op,
                json!({}),
            )?;
            result = 202;
            json!({"operation_id":op,"status":"waiting_for_sessions","version":repo.version+1,"new_writes_blocked":true,"remaining_sessions":core.sessions.values().filter(|s|s.repo==*repo_id&&(*action!="archive"||s.write)).count()})
        }
        ("POST", ["v1", "repositories", repo_id, "purge"]) => {
            admin(caller)?;
            ensure!(
                !store::denied(&core.db, "repository", repo_id)?,
                "not_found"
            );
            let repo = store::repository(&core.db, repo_id)?.context("not_found")?;
            // Confirmation and freshness are checked before any destructive intent.
            etag(headers, repo.version)?;
            ensure!(repo.state != "purged", "already_purged");
            ensure!(repo.state != "provisioning", "conflict");
            let confirm = text(body, "confirm_name")?;
            ensure!(confirm == repo.name, "name_mismatch");
            let pending: bool = core.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM operations WHERE repository_id=? AND kind='purge' AND status IN('pending','running'))",
                [repo_id],
                |r| r.get(0),
            )?;
            ensure!(!pending, "conflict");
            let op = id();
            core.db.execute(
                "UPDATE repositories SET barrier='all',version=version+1 WHERE id=?",
                [repo_id],
            )?;
            // Queued work cannot remain useful after irreversible destruction,
            // and a storage-parked export must not deadlock the purge. Running
            // jobs retain their locks and are drained by the purge worker.
            let queued = {
                let mut stmt = core.db.prepare(
                    "SELECT id FROM operations WHERE repository_id=? AND status='pending'",
                )?;
                stmt.query_map([repo_id], |row| row.get::<_, String>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?
            };
            for sibling in queued {
                core.db.execute(
                    "UPDATE operations SET status='failed',phase='superseded_by_purge',error='superseded_by_purge',reserved_bytes=0,updated_at=? WHERE id=? AND status='pending'",
                    params![now(), sibling],
                )?;
                store::audit(
                    &core.db,
                    actor,
                    "operation.superseded_by_purge",
                    repo_id,
                    "cancelled",
                    &op,
                    json!({"operation_id":sibling}),
                )?;
            }
            operation_insert(core, &op, "purge", repo_id, "waiting_for_sessions")?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "repository.purge",
                repo_id,
                "intent",
                &op,
                json!({"confirm_name":confirm,"previous_state":repo.state,"previous_version":repo.version}),
            )?;
            result = 202;
            json!({"operation_id":op,"repository_id":repo_id,"status":"waiting_for_sessions","version":repo.version+1,"previous_state":repo.state,"new_writes_blocked":true,"remaining_sessions":core.sessions.values().filter(|s|s.repo==*repo_id).count()})
        }
        ("POST", ["v1", "emergency-denies"]) => {
            admin(caller)?;
            let kind = text(body, "target_type")?;
            let target = text(body, "target_id")?;
            let reason = text(body, "reason")?;
            crate::label(reason).map_err(|_| anyhow::anyhow!("invalid_input"))?;
            ensure!(
                ["user", "key", "repository"].contains(&kind) && crate::valid_id(target),
                "invalid_input"
            );
            let deny = id();
            core.db.execute("INSERT INTO emergency_denies(id,target_type,target_id,reason,actor,created_at) VALUES(?,?,?,?,?,?)",params![deny,kind,target,reason,actor,now()])?;
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "emergency.deny",
                target,
                "completed",
                request,
                json!({"deny_id":deny,"target_type":kind,"reason":reason}),
            )?;
            json!({"id":deny,"enforcement":enforcement(core,|s|match kind{"user"=>s.user==target,"key"=>s.key==target,_=>s.repo==target})})
        }
        ("POST", ["v1", "emergency-denies", deny, "clear"]) => {
            admin(caller)?;
            ensure!(
                core.db.execute(
                    "UPDATE emergency_denies SET cleared_at=COALESCE(cleared_at,?) WHERE id=?",
                    params![now(), deny]
                )? > 0,
                "not_found"
            );
            store::bump(&core.db)?;
            store::audit(
                &core.db,
                actor,
                "emergency.clear",
                deny,
                "completed",
                request,
                json!({}),
            )?;
            json!({"id":deny,"cleared":true})
        }
        ("POST", ["v1", "repositories", repo_id, "exports"]) => {
            let repo = core.caller_access(caller, repo_id, true)?;
            ensure!(
                ["active", "archived"].contains(&repo.state.as_str()) && repo.barrier.is_none(),
                "conflict"
            );
            git::capacity(
                &core.cfg,
                core.reserved(),
                repo.measured_bytes.saturating_mul(3),
            )?;
            let op = id();
            operation_insert(core, &op, "export", repo_id, "pending")?;
            store::audit(
                &core.db,
                actor,
                "export.create",
                repo_id,
                "intent",
                &op,
                json!({}),
            )?;
            result = 202;
            json!({"operation_id":op})
        }
        ("POST", ["v1", "uploads"]) => {
            admin(caller)?;
            let output = crate::jobs::register(core, body)?;
            store::audit(
                &core.db,
                actor,
                "import.stage",
                output["upload_id"].as_str().unwrap(),
                "completed",
                request,
                json!({}),
            )?;
            result = 201;
            output
        }
        ("POST", ["v1", "repositories", repo_id, "maintenance"]) => {
            admin(caller)?;
            let repo = core.caller_access(caller, repo_id, true)?;
            ensure!(
                ["active", "archived"].contains(&repo.state.as_str()) && repo.barrier.is_none(),
                "conflict"
            );
            let mode = text(body, "mode")?;
            ensure!(["check", "repack"].contains(&mode), "invalid_input");
            let op = id();
            operation_insert(
                core,
                &op,
                &format!("maintenance-{mode}"),
                repo_id,
                "pending",
            )?;
            store::audit(
                &core.db,
                actor,
                "maintenance.request",
                repo_id,
                "intent",
                &op,
                json!({"mode":mode}),
            )?;
            result = 202;
            json!({"operation_id":op})
        }
        ("POST", ["v1", "url-imports"]) => {
            return crate::url_import::request(core, caller, body, None, request);
        }
        ("POST", ["v1", "url-imports", op, "retry"]) => {
            let repo_id: String = core
                .db
                .query_row(
                    "SELECT repository_id FROM url_imports WHERE operation_id=?",
                    [op],
                    |r| r.get(0),
                )
                .optional()?
                .context("not_found")?;
            let repo = core.caller_access(caller, &repo_id, true)?;
            etag(headers, repo.version)?;
            return crate::url_import::request(
                core,
                caller,
                body,
                Some((op, repo.version)),
                request,
            );
        }
        ("POST", ["v1", "imports"]) => {
            result = 202;
            crate::jobs::request_import(core, caller, body, request)?
        }
        _ => bail!("not_found"),
    };
    Ok(Reply(result, output))
}
pub fn operation_insert(core: &Core, op: &str, kind: &str, repo: &str, phase: &str) -> Result<()> {
    let queued: i64 = core.db.query_row(
        "SELECT count(*) FROM operations WHERE status IN('pending','running')",
        [],
        |r| r.get(0),
    )?;
    ensure!(queued < 256, "session admission limit");
    core.db.execute("INSERT INTO operations(id,kind,repository_id,phase,status,created_at,updated_at) VALUES(?,?,?,?,'pending',?,?)",params![op,kind,repo,phase,now(),now()])?;
    Ok(())
}
fn enforcement(core: &Core, affected: impl Fn(&crate::policy::Session) -> bool) -> Value {
    let count = core
        .sessions
        .values()
        .filter(|s| affected(s) && core.access(&s.key, &s.repo, s.write).is_err())
        .count();
    json!({"new_access_blocked":true,"all_affected_sessions_ended":count==0,"outstanding_sessions":count})
}
fn internal(
    core: &mut Core,
    kind: &str,
    method: &str,
    path: &str,
    body: &Value,
    peer: Peer,
) -> Result<Reply> {
    ensure!(method == "POST", "not_found");
    let data = match (kind, path) {
        ("lookup", "/lookup") => core.lookup(text(body, "public_key")?)?,
        ("sessions", "/admit") if body.get("repository_route").is_some() => core.admit_route(
            text(body, "key_id")?,
            text(body, "repository_route")?,
            boolean(body, "write", false)?,
            peer.pid,
            body.get("source_address").and_then(Value::as_str),
        )?,
        ("sessions", "/admit") => core.admit(
            text(body, "key_id")?,
            text(body, "repository_id")?,
            boolean(body, "write", false)?,
            peer.pid,
            body.get("source_address").and_then(Value::as_str),
        )?,
        ("sessions", "/check") => core.check(text(body, "capability")?)?,
        ("sessions", "/finish") => core.finish(text(body, "capability")?, text(body, "status")?)?,
        ("sessions", "/post-receive") => crate::ssh::receive(core, body, true)?,
        _ => bail!("not_found"),
    };
    Ok(Reply(200, data))
}
pub fn client(
    socket: &Path,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &Value,
    etag: Option<i64>,
    idem: Option<&str>,
) -> Result<(u16, Value)> {
    client_with_timeout(
        socket,
        method,
        path,
        token,
        body,
        (etag, idem),
        Duration::from_secs(10),
    )
}
pub fn session_client(
    socket: &Path,
    path: &str,
    body: &Value,
    seconds: u64,
) -> Result<(u16, Value)> {
    client_with_timeout(
        socket,
        "POST",
        path,
        None,
        body,
        (None, None),
        Duration::from_secs(seconds),
    )
}
fn client_with_timeout(
    socket: &Path,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &Value,
    metadata: (Option<i64>, Option<&str>),
    timeout: Duration,
) -> Result<(u16, Value)> {
    let (etag, idem) = metadata;
    ensure!(
        path.starts_with('/')
            && !path.contains(['\n', '\r', ' '])
            && ["GET", "POST", "PATCH", "PUT"].contains(&method),
        "invalid client request"
    );
    let mut stream = UnixStream::connect(socket).context("service unavailable")?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let data = serde_json::to_vec(body)?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        data.len()
    )?;
    if let Some(token) = token {
        ensure!(!token.contains(['\n', '\r']), "invalid token");
        write!(stream, "Authorization: Bearer {token}\r\n")?;
    }
    if let Some(v) = etag {
        write!(stream, "If-Match: \"{v}\"\r\n")?;
    }
    if let Some(key) = idem {
        ensure!(!key.contains(['\n', '\r']), "invalid idempotency key");
        write!(stream, "Idempotency-Key: {key}\r\n")?;
    }
    write!(stream, "\r\n")?;
    stream.write_all(&data)?;
    let mut out = Vec::new();
    stream.take(32 << 20).read_to_end(&mut out)?;
    let boundary = out
        .windows(4)
        .position(|s| s == b"\r\n\r\n")
        .context("invalid HTTP response")?;
    let head = std::str::from_utf8(&out[..boundary])?;
    let status = head
        .split_whitespace()
        .nth(1)
        .context("missing status")?
        .parse()?;
    let data = &out[boundary + 4..];
    let body = serde_json::from_slice(data).context("invalid JSON response")?;
    Ok((status, body))
}
