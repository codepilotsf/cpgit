use crate::{config::Config, digest, id, now};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
};

pub const SCHEMA_VERSION: i64 = 8;

pub fn open(cfg: &Config) -> Result<Connection> {
    let path = cfg.data_root.join("control/service.sqlite3");
    if path.exists() {
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            meta.is_file()
                && meta.nlink() == 1
                && meta.uid() == unsafe { libc::geteuid() }
                && meta.mode() & 0o077 == 0,
            "unsafe policy database"
        );
    }
    let mut db = Connection::open(&path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    db.busy_timeout(std::time::Duration::from_secs(3))?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
    ensure!(
        rusqlite::version_number() >= 3051003,
        "SQLite needs WAL-reset fix"
    );
    let initialized: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='schema_migrations')",
        [],
        |r| r.get(0),
    )?;
    if !initialized {
        db.execute_batch(&format!(
            "BEGIN IMMEDIATE; {} COMMIT;",
            include_str!("schema.sql")
        ))?;
    }
    let version: i64 = db.query_row("SELECT max(version) FROM schema_migrations", [], |r| {
        r.get(0)
    })?;
    ensure!(
        (1..=SCHEMA_VERSION).contains(&version),
        "unsupported schema version"
    );
    // A pre-release PR build used version 5 without the deployed web schema.
    // Refuse that incompatible layout before writing any migration records.
    if version == 5 {
        ensure!(
            db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='web_accounts')", [], |r| r.get::<_, bool>(0))?,
            "unsupported schema 5 layout"
        );
    }
    if version == 1 {
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE repository_routes(name TEXT PRIMARY KEY, repository_id TEXT NOT NULL UNIQUE REFERENCES repositories(id));
             CREATE TRIGGER route_no_update BEFORE UPDATE ON repository_routes BEGIN SELECT RAISE(ABORT,'clone names are immutable'); END;
             CREATE TRIGGER route_no_delete BEFORE DELETE ON repository_routes BEGIN SELECT RAISE(ABORT,'clone names remain reserved'); END;",
        )?;
        let repos = {
            let mut stmt = tx.prepare("SELECT id,name FROM repositories ORDER BY created_at,id")?;
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for (repo, name) in repos {
            let clone_name = reserve_clone_name(&tx, &repo, &name, None)?;
            audit(
                &tx,
                "service",
                "repository.clone_name",
                &repo,
                "completed",
                &id(),
                json!({"clone_name":clone_name,"schema_version":2}),
            )?;
        }
        tx.execute("INSERT INTO schema_migrations VALUES(2,?)", [now()])?;
        tx.commit()?;
    }
    if version <= 2 {
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE repository_routes_v3(name TEXT PRIMARY KEY NOT NULL, repository_id TEXT NOT NULL REFERENCES repositories(id), active INTEGER NOT NULL DEFAULT 1 CHECK(active IN(0,1)));
             INSERT INTO repository_routes_v3(name,repository_id) SELECT name,repository_id FROM repository_routes;
             DROP TABLE repository_routes;
             ALTER TABLE repository_routes_v3 RENAME TO repository_routes;
             CREATE UNIQUE INDEX repository_current_route ON repository_routes(repository_id) WHERE active=1;
             CREATE TRIGGER route_no_update BEFORE UPDATE OF name,repository_id ON repository_routes BEGIN SELECT RAISE(ABORT,'clone name ownership is immutable'); END;
             CREATE TRIGGER route_no_delete BEFORE DELETE ON repository_routes BEGIN SELECT RAISE(ABORT,'clone names remain reserved'); END;",
        )?;
        audit(
            &tx,
            "service",
            "service.schema_migration",
            "service",
            "completed",
            &id(),
            json!({"schema_version":3}),
        )?;
        tx.execute("INSERT INTO schema_migrations VALUES(3,?)", [now()])?;
        tx.commit()?;
    }
    if version <= 3 {
        // SQLite cannot widen an existing CHECK constraint. Rebuild the table with
        // foreign keys disabled, then verify every retained reference before use.
        db.execute_batch("PRAGMA foreign_keys=OFF;")?;
        let migrated = (|| -> Result<()> {
            let tx = db.transaction()?;
            tx.execute_batch(
                "CREATE TABLE repositories_v4(id TEXT PRIMARY KEY, name TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN('provisioning','active','archived','deleted','error','purged')), barrier TEXT CHECK(barrier IN('writes','all')), default_branch TEXT NOT NULL, object_format TEXT NOT NULL CHECK(object_format IN('sha1','sha256')), quota_bytes INTEGER NOT NULL CHECK(quota_bytes>0), measured_bytes INTEGER NOT NULL DEFAULT 0, measured_at INTEGER, version INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL, purged_at INTEGER);
                 INSERT INTO repositories_v4(id,name,state,barrier,default_branch,object_format,quota_bytes,measured_bytes,measured_at,version,created_at,purged_at) SELECT id,name,state,barrier,default_branch,object_format,quota_bytes,measured_bytes,measured_at,version,created_at,NULL FROM repositories;
                 DROP TABLE repositories;
                 ALTER TABLE repositories_v4 RENAME TO repositories;",
            )?;
            audit(
                &tx,
                "service",
                "service.schema_migration",
                "service",
                "completed",
                &id(),
                json!({"schema_version":4}),
            )?;
            tx.execute("INSERT INTO schema_migrations VALUES(4,?)", [now()])?;
            tx.commit()?;
            Ok(())
        })();
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        migrated?;
        let broken: i64 =
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })?;
        ensure!(broken == 0, "schema migration broke foreign keys");
    }
    if version <= 4 {
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("web_schema.sql"))?;
        audit(
            &tx,
            "service",
            "service.schema_migration",
            "service",
            "completed",
            &id(),
            json!({"schema_version":5}),
        )?;
        tx.execute("INSERT INTO schema_migrations VALUES(5,?)", [now()])?;
        tx.commit()?;
    }
    if version <= 5 {
        let tx = db.transaction()?;
        tx.execute_batch("CREATE TABLE url_imports(operation_id TEXT PRIMARY KEY REFERENCES operations(id), repository_id TEXT NOT NULL REFERENCES repositories(id), source_url TEXT NOT NULL, actor TEXT NOT NULL REFERENCES users(id), actor_version INTEGER NOT NULL, upload_id TEXT REFERENCES uploads(id), created_at INTEGER NOT NULL);")?;
        audit(
            &tx,
            "service",
            "service.schema_migration",
            "service",
            "completed",
            &id(),
            json!({"schema_version":6}),
        )?;
        tx.execute("INSERT INTO schema_migrations VALUES(6,?)", [now()])?;
        tx.commit()?;
    }
    if version < 7 {
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("pulls.sql"))?;
        audit(
            &tx,
            "service",
            "service.schema_migration",
            "service",
            "completed",
            &id(),
            json!({"schema_version":7}),
        )?;
        tx.execute("INSERT INTO schema_migrations VALUES(7,?)", [now()])?;
        tx.commit()?;
    }
    if version < 8 {
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE admission_usage(class TEXT NOT NULL, subject TEXT NOT NULL,
             day INTEGER NOT NULL, used INTEGER NOT NULL, PRIMARY KEY(class,subject));
             CREATE TABLE operation_actors(operation_id TEXT PRIMARY KEY REFERENCES operations ON DELETE CASCADE,
             actor TEXT NOT NULL REFERENCES users);
             INSERT INTO operation_actors SELECT operation_id,actor FROM url_imports;
             INSERT OR IGNORE INTO operation_actors
                SELECT o.id,u.id FROM operations o JOIN audit_events e ON e.target=o.repository_id
                JOIN users u ON u.id=e.actor WHERE o.status IN ('pending','running')
                AND e.result='intent' AND (e.correlation_id=o.id OR json_extract(e.details,'$.operation_id')=o.id);
             CREATE INDEX queued_jobs ON operations(created_at,id) WHERE status IN ('pending','running');
             CREATE INDEX key_owner ON ssh_keys(user_id,created_at);
             CREATE INDEX receipt_operation ON idempotency_records(json_extract(response,'$.operation_id'));"
        )?;
        audit(
            &tx,
            "service",
            "service.schema_migration",
            "service",
            "completed",
            &id(),
            json!({"schema_version":8}),
        )?;
        tx.execute("INSERT INTO schema_migrations VALUES(8,?)", [now()])?;
        tx.commit()?;
    }
    Ok(db)
}

