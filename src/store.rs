use crate::{config::Config, digest, id, now};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
};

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
    let db = Connection::open(&path)?;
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
    ensure!(version == 1, "unsupported schema version");
    Ok(db)
}
pub fn bootstrap(cfg: &Config) -> Result<Value> {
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
}
pub fn repository(db: &Connection, id: &str) -> Result<Option<Repository>> {
    Ok(db.query_row("SELECT id,name,state,barrier,default_branch,object_format,quota_bytes,measured_bytes,version FROM repositories WHERE id=?",[id],|r|Ok(Repository{id:r.get(0)?,name:r.get(1)?,state:r.get(2)?,barrier:r.get(3)?,default_branch:r.get(4)?,object_format:r.get(5)?,quota_bytes:r.get::<_,i64>(6)? as u64,measured_bytes:r.get::<_,i64>(7)? as u64,version:r.get(8)?})).optional()?)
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
