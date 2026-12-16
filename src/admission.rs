//! Small, fixed-size admission counters. Charge in the same transaction as the
//! durable intent. Completion and recovery must never need a second admission.
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use std::sync::Mutex;

pub(crate) fn charge(
    db: &Connection,
    class: &str,
    subject: &str,
    amount: i64,
    maximum: i64,
) -> Result<()> {
    ensure!(
        !db.is_autocommit() && amount > 0 && amount <= maximum,
        "rate_limited"
    );
    let changed = db.execute(
        "INSERT INTO admission_usage(class,subject,day,used) VALUES(?,?,?,?)
         ON CONFLICT(class,subject) DO UPDATE SET day=excluded.day,
           used=CASE WHEN excluded.day>day THEN excluded.used ELSE used+excluded.used END
         WHERE excluded.day>day OR (excluded.day=day AND used+excluded.used<=?)",
        params![class, subject, crate::now() / 86400, amount, maximum],
    )?;
    ensure!(changed == 1, "rate_limited");
    Ok(())
}

// Conservative units include room for row, index, receipt and audit overhead.
// Actor IDs survive key/token/session rotation. Repository IDs are immutable.
pub(crate) fn metadata(
    db: &Connection,
    class: &str,
    user: &str,
    repo: Option<&str>,
    bytes: usize,
) -> Result<()> {
    let cost = i64::try_from(bytes)?;
    charge(db, &format!("{class}:user"), user, cost, 32 << 20)?;
    if let Some(repo) = repo {
        charge(db, &format!("{class}:repo"), repo, cost, 128 << 20)?;
    }
    Ok(())
}

// The global cap remains in force, but no actor or repository can hold it
// alone. Hold the mutex only for accounting, never across work or a wait.
pub(crate) struct Slots {
    active: Mutex<Vec<(String, String)>>,
    waiting: Mutex<Vec<(String, String)>>,
    ready: std::sync::Condvar,
    limit: usize,
}
pub(crate) struct Permit<'a>(&'a Slots, String, String);
impl Slots {
    pub const fn new(limit: usize) -> Self {
        Self {
            waiting: Mutex::new(Vec::new()),
            ready: std::sync::Condvar::new(),
            active: Mutex::new(Vec::new()),
            limit,
        }
    }
    pub fn acquire(&self, actor: &str, repo: &str) -> Result<Permit<'_>> {
        self.reserve(actor, repo, false)
    }
    pub fn wait(&self, actor: &str, repo: &str) -> Result<Permit<'_>> {
        self.reserve(actor, repo, true)
    }
    fn reserve(&self, actor: &str, repo: &str, wait: bool) -> Result<Permit<'_>> {
        let full = |active: &[(String, String)]| {
            active.len() >= self.limit
                || active.iter().filter(|(a, _)| a == actor).count() >= self.limit / 2
                || active.iter().filter(|(_, r)| r == repo).count() >= self.limit / 2
        };
        let mut active = self.active.lock().unwrap();
        if full(&active) {
            ensure!(wait, "rate_limited");
            {
                let mut queue = self.waiting.lock().unwrap();
                ensure!(
                    queue.len() < self.limit && !queue.iter().any(|(a, r)| a == actor || r == repo),
                    "rate_limited"
                );
                queue.push((actor.into(), repo.into()));
            }
            (active, _) = self
                .ready
                .wait_timeout_while(active, std::time::Duration::from_secs(1), |a| full(a))
                .unwrap();
            self.waiting.lock().unwrap().retain(|(a, _)| a != actor);
            ensure!(!full(&active), "rate_limited");
        }
        active.push((actor.into(), repo.into()));
        Ok(Permit(self, actor.into(), repo.into()))
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().unwrap();
        let index = active
            .iter()
            .position(|(a, r)| a == &self.1 && r == &self.2)
            .unwrap();
        active.swap_remove(index);
        self.0.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slots_reserve_capacity_across_users_and_repositories() {
        let slots = Slots::new(2);
        let first = slots.acquire("one", "a").unwrap();
        assert!(slots.acquire("one", "b").is_err());
        assert!(slots.acquire("two", "a").is_err());
        let _other = slots.acquire("two", "b").unwrap();
        assert!(slots.acquire("three", "c").is_err());
        drop(first);
        assert!(slots.acquire("three", "c").is_ok());
    }
}