pub fn valid_clone_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.as_bytes()[name.len() - 1].is_ascii_alphanumeric()
}

/// Reserve a public name in the policy store, never in the filesystem.
pub fn reserve_clone_name(
    db: &Connection,
    repo: &str,
    display: &str,
    requested: Option<&str>,
) -> Result<String> {
    let mut stem = String::new();
    for b in display.bytes() {
        if b.is_ascii_alphanumeric() {
            stem.push((b as char).to_ascii_lowercase());
        } else if !stem.is_empty() && !stem.ends_with('-') {
            stem.push('-');
        }
        if stem.len() == 64 {
            break;
        }
    }
    let stem = stem.trim_end_matches('-');
    let stem = if stem.is_empty() { "repository" } else { stem };
    let mut name = requested.unwrap_or(stem).to_owned();
    ensure!(valid_clone_name(&name), "invalid_input");
    let mut suffix = 2_u64;
    while db.query_row(
        "SELECT EXISTS(SELECT 1 FROM repository_routes WHERE name=?)",
        [&name],
        |r| r.get::<_, bool>(0),
    )? {
        ensure!(requested.is_none(), "conflict");
        name = format!("{stem}-{suffix}");
        suffix += 1;
    }
    db.execute(
        "INSERT INTO repository_routes(name,repository_id) VALUES(?,?)",
        params![name, repo],
    )?;
    Ok(name)
}

