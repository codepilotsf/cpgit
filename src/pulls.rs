//! Repository-scoped review operations. The trusted API client asserts a regular
//! user. No service or application role substitutes for current membership.
mod comparison;
pub(crate) mod external;
use crate::{
    api::{Reply, etag},
    git, now,
    policy::{Core, Shared},
    store::{self, Repository},
};
use anyhow::{Context, Result, bail, ensure};
use axum::http::HeaderMap;
use comparison::Snapshot;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn allowed(op: &str, role: &str, author: bool) -> bool {
    match op {
        "list" | "view" | "compare" => matches!(role, "reader" | "writer" | "admin"),
        "create" | "comment" => matches!(role, "writer" | "admin"),
        "approve" | "request_changes" => !author && matches!(role, "writer" | "admin"),
        "edit" | "close" | "reopen" => role == "admin" || (author && role == "writer"),
        "merge" => role == "admin",
        _ => false,
    }
}

#[test]
fn permissions() {
    for (op, other, own) in [
        ("view", "rwa", "rwa"),
        ("list", "rwa", "rwa"),
        ("compare", "rwa", "rwa"),
        ("create", "wa", "wa"),
        ("comment", "wa", "wa"),
        ("approve", "wa", ""),
        ("request_changes", "wa", ""),
        ("edit", "a", "wa"),
        ("close", "a", "wa"),
        ("reopen", "a", "wa"),
        ("merge", "a", "a"),
    ] {
        for (role, ch) in [
            ("reader", 'r'),
            ("writer", 'w'),
            ("admin", 'a'),
            ("none", 'n'),
        ] {
            assert_eq!(allowed(op, role, false), other.contains(ch));
            assert_eq!(allowed(op, role, true), own.contains(ch));
        }
    }
}

pub fn pending(db: &Connection, repo: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pull_receipts WHERE repository_id=? AND response IS NULL)",
        [repo],
        |r| r.get(0),
    )?)
}

struct Request<'a> {
    repo: &'a str,
    op: &'a str,
    actor: &'a str,
    headers: &'a HeaderMap,
    input: &'a Value,
    key: &'a str,
    digest: String,
    correlation: &'a str,
    ssh: Option<(&'a str, &'a str)>,
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().context("invalid_input")
}
fn number(v: &Value) -> Result<i64> {
    v["number"]
        .as_i64()
        .filter(|n| *n > 0)
        .context("invalid_input")
}
fn cursor(v: &Value) -> Result<i64> {
    v.get("before").map_or(Ok(i64::MAX), |n| {
        n.as_i64().filter(|i| *i > 0).context("invalid_input")
    })
}

fn service_caller(c: &Core, headers: &HeaderMap) -> Result<String> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .context("unauthorized")?;
    let caller = store::authenticate(&c.db, token)?.context("unauthorized")?;
    ensure!(
        caller.admin && !store::denied(&c.db, "user", &caller.user_id)?,
        "forbidden"
    );
    Ok(caller.user_id)
}

// Inventory and individual reviews share the exact same source-read boundary.
fn readable(c: &Core, actor: &str, id: &str) -> Result<Option<(Repository, String)>> {
    let Some(role) = store::role(&c.db, actor, id)? else {
        return Ok(None);
    };
    let Some(repo) = store::repository(&c.db, id)? else {
        return Ok(None);
    };
    if store::denied(&c.db, "user", actor)?
        || store::denied(&c.db, "repository", id)?
        || c.db
            .query_row("SELECT service_admin FROM users WHERE id=?", [actor], |r| {
                r.get::<_, bool>(0)
            })?
        || !matches!(repo.state.as_str(), "active" | "archived")
        || repo.barrier.is_some()
        || store::purge_fence(&c.db, id)?
    {
        return Ok(None);
    }
    Ok(Some((repo, role)))
}

