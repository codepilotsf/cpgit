use crate::{
    config::Config,
    git, id, now,
    store::{self, Caller, Repository},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::{Arc, Mutex},
    time::Instant,
};

pub type Shared = Arc<Mutex<Core>>;
pub struct Session {
    pub id: String,
    pub key: String,
    pub user: String,
    pub repo: String,
    pub write: bool,
    pub started: Instant,
    pub heartbeat: Instant,
    pub validating: bool,
    contended: bool,
    pub reserved: u64,
    pub owner: OwnedFd,
}
pub struct Core {
    pub cfg: Config,
    pub db: Connection,
    pub boot: String,
    pub sessions: HashMap<String, Session>,
    pub shutting_down: bool,
    pub job_reservation: u64,
    yield_slot: [Option<(String, Instant)>; 2],
    pub last_job_repo: Option<String>,
    pub import_credentials: HashMap<String, crate::url_import::Credentials>,
}
impl Core {
    pub fn new(cfg: Config) -> Result<Self> {
        Ok(Self {
            db: store::open(&cfg)?,
            cfg,
            boot: id(),
            sessions: HashMap::new(),
            shutting_down: false,
            job_reservation: 0,
            yield_slot: [None, None],
            last_job_repo: None,
            import_credentials: HashMap::new(),
        })
    }
    pub fn reserved(&self) -> u64 {
        self.sessions
            .values()
            .map(|s| s.reserved)
            .sum::<u64>()
            .saturating_add(self.job_reservation)
            .saturating_add(self.db.query_row("SELECT COALESCE(sum(expected_bytes-received_bytes),0) FROM web_uploads WHERE finished=0 AND last_activity>?",[now()-300],|r|r.get::<_,i64>(0)).ok().and_then(|v|u64::try_from(v).ok()).unwrap_or(u64::MAX))
    }
    pub fn access(&self, key: &str, repo_id: &str, write: bool) -> Result<(String, Repository)> {
        self.cfg.verify_volume()?;
        ensure!(!self.shutting_down, "service draining");
        let user:Option<(String,bool)>=self.db.query_row("SELECT u.id,u.service_admin FROM ssh_keys k JOIN users u ON u.id=k.user_id WHERE k.id=? AND k.revoked_at IS NULL AND u.enabled=1",[key],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let (user, admin) = user.context("access denied")?;
        let repo = store::repository(&self.db, repo_id)?.context("access denied")?;
        ensure!(
            !store::denied(&self.db, "user", &user)?
                && !store::denied(&self.db, "key", key)?
                && !store::denied(&self.db, "repository", repo_id)?,
            "access denied"
        );
        let role = store::role(&self.db, &user, repo_id)?;
        ensure!(
            admin
                || role
                    .as_ref()
                    .is_some_and(|r| !write || r == "writer" || r == "admin"),
            "access denied"
        );
        ensure!(
            matches!(repo.state.as_str(), "active" | "archived")
                && (!write || repo.state == "active"),
            "repository unavailable"
        );
        ensure!(
            repo.barrier.as_deref() != Some("all") && (!write || repo.barrier.is_none()),
            "repository transition in progress"
        );
        if write {
            ensure!(
                !crate::pulls::pending(&self.db, repo_id)?,
                "repository writer busy"
            );
            ensure!(
                repo.measured_bytes <= repo.quota_bytes,
                "repository quota exceeded"
            );
        }
        Ok((user, repo))
    }
    pub fn caller_access(&self, caller: &Caller, repo: &str, manage: bool) -> Result<Repository> {
        let found = store::repository(&self.db, repo)?.context("not found")?;
        ensure!(caller.admin || found.state != "purged", "not found");
        ensure!(
            caller.admin
                || ((caller.repositories.is_empty()
                    || caller.repositories.iter().any(|r| r == repo))
                    && caller
                        .scopes
                        .iter()
                        .any(|s| s == if manage { "manage" } else { "read" } || s == "manage")
                    && store::role(&self.db, &caller.user_id, repo)?
                        .is_some_and(|r| !manage || r == "admin")),
            "not found"
        );
        ensure!(
            !store::denied(&self.db, "user", &caller.user_id)?
                && !store::denied(&self.db, "repository", repo)?,
            "not found"
        );
        Ok(found)
    }
    pub fn lookup(&self, key: &str) -> Result<Value> {
        let (_, fingerprint) = parse_key(key)?;
        let row=self.db.query_row("SELECT k.id,k.public_key,u.id FROM ssh_keys k JOIN users u ON u.id=k.user_id WHERE k.fingerprint=? AND k.revoked_at IS NULL AND u.enabled=1",[fingerprint],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
        if let Some((key, public, user)) = row
            && !store::denied(&self.db, "key", &key)?
            && !store::denied(&self.db, "user", &user)?
        {
            return Ok(
                json!({"line":format!("restrict,command=\"gitsvc-session {key}\" {public}")}),
            );
        }
        Ok(json!({"line":""}))
    }
    pub(crate) fn audit_denial(
        &self,
        actor: &str,
        action: &str,
        target: &str,
        correlation: &str,
        details: Value,
    ) -> Result<()> {
        // Never charge an arbitrary requested target. Aggregate rejected Git
        // traffic by the owner of the forced key, even across key rotation.
        let user = if action == "git.admission" {
            self.db
                .query_row("SELECT user_id FROM ssh_keys WHERE id=?", [actor], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
                .unwrap_or_else(|| "unknown".into())
        } else {
            actor.into()
        };
        if git::capacity(&self.cfg, self.reserved(), 65536).is_err() {
            return Ok(());
        }
        let tx = self.db.unchecked_transaction()?;
        if let Err(error) = crate::admission::charge(&tx, action, &user, 1, 1024) {
            if error.to_string() == "rate_limited" {
                return Ok(());
            }
            return Err(error);
        }
        store::audit(&tx, actor, action, target, "denied", correlation, details)?;
        tx.commit()?;
        Ok(())
    }
    pub fn admit(
        &mut self,
        key: &str,
        repo_id: &str,
        write: bool,
        pid: i32,
        source: Option<&str>,
    ) -> Result<Value> {
        ensure!(
            crate::valid_id(key) && crate::valid_id(repo_id),
            "invalid_input"
        );
        let source = source
            .map(str::parse::<std::net::IpAddr>)
            .transpose()
            .context("invalid source address")?
            .map(|ip| ip.to_string());
        let result = self.admit_checked(key, repo_id, write, pid, source.as_deref());
        if result.is_err() {
            self.audit_denial(
                key,
                "git.admission",
                repo_id,
                &id(),
                json!({"operation":if write{"write"}else{"read"},"source_address":source,"code":"policy_or_safety"}),
            )?;
        }
        result
    }
    pub(crate) fn resolve_route(&self, route: &str) -> Result<Option<String>> {
        ensure!(crate::ssh::valid_route(route), "invalid_input");
        Ok(if let Some(id) = route.strip_prefix("repos/") {
            Some(id.to_owned())
        } else {
            self.db
                .query_row(
                    "SELECT repository_id FROM repository_routes WHERE name=? AND active=1",
                    [route],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
        })
    }
    pub fn admit_route(
        &mut self,
        key: &str,
        route: &str,
        write: bool,
        pid: i32,
        source: Option<&str>,
    ) -> Result<Value> {
        ensure!(
            crate::valid_id(key) && crate::ssh::valid_route(route),
            "invalid_input"
        );
        let repo = self.resolve_route(route)?;
        if let Some(repo) = repo {
            self.admit(key, &repo, write, pid, source)
        } else {
            self.audit_denial(
                key,
                "git.admission",
                route,
                &id(),
                json!({"operation":if write{"write"}else{"read"},"code":"policy_or_safety"}),
            )?;
            anyhow::bail!("access denied")
        }
    }
    fn admit_checked(
        &mut self,
        key: &str,
        repo_id: &str,
        write: bool,
        pid: i32,
        source: Option<&str>,
    ) -> Result<Value> {
        let (user, repo) = self.access(key, repo_id, write)?;
        let limit = if write {
            self.cfg.max_receives
        } else {
            self.cfg.max_uploads
        };
        // With only one configured slot, briefly prefer another user after
        // contention. Never increase the operator's global concurrency limit.
        if limit == 1 {
            if let Some(current) = self.sessions.values_mut().find(|s| s.write == write) {
                current.contended |= current.user != user;
                anyhow::bail!("session admission limit");
            }
            ensure!(
                !self.yield_slot[write as usize]
                    .as_ref()
                    .is_some_and(|(last, at)| last == &user && at.elapsed().as_secs() < 5),
                "session admission limit"
            );
        }
        let active = self.sessions.values().filter(|s| s.write == write);
        let share = limit.div_ceil(2);
        ensure!(
            active.clone().count() < limit
                && active.clone().filter(|s| s.user == user).count() < share
                && active.filter(|s| s.repo == repo_id).count() < share,
            "session admission limit"
        );
        if write {
            ensure!(
                !self.sessions.values().any(|s| s.repo == repo_id && s.write),
                "repository writer busy"
            );
        }
        let path = git::verify_identity(&self.cfg, &repo)?;
        let reserved = if write {
            self.cfg.max_receive_pack_bytes.saturating_mul(3)
        } else {
            0
        };
        if write {
            git::capacity(&self.cfg, self.reserved(), reserved)?;
        } else {
            ensure!(
                fs2::available_space(self.cfg.data_root.join("control"))? > 65536,
                "audit storage unavailable"
            );
        }
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
        ensure!(fd >= 0, "cannot track session owner");
        let owner = unsafe { OwnedFd::from_raw_fd(fd) };
        // Create the cross-process lock under daemon-owned parents before the worker uses it.
        let lock = crate::config::nofollow(
            &self
                .cfg
                .data_root
                .join("locks")
                .join(format!("{repo_id}.lock")),
            false,
        )?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            self.cfg
                .data_root
                .join("locks")
                .join(format!("{repo_id}.lock")),
            std::fs::Permissions::from_mode(0o660),
        )?;
        if let Some(gid) = self.cfg.git_gid {
            ensure!(
                unsafe { libc::fchown(lock.as_raw_fd(), u32::MAX, gid) } == 0,
                "lock group setup failed"
            );
        }
        let session = id();
        let cap = crate::secret()?;
        let tx = self.db.transaction()?;
        crate::admission::metadata(&tx, "git", &user, Some(repo_id), 2048)?;
        tx.execute("INSERT INTO sessions(id,boot,key_id,user_id,repository_id,operation,policy_revision,status,started_at) VALUES(?,?,?,?,?,?,(SELECT revision FROM policy), 'active',?)",params![session,self.boot,key,user,repo_id,if write{"write"}else{"read"},now()])?;
        store::audit(
            &tx,
            &user,
            "git.admission",
            repo_id,
            "allowed",
            &session,
            json!({"key_id":key,"operation":if write{"write"}else{"read"},"source_address":source}),
        )?;
        tx.commit()?;
        self.sessions.insert(
            crate::digest(cap.as_bytes()),
            Session {
                id: session.clone(),
                key: key.into(),
                user,
                repo: repo_id.into(),
                write,
                started: Instant::now(),
                heartbeat: Instant::now(),
                contended: false,
                validating: false,
                reserved,
                owner,
            },
        );
        Ok(
            json!({"session_id":session,"capability":cap,"boot":self.boot,"repository_id":repo_id,"path":path,"object_format":repo.object_format}),
        )
    }
    pub fn check(&mut self, cap: &str) -> Result<Value> {
        let hash = crate::digest(cap.as_bytes());
        let s = self.sessions.get(&hash).context("unknown session")?;
        let _ = self.access(&s.key, &s.repo, s.write)?;
        ensure!(
            s.started.elapsed().as_secs() < self.cfg.receive_timeout_seconds
                && s.heartbeat.elapsed().as_secs() < 15,
            "session deadline exceeded"
        );
        if s.write {
            git::capacity(&self.cfg, 0, 0)?;
        }
        let session = self.sessions.get_mut(&hash).unwrap();
        session.heartbeat = Instant::now();
        Ok(
            json!({"allowed":true,"validating":session.validating,"policy_revision":store::revision(&self.db)?}),
        )
    }
    pub fn finish(&mut self, cap: &str, status: &str) -> Result<Value> {
        let hash = crate::digest(cap.as_bytes());
        let Some(s) = self.sessions.get(&hash) else {
            return Ok(json!({"ended":true}));
        };
        ensure!(
            ["success", "failed", "terminated", "owner_died"].contains(&status),
            "invalid session outcome"
        );
        let sid = s.id.clone();
        let repo_id = s.repo.clone();
        let user = s.user.clone();
        let write = s.write;
        let contended = s.contended;
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE sessions SET status=? WHERE id=?",
            params![status, sid],
        )?;
        store::audit(
            &tx,
            &user,
            "git.completion",
            &repo_id,
            status,
            &sid,
            json!({"write":write}),
        )?;
        tx.commit()?;
        if write {
            self.reconcile_refs(&sid, &repo_id)?;
            crate::pulls::external::PUSH.notify_one();
            self.measure(&repo_id)?;
        }
        self.db.execute(
            "UPDATE sessions SET ended_at=? WHERE id=?",
            params![now(), sid],
        )?;
        self.sessions.remove(&hash);
        if contended {
            self.yield_slot[write as usize] = Some((user, Instant::now()));
        }
        Ok(json!({"ended":true}))
    }
    pub fn measure(&mut self, repo_id: &str) -> Result<()> {
        let repo = store::repository(&self.db, repo_id)?.context("repository missing")?;
        let size = git::allocated(&git::verify_identity(&self.cfg, &repo)?)?;
        self.db.execute(
            "UPDATE repositories SET measured_bytes=?,measured_at=? WHERE id=?",
            params![i64::try_from(size)?, now(), repo_id],
        )?;
        Ok(())
    }
    pub fn reconcile_refs(&mut self, sid: &str, repo_id: &str) -> Result<()> {
        let repo = store::repository(&self.db, repo_id)?.context("repository missing")?;
        let path = git::verify_identity(&self.cfg, &repo)?;
        let intents = {
            let mut stmt=self.db.prepare("SELECT ref,old_oid,new_oid FROM receive_intents WHERE session_id=? AND confirmed=0")?;
            stmt.query_map([sid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };
        if intents.is_empty() {
            return Ok(());
        }
        let current = git::refs(&self.cfg, &path)?;
        let tx = self.db.transaction()?;
        for (name, old, new) in intents {
            let zero = new.bytes().all(|b| b == b'0');
            let observed = current.get(&name);
            let result = if (zero && observed.is_none()) || observed == Some(&new) {
                "reconciled"
            } else if observed == Some(&old)
                || (old.bytes().all(|b| b == b'0') && observed.is_none())
            {
                "not_observed"
            } else {
                "unknown"
            };
            store::audit(
                &tx,
                "service",
                "git.ref_reconciliation",
                repo_id,
                result,
                sid,
                json!({"ref":name,"old":old,"new":new}),
            )?;
            // 2 records that reconciliation ran; it does not claim a post-receive confirmation.
            tx.execute(
                "UPDATE receive_intents SET confirmed=2 WHERE session_id=? AND ref=?",
                params![sid, name],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn reap(&mut self) -> Result<()> {
        let dead = self
            .sessions
            .iter()
            .filter_map(|(hash, s)| {
                let mut p = libc::pollfd {
                    fd: s.owner.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                (unsafe { libc::poll(&mut p, 1, 0) } > 0).then(|| hash.clone())
            })
            .collect::<Vec<_>>();
        // An owner can exit with a child still running. Its session remains an admission
        // barrier until startup reconciliation; never claim that those workers drained.
        for hash in dead {
            if let Some(s) = self.sessions.get(&hash) {
                let current: String =
                    self.db
                        .query_row("SELECT status FROM sessions WHERE id=?", [&s.id], |r| {
                            r.get(0)
                        })?;
                if current != "owner_lost" {
                    let tx = self.db.transaction()?;
                    tx.execute(
                        "UPDATE sessions SET status='owner_lost',ended_at=NULL WHERE id=?",
                        [&s.id],
                    )?;
                    tx.execute(
                        "UPDATE repositories SET barrier='all' WHERE id=?",
                        [&s.repo],
                    )?;
                    store::bump(&tx)?;
                    store::audit(
                        &tx,
                        "service",
                        "git.owner_lost",
                        &s.repo,
                        "unknown",
                        &s.id,
                        json!({}),
                    )?;
                    tx.commit()?;
                }
            }
        }
        Ok(())
    }
}
pub fn parse_key(input: &str) -> Result<(String, String)> {
    ensure!(
        input.len() <= 16384 && !input.contains(['\n', '\r', '\0']),
        "provide exactly one public key"
    );
    let fields: Vec<_> = input.split_whitespace().collect();
    ensure!(
        fields.len() >= 2 && matches!(fields[0], "ssh-ed25519" | "ssh-rsa"),
        "only plain Ed25519 or RSA keys supported"
    );
    let key = ssh_key::PublicKey::from_openssh(input)
        .map_err(|_| anyhow::anyhow!("invalid SSH public key"))?;
    if let ssh_key::public::KeyData::Rsa(rsa) = key.key_data() {
        let modulus = rsa.n.as_positive_bytes().context("invalid RSA modulus")?;
        let bits = modulus
            .len()
            .saturating_mul(8)
            .saturating_sub(modulus.first().map_or(8, |b| b.leading_zeros() as usize));
        ensure!(bits >= 3072, "RSA keys must be at least 3072 bits");
    }
    let canonical = format!("{} {}", fields[0], fields[1]);
    Ok((
        canonical,
        key.fingerprint(ssh_key::HashAlg::Sha256).to_string(),
    ))
}