pub fn clone_name(db: &Connection, repo: &str) -> Result<String> {
    Ok(db.query_row(
        "SELECT name FROM repository_routes WHERE repository_id=? AND active=1",
        [repo],
        |r| r.get(0),
    )?)
}

/// Caller must hold the management transaction. Old names remain reserved but
/// stop resolving as soon as the rename commits.
pub fn rename_clone_name(db: &Connection, repo: &str, name: &str) -> Result<()> {
    ensure!(valid_clone_name(name), "invalid_input");
    let owner = db
        .query_row(
            "SELECT repository_id FROM repository_routes WHERE name=?",
            [name],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    ensure!(owner.as_deref().is_none_or(|id| id == repo), "conflict");
    if owner.is_none() {
        let count: i64 = db.query_row(
            "SELECT count(*) FROM repository_routes WHERE repository_id=?",
            [repo],
            |r| r.get(0),
        )?;
        ensure!(count < 32, "rate_limited");
    }
    db.execute(
        "UPDATE repository_routes SET active=0 WHERE repository_id=? AND active=1",
        [repo],
    )?;
    if owner.is_some() {
        db.execute("UPDATE repository_routes SET active=1 WHERE name=?", [name])?;
    } else {
        db.execute(
            "INSERT INTO repository_routes(name,repository_id) VALUES(?,?)",
            params![name, repo],
        )?;
    }
    Ok(())
}
/// The irreversible purge admission fence. Once the intent commits, every purge
/// operation that has not reached `completed` keeps the repository closed —
/// including a failed or partially executed attempt, and across restarts. Purge
/// rows are retained metadata, so this is durable without in-memory state.
pub fn purge_fence(db: &Connection, repo: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM operations WHERE repository_id=? AND kind='purge' AND status<>'completed')",
        [repo],
        |r| r.get(0),
    )?)
}
pub fn bootstrap(cfg: &Config) -> Result<Value> {
    bootstrap_with_email(cfg, None)
}
pub fn bootstrap_with_email(cfg: &Config, email: Option<&str>) -> Result<Value> {
    let email = email.map(crate::web_auth::normalize_email).transpose()?;
    cfg.prepare()?;
    let _lock = cfg.ownership_lock()?;
    let mut db = open(cfg)?;
    let count: i64 = db.query_row("SELECT count(*) FROM users", [], |r| r.get(0))?;
    ensure!(
        count == 0,
        "already bootstrapped; use offline recovery deliberately"
    );
    let tx = db.transaction()?;
    let user = id();
    let token = crate::secret()?;
    let token_id = id();
    tx.execute("INSERT INTO users(id,display_name,enabled,service_admin,created_at) VALUES(?,'Local operator',1,1,?)",params![user,now()])?;
    if let Some(email) = email {
        tx.execute(
            "INSERT INTO web_accounts(user_id,email) VALUES(?,?)",
            params![user, email],
        )?;
    }
    tx.execute("INSERT INTO api_tokens(id,digest,user_id,scopes,repositories,created_at) VALUES(?,?,?,'[\"admin\"]','[]',?)",params![token_id,digest(token.as_bytes()),user,now()])?;
    audit(
        &tx,
        &user,
        "service.bootstrap",
        &user,
        "completed",
        &id(),
        json!({"token_id":token_id}),
    )?;
    tx.commit()?;
    Ok(
        json!({"user_id":user,"token_id":token_id,"token":token,"warning":"Store this token securely; it will not be shown again."}),
    )
}
pub fn revision(db: &Connection) -> Result<i64> {
    Ok(db.query_row("SELECT revision FROM policy WHERE id=1", [], |r| r.get(0))?)
}
pub fn bump(db: &Connection) -> Result<()> {
    db.execute("UPDATE policy SET revision=revision+1 WHERE id=1", [])?;
    Ok(())
}
pub fn audit(
    db: &Connection,
    actor: &str,
    action: &str,
    target: &str,
    result: &str,
    correlation: &str,
    details: Value,
) -> Result<()> {
    let details = serde_json::to_string(&details)?;
    ensure!(details.len() <= 65536, "audit event too large");
    db.execute("INSERT INTO audit_events(timestamp,actor,action,target,result,correlation_id,policy_revision,details) VALUES(?,?,?,?,?,?,?,?)",params![now(),actor,action,target,result,correlation,revision(db)?,details])?;
    Ok(())
}
#[derive(Clone, Debug, Serialize)]
pub struct Repository {
    pub id: String,
    pub name: String,
    pub state: String,
    pub barrier: Option<String>,
    pub default_branch: String,
    pub object_format: String,
    pub quota_bytes: u64,
    pub measured_bytes: u64,
    pub version: i64,
    pub purged_at: Option<i64>,
}
pub fn repository(db: &Connection, id: &str) -> Result<Option<Repository>> {
    Ok(db.query_row("SELECT id,name,state,barrier,default_branch,object_format,quota_bytes,measured_bytes,version,purged_at FROM repositories WHERE id=?",[id],|r|Ok(Repository{id:r.get(0)?,name:r.get(1)?,state:r.get(2)?,barrier:r.get(3)?,default_branch:r.get(4)?,object_format:r.get(5)?,quota_bytes:r.get::<_,i64>(6)? as u64,measured_bytes:r.get::<_,i64>(7)? as u64,version:r.get(8)?,purged_at:r.get(9)?})).optional()?)
}
#[derive(Clone, Debug)]
pub struct Caller {
    pub token_id: String,
    pub user_id: String,
    pub admin: bool,
    pub scopes: Vec<String>,
    pub repositories: Vec<String>,
}
pub fn authenticate(db: &Connection, token: &str) -> Result<Option<Caller>> {
    use subtle::ConstantTimeEq;
    if token.len() != 64 {
        return Ok(None);
    }
    let hash = digest(token.as_bytes());
    let row=db.query_row("SELECT t.id,t.digest,t.user_id,u.service_admin,t.scopes,t.repositories FROM api_tokens t JOIN users u ON u.id=t.user_id WHERE t.digest=? AND t.revoked_at IS NULL AND (t.expires_at IS NULL OR t.expires_at>?) AND u.enabled=1",params![hash,now()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,bool>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?))).optional()?;
    if let Some((token_id, stored, user_id, admin, scopes, repositories)) = row {
        if !bool::from(hash.as_bytes().ct_eq(stored.as_bytes())) {
            return Ok(None);
        }
        let scopes: Vec<String> = serde_json::from_str(&scopes)?;
        Ok(Some(Caller {
            token_id,
            user_id,
            admin: admin && scopes.iter().any(|s| s == "admin"),
            scopes,
            repositories: serde_json::from_str(&repositories)?,
        }))
    } else {
        Ok(None)
    }
}
pub fn denied(db: &Connection, kind: &str, target: &str) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM emergency_denies WHERE target_type=? AND target_id=? AND cleared_at IS NULL)",params![kind,target],|r|r.get(0))?)
}
pub fn role(db: &Connection, user: &str, repo: &str) -> Result<Option<String>> {
    Ok(db.query_row("SELECT m.role FROM memberships m JOIN users u ON u.id=m.user_id WHERE m.repository_id=? AND m.user_id=? AND u.enabled=1",params![repo,user],|r|r.get(0)).optional()?)
}