impl Request<'_> {
    fn write(&self) -> bool {
        !matches!(self.op, "list" | "view" | "compare")
    }
    fn access(&self, c: &Core) -> Result<(Repository, String, String)> {
        c.cfg.verify_volume()?;
        ensure!(!c.shutting_down, "service draining");
        let principal = if let Some((key, route)) = self.ssh {
            ensure!(
                c.resolve_route(route)?.as_deref() == Some(self.repo),
                "not_found"
            );
            let (user, _) = c
                .access(key, self.repo, self.write())
                .map_err(|_| anyhow::anyhow!("not_found"))?;
            ensure!(user == self.actor, "not_found");
            format!("ssh:{key}")
        } else {
            service_caller(c, self.headers)?
        };
        let (repo, role) = readable(c, self.actor, self.repo)?.context("not_found")?;
        if self.write() {
            ensure!(repo.state == "active" && role != "reader", "forbidden");
            ensure!(!pending(&c.db, self.repo)?, "conflict");
            if self.op == "merge" {
                ensure!(role == "admin", "forbidden");
            }
        }
        Ok((repo, role, principal))
    }

    fn replay(&self, db: &Connection) -> Result<Option<Reply>> {
        if !self.write() {
            return Ok(None);
        }
        let prior = db
            .query_row(
                "SELECT digest,response FROM pull_receipts WHERE actor=? AND key=?",
                params![self.actor, self.key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        if let Some((hash, body)) = prior {
            ensure!(hash == self.digest, "conflict");
            let value: Value = serde_json::from_str(&body.context("conflict")?)?;
            ensure!(value.get("failed").is_none(), "conflict");
            return Ok(Some(Reply(200, value)));
        }
        Ok(None)
    }
    fn validate(&self) -> Result<()> {
        let fields: &[&str] = match self.op {
            "list" => &["state", "before"],
            "compare" => &["source", "target"],
            "view" => &["number", "before"],
            "create" => &["source", "target", "title", "body", "head", "target_oid"],
            "comment" => &["number", "body"],
            "edit" => &["number", "title", "body"],
            "close" => &["number"],
            "approve" | "request_changes" | "merge" | "reopen" => &["number", "head", "target_oid"],
            _ => bail!("not_found"),
        };
        ensure!(
            self.input.as_object().is_some_and(|obj| obj
                .keys()
                .all(|k| k == "acting_user_id" || fields.contains(&k.as_str()))),
            "invalid_input"
        );
        if self.write() {
            ensure!(!self.key.is_empty(), "idempotency_required");
            ensure!(
                self.key.len() <= 128
                    && self
                        .key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
                "invalid_input"
            );
        }

        if fields.contains(&"title") {
            let title = field(self.input, "title")?;
            ensure!(
                !title.trim().is_empty() && crate::label(title).is_ok(),
                "invalid_input"
            );
        }
        if fields.contains(&"body") {
            let body = field(self.input, "body")?;
            ensure!(
                body.len() <= 8192
                    && !body.contains('\0')
                    && (self.op != "comment" || !body.trim().is_empty()),
                "invalid_input"
            );
        }
        Ok(())
    }
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let mut obj = json!({});
    for (i, name) in r.as_ref().column_names().enumerate() {
        obj[name] = match r.get_ref(i)? {
            rusqlite::types::ValueRef::Integer(v) => json!(v),
            rusqlite::types::ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
            _ => Value::Null,
        };
    }
    Ok(obj)
}
fn pull(db: &Connection, repo: &str, n: i64) -> Result<Value> {
    db.query_row("SELECT p.*,u.display_name AS author FROM pull_requests p JOIN users u ON u.id=p.author_id WHERE repository_id=? AND number=?",params![repo,n],row).optional()?.context("not_found")
}
fn page(db: &Connection, sql: &str, args: impl rusqlite::Params, field: &str) -> Result<Value> {
    let mut stmt = db.prepare(sql)?;
    let mut entries = stmt
        .query_map(args, row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let more = entries.len() > 20;
    entries.truncate(20);
    Ok(json!({"items":entries,"next_before":if more {entries[19][field].clone()}else{Value::Null}}))
}
fn reviews(db: &Connection, repo: &str, n: i64, cmp: &Value) -> Result<&'static str> {
    let (requests,approvals):(i64,i64)=db.query_row(
        "SELECT count(*) FILTER(WHERE action='request_changes'), count(*) FILTER(WHERE action='approve') FROM pull_events WHERE id IN
         (SELECT max(id) FROM pull_events WHERE repository_id=? AND number=? AND head=? AND target_oid=? AND action IN ('approve','request_changes') GROUP BY actor)",
        params![repo,n,cmp["head"].as_str(),cmp["target_oid"].as_str()],|r|Ok((r.get(0)?,r.get(1)?)))?;
    Ok(if requests > 0 {
        "changes_requested"
    } else if approvals > 0 {
        "approved"
    } else {
        "unreviewed"
    })
}

static SLOTS: crate::admission::Slots = crate::admission::Slots::new(2);

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentRequest {
    route: String,
    op: String,
    body: Value,
    version: Option<i64>,
    idempotency_key: Option<String>,
}

pub fn agent(shared: &Shared, mut envelope: Value, uid: u32, correlation: &str) -> Result<Reply> {
    let c = shared.lock().unwrap();
    ensure!(uid == c.cfg.git_uid, "forbidden");
    let data: AgentRequest =
        serde_json::from_value(envelope.get_mut("request").context("invalid_input")?.take())
            .context("invalid_input")?;
    let key = field(&envelope, "key_id")?;
    ensure!(
        crate::valid_id(key)
            && matches!(
                data.op.as_str(),
                "list" | "compare" | "view" | "create" | "edit" | "comment"
            ),
        "forbidden"
    );
    ensure!(
        data.body.is_object() && data.body.get("acting_user_id").is_none(),
        "invalid_input"
    );
    let repo = c.resolve_route(&data.route)?.context("not_found")?;
    let (actor, _) = c
        .access(key, &repo, false)
        .map_err(|_| anyhow::anyhow!("not_found"))?;
    drop(c);
    let mut headers = HeaderMap::new();
    if let Some(version) = data.version {
        headers.insert("if-match", format!("\"{version}\"").parse()?);
    }
    let digest = crate::digest(
        format!("ssh/{repo}/{}/{:?}/{}", data.op, data.version, data.body).as_bytes(),
    );
    let req = Request {
        repo: &repo,
        op: &data.op,
        actor: &actor,
        headers: &headers,
        input: &data.body,
        key: data.idempotency_key.as_deref().unwrap_or_default(),
        digest,
        correlation,
        ssh: Some((key, &data.route)),
    };
    req.validate()?;
    let mut reply = execute(shared, &req)?;
    reply.1["repository_id"] = json!(repo);
    Ok(reply)
}

pub fn handle(
    shared: &Shared,
    path: &str,
    headers: &HeaderMap,
    input: Value,
    correlation: &str,
) -> Result<Reply> {
    let parts = path.split('/').collect::<Vec<_>>();
    let ["", "v1", "repositories", repo, "pulls", op] = parts.as_slice() else {
        bail!("not_found")
    };
    let actor = field(&input, "acting_user_id")?;
    ensure!(
        crate::valid_id(repo) && crate::valid_id(actor),
        "invalid_input"
    );
    let key = headers
        .get("idempotency-key")
        .and_then(|s| s.to_str().ok())
        .unwrap_or("");
    let digest =
        crate::digest(format!("{path}\n{:?}\n{input}", headers.get("if-match")).as_bytes());
    let req = Request {
        repo,
        op,
        actor,
        headers,
        input: &input,
        key,
        digest,
        correlation,
        ssh: None,
    };
    req.validate()?;
    execute(shared, &req)
}

fn execute(shared: &Shared, req: &Request) -> Result<Reply> {
    let (repo, op, actor, v) = (req.repo, req.op, req.actor, req.input);
    let mut c = shared.lock().unwrap();
    let (record, role, _) = req.access(&c)?;
    if let Some(reply) = req.replay(&c.db)? {
        return Ok(reply);
    }
    if op == "list" {
        let state = field(v, "state")?;
        ensure!(
            matches!(state, "open" | "closed" | "merged"),
            "invalid_input"
        );
        let mut list = page(
            &c.db,
            "SELECT number,title,source,target,updated_at,p.created_at,display_name AS author FROM pull_requests p JOIN users u ON p.author_id=u.id WHERE repository_id=? AND state=? AND number<? ORDER BY number DESC LIMIT 21",
            params![repo, state, cursor(v)?],
            "number",
        )?;
        list["role"] = json!(role);
        list["default_branch"] = json!(record.default_branch);
        list["writable"] = json!(record.state == "active" && role != "reader");
        return Ok(Reply(200, list));
    }
    let initial = matches!(op, "create" | "compare");
    let mut pr = if initial {
        json!({"source":field(v,"source")?,"target":if v.get("target").is_some(){field(v,"target")?}else{&record.default_branch}})
    } else {
        pull(&c.db, repo, number(v)?)?
    };
    let author = pr["author_id"] == actor;
    ensure!(req.ssh.is_none() || op != "edit" || author, "forbidden");
    ensure!(allowed(op, &role, author), "forbidden");
    if req.write() && !initial {
        etag(
            req.headers,
            pr["version"].as_i64().context("missing version")?,
        )?;
        ensure!(
            pr["state"] == if op == "reopen" { "closed" } else { "open" },
            "conflict"
        );
    }
    drop(c);
    let _slot = SLOTS.wait(actor, repo)?;
    c = shared.lock().unwrap();
    let (after_wait, _, _) = req.access(&c)?;
    ensure!(after_wait.version == record.version, "stale_etag");
    if let Some(reply) = req.replay(&c.db)? {
        return Ok(reply);
    }
    let mut cfg = c.cfg.clone();
    cfg.job_deadline = Some(Instant::now() + Duration::from_secs(8));
    let lock = git::lock(&cfg, repo, op == "merge").context("repository writer busy")?;
    drop(c);
    let path = git::verify_identity(&cfg, &record)?;
    let snapshot = Snapshot {
        cfg: &cfg,
        path: &path,
    };
    // No incoming pack or ref creation. Both commits must already be direct
    // branch tips, so updating the target adds no reachable objects or refs.
    if op == "merge" {
        snapshot.check_ref_count()?;
    }
    let source = field(&pr, "source")?;
    let target = field(&pr, "target")?;
    let mut cmp = snapshot.compare(
        source,
        target,
        matches!(op, "compare" | "view" | "merge") && pr["state"] != "merged",
    )?;
    if pr["state"] == "merged" {
        cmp = json!({"source":source,"target":target,"head":pr["head"],"target_oid":pr["target_oid"],"base":pr["base"],"status":"merged","live":cmp});
        snapshot.details(&mut cmp, field(&pr, "base")?, field(&pr, "head")?);
    }
    let size = if op == "merge" {
        git::allocated(&path)?
    } else {
        0
    };
    c = shared.lock().unwrap();
    let (current, role, caller) = req.access(&c)?;
    ensure!(current.version == record.version, "stale_etag");
    if let Some(reply) = req.replay(&c.db)? {
        return Ok(reply);
    }
    ensure!(allowed(op, &role, author), "forbidden");
    let db = &c.db;
    let n = if initial { 0 } else { number(v)? };
    if !initial {
        ensure!(pull(db, repo, n)?["version"] == pr["version"], "stale_etag");
    }
    let existing=db.query_row("SELECT number FROM pull_requests WHERE repository_id=? AND source=? AND target=? AND state='open'",params![repo,source,target],|r|r.get::<_,i64>(0)).optional()?;
    if op == "compare" {
        cmp["repository_id"] = json!(repo);
        cmp["existing"] = json!(existing);
        return Ok(Reply(200, cmp));
    }
    let review = reviews(db, repo, n, &cmp)?;
    if op == "view" {
        let mut events = page(
            db,
            "SELECT e.*,u.display_name AS name FROM pull_events e JOIN users u ON u.id=e.actor WHERE repository_id=? AND number=? AND e.id<? ORDER BY e.id DESC LIMIT 21",
            params![repo, n, cursor(v)?],
            "id",
        )?;
        if let Some(items) = events["items"].as_array_mut() {
            for e in items {
                e["stale"] =
                    json!(e["head"] != cmp["head"] || e["target_oid"] != cmp["target_oid"]);
            }
        }
        pr["events"] = events;
        pr["role"] = json!(role);
        pr["own"] = json!(author);
        pr["writable"] = json!(current.state == "active" && role != "reader");
        pr["review"] = json!(review);
        pr["comparison"] = cmp;

        pr["blocked"] = json!(if pr["state"] != "open" {
            "not_open"
        } else if current.state != "active" {
            "archived"
        } else if pr["comparison"]["status"] != "fast_forward" {
            field(&pr["comparison"], "status")?
        } else if pr["comparison"]["changes"]["unavailable"] == true {
            "diff_unavailable"
        } else if review == "changes_requested" {
            "changes_requested"
        } else if role != "admin" {
            "admin_required"
        } else if pending(db, repo)? {
            "pending"
        } else if db.query_row("SELECT EXISTS(SELECT 1 FROM operations WHERE repository_id=? AND status IN ('pending','running'))",[repo],|r|r.get::<_,bool>(0))? {
            "busy"
        } else if current.measured_bytes.saturating_add(current.measured_bytes/100+65536) > current.quota_bytes {
            "quota"
        } else {
            ""
        });
        return Ok(Reply(200, pr));
    }
    if matches!(
        op,
        "create" | "reopen" | "merge" | "approve" | "request_changes"
    ) {
        ensure!(
            matches!(cmp["status"].as_str(), Some("fast_forward" | "diverged")),
            "conflict"
        );
        ensure!(
            field(v, "head")? == cmp["head"] && field(v, "target_oid")? == cmp["target_oid"],
            "stale_etag"
        );
    }
    if op == "reopen" {
        ensure!(existing.is_none(), "conflict");
    }
    if op == "merge" {
        ensure!(
            review != "changes_requested"
                && cmp["status"] == "fast_forward"
                && cmp["changes"]["unavailable"] != true,
            "conflict"
        );
        ensure!(!c.sessions.values().any(|s|s.repo==repo) && !db.query_row("SELECT EXISTS(SELECT 1 FROM operations WHERE repository_id=? AND status IN ('pending','running'))",[repo],|r|r.get::<_,bool>(0))?,"conflict");
        ensure!(
            size.max(current.measured_bytes)
                .saturating_add(size / 100)
                .saturating_add(65536)
                <= current.quota_bytes,
            "conflict"
        );
    }
    // Metadata lives on the policy volume. Leave control and audit headroom
    // even for comment-only writes and duplicate-create receipts.
    git::capacity(&cfg, c.reserved(), 256 << 10)?;
    let tx = db.unchecked_transaction()?;
    crate::admission::metadata(&tx, "pull", actor, Some(repo), 4096 + v.to_string().len())?;
    let time = now();
    let head = cmp["head"].as_str();
    let old = cmp["target_oid"].as_str();
    let base = cmp["base"].as_str();
    let body = v["body"].as_str().unwrap_or("");
    let duplicate = op == "create" && existing.is_some();
    let n = if op == "create" {
        if let Some(n) = existing {
            n
        } else {
            let next: i64 = tx.query_row(
                "SELECT coalesce(max(number),0)+1 FROM pull_requests WHERE repository_id=?",
                [repo],
                |r| r.get(0),
            )?;
            tx.execute("INSERT INTO pull_requests(repository_id,number,author_id,source,target,title,body,created_at,updated_at,head,target_oid,base) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",params![repo,next,actor,source,target,field(v,"title")?,body,time,time,head,old,base])?;
            next
        }
    } else {
        if op == "edit" {
            tx.execute(
                "UPDATE pull_requests SET title=?,body=? WHERE repository_id=? AND number=?",
                params![field(v, "title")?, body, repo, n],
            )?;
        }
        let state = if op == "close" { "closed" } else { "open" };
        tx.execute("UPDATE pull_requests SET state=?,version=version+1,updated_at=?,head=coalesce(?,head),target_oid=coalesce(?,target_oid),base=coalesce(?,base) WHERE repository_id=? AND number=?",params![state,time,head,old,base,repo,n])?;
        n
    };
    let out = json!({"number":n,"repository_id":repo,"head":head,"existing":duplicate,"version":pull(&tx,repo,n)?["version"]});
    if !duplicate && op != "merge" {
        tx.execute("INSERT INTO pull_events(repository_id,number,actor,action,body,head,target_oid,created_at) VALUES(?,?,?,?,?,?,?,?)",params![repo,n,actor,op,if op=="comment"{body}else{""},head,old,time])?;
    }
    tx.execute(
        "INSERT INTO pull_receipts VALUES(?,?,?,?,?,?,?,?)",
        params![
            repo,
            n,
            actor,
            req.key,
            req.digest,
            caller,
            req.correlation,
            (op != "merge").then(|| out.to_string())
        ],
    )?;
    store::audit(
        &tx,
        actor,
        &format!("pull.{op}"),
        repo,
        if op == "merge" { "intent" } else { "completed" },
        req.correlation,
        json!({"caller":caller,"number":n,"head":head,"target_oid":old,"review":review,"existing":duplicate}),
    )?;
    tx.commit()?;
    if op != "merge" {
        return Ok(Reply(200, out));
    }
    drop(c);
    // The admission fence and exclusive lock survive the gap between SQL
    // transactions. Even on timeout, resolve the actual target before answering.
    let _outcome = snapshot.update(
        source,
        target,
        field(&cmp, "head")?,
        field(&cmp, "target_oid")?,
        &lock,
    );
    // Give observation its own deadline even if the mutation timed out.
    let mut observation = cfg.clone();
    observation.job_deadline = None;
    let actual = Snapshot {
        cfg: &observation,
        path: &path,
    }
    .tip(target)?;
    let measured = git::allocated(&path)?;
    finish(
        &shared.lock().unwrap().db,
        repo,
        actual.as_deref(),
        measured,
    )
}

fn finish(db: &Connection, repo: &str, actual: Option<&str>, size: u64) -> Result<Reply> {
    let tx = db.unchecked_transaction()?;
    let intent = tx.query_row(
        "SELECT * FROM pull_receipts WHERE repository_id=? AND response IS NULL",
        [repo],
        row,
    )?;
    let n = number(&intent)?;
    let pr = pull(&tx, repo, n)?;
    let actor = field(&intent, "actor")?;
    let head = field(&pr, "head")?;
    let old = field(&pr, "target_oid")?;
    let time = now();
    let ok = actual == Some(head);
    let result = if ok {
        "completed"
    } else if actual == Some(old) {
        "failed"
    } else {
        "unknown"
    };
    let out = if ok {
        tx.execute("UPDATE pull_requests SET state='merged',result=head,merged_by=?,merged_at=?,updated_at=? WHERE repository_id=? AND number=?",params![actor,time,time,repo,n])?;
        tx.execute("INSERT INTO pull_events(repository_id,number,actor,action,body,head,target_oid,created_at) VALUES(?,?,?,'merge','',?,?,?)",params![repo,n,actor,head,old,time])?;
        json!({"repository_id":repo,"number":n,"head":head,"result":head,"version":pr["version"]})
    } else {
        json!({"failed":result})
    };
    tx.execute(
        "UPDATE repositories SET measured_bytes=?,measured_at=? WHERE id=?",
        params![i64::try_from(size)?, time, repo],
    )?;
    tx.execute(
        "UPDATE pull_receipts SET response=? WHERE repository_id=? AND response IS NULL",
        params![out.to_string(), repo],
    )?;
    store::audit(
        &tx,
        actor,
        "pull.merge",
        repo,
        result,
        field(&intent, "correlation")?,
        json!({"caller":intent["caller"],"number":n,"ref":format!("refs/heads/{}",field(&pr,"target")?),"head":head,"target_oid":old,"actual":actual}),
    )?;
    tx.commit()?;
    ensure!(ok, "conflict");
    Ok(Reply(200, out))
}

// Before opening any sockets, observe interrupted transactions. Never reissue Git.
pub fn recover(shared: &Shared) -> Result<()> {
    let c = shared.lock().unwrap();
    let mut stmt=c.db.prepare("SELECT p.* FROM pull_requests p JOIN pull_receipts r USING(repository_id,number) WHERE r.response IS NULL")?;
    let rows = stmt
        .query_map([], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    for pr in rows {
        let repo = field(&pr, "repository_id")?;
        let record = store::repository(&c.db, repo)?.context("missing repository")?;
        let _lock = git::lock(&c.cfg, repo, true)?;
        let path = git::verify_identity(&c.cfg, &record)?;
        let actual = Snapshot {
            cfg: &c.cfg,
            path: &path,
        }
        .tip(field(&pr, "target")?)?;
        if let Err(err) = finish(&c.db, repo, actual.as_deref(), git::allocated(&path)?)
            && pending(&c.db, repo)?
        {
            return Err(err);
        }
    }
    Ok(())
}

// Augment one bounded metadata page. Only the management API can request
// this. No Git child holds the policy mutex, and the whole page shares one
// deadline and one of the two comparison slots.
pub fn inventory(
    shared: &Shared,
    headers: &HeaderMap,
    actor: &str,
    page: &mut Value,
) -> Result<()> {
    let mut cfg = {
        let core = shared.lock().unwrap();
        service_caller(&core, headers)?;
        ensure!(crate::valid_id(actor), "invalid_input");
        ensure!(!core.shutting_down, "service draining");
        core.cfg.clone()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    cfg.job_deadline = Some(deadline);
    let slot = SLOTS.acquire(actor, "inventory");
    let mut partial = false;
    let items = page["items"].as_array_mut().context("invalid inventory")?;
    let mut tips = std::collections::HashMap::new();
    for item in items.iter() {
        let id = field(item, "id")?;
        let Some((repo, _)) = readable(&shared.lock().unwrap(), actor, id)? else {
            continue;
        };
        if slot.is_err() || Instant::now() >= deadline {
            partial = true;
            break;
        }
        let read_tip = || -> Result<Value> {
            let _lock = git::lock(&cfg, id, false)?;
            let path = git::verify_identity(&cfg, &repo)?;
            Snapshot {
                cfg: &cfg,
                path: &path,
            }
            .latest(&repo.default_branch)
        };
        match read_tip() {
            Ok(commit) => {
                tips.insert(id.to_owned(), commit);
            }
            Err(_) => {
                partial = true;
            }
        }
    }
    // Recheck the token and every membership after the last slow read.
    let core = shared.lock().unwrap();
    core.cfg.verify_volume()?;
    ensure!(!core.shutting_down, "service draining");
    service_caller(&core, headers)?;
    for item in items.iter_mut() {
        let id = field(item, "id")?;
        let Some(commit) = tips.remove(id) else {
            continue;
        };
        let Some((current, _)) = readable(&core, actor, id)? else {
            continue;
        };
        if item["version"] != current.version {
            partial = true;
            continue;
        }
        let (count, latest): (i64, Option<i64>) = core.db.query_row(
            "SELECT count(*) FILTER (WHERE state='open'), max(updated_at)
             FROM pull_requests WHERE repository_id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        item["activity"] = json!({"open_prs":count,"last_pr_at":latest,"last_commit":commit});
    }
    page["activity_error"] = json!(partial);
    Ok(())
}
