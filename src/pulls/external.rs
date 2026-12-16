//! Observe confirmed target pushes without granting the SSH client any PR
//! additional authority. The same pass handles a restart after post-receive.
use super::*;
use tokio::sync::{Notify, watch};

pub(crate) static PUSH: Notify = Notify::const_new();

type Cursor = (String, String, String);

pub(crate) async fn run(shared: Shared, mut stop: watch::Receiver<bool>) {
    let mut cursor = Cursor::default();
    loop {
        let state = shared.clone();
        let result = tokio::task::spawn_blocking(move || {
            let result = check_next(&state, &mut cursor);
            (cursor, result)
        })
        .await;
        let Ok((next, result)) = result else {
            eprintln!("gitsvc: external pull request worker stopped unexpectedly");
            return;
        };
        cursor = next;
        if result.is_err() {
            eprintln!("gitsvc: external pull request reconciliation deferred");
        }
        // Pace the indexed walk. Coalesce pushes during a pass, and retry
        // contention or failed observations even without a subsequent push.
        if cursor == Cursor::default() {
            tokio::select! {
                _ = stop.changed() => return,
                _ = PUSH.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(60)) => {},
            }
        } else {
            tokio::select! {
                _ = stop.changed() => return,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {},
            }
        }
    }
}

fn available(c: &Core, repo: &str) -> Result<bool> {
    Ok(!c.shutting_down
        && !pending(&c.db, repo)?
        && !store::denied(&c.db, "repository", repo)?
        && !store::purge_fence(&c.db, repo)?)
}

// Use audit order rather than second-resolution timestamps. A source-only
// rewind cannot qualify. For a multi-ref push, match the target in the same
// confirmed receive, regardless of the order its refs were recorded in.
fn target_push(
    history: &Connection,
    pair: &Cursor,
    n: i64,
) -> Result<Option<(String, String, String)>> {
    let (repo, source, target) = pair;
    Ok(history
        .query_row(
            "WITH latest AS (
           SELECT action,actor,correlation_id FROM audit_events WHERE target=?1 AND (
             (action='git.ref_update' AND result='confirmed'
              AND json_extract(details,'$.ref') IN (?2,?3))
             OR (action IN ('pull.create','pull.reopen') AND json_extract(details,'$.number')=?4
                 AND json_extract(details,'$.existing')=0))
           ORDER BY id DESC LIMIT 1)
         SELECT actor,correlation_id,new_oid FROM latest JOIN receive_intents ON session_id=correlation_id
         WHERE action='git.ref_update' AND ref=?3 AND confirmed=1",
            params![
                repo,
                format!("refs/heads/{source}"),
                format!("refs/heads/{target}"),
                n
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

fn check_next(shared: &Shared, cursor: &mut Cursor) -> Result<()> {
    let c = shared.lock().unwrap();
    let pr =
        c.db.query_row(
            "SELECT repository_id,number,source,target,version FROM pull_requests
         WHERE state='open' AND (repository_id,source,target) > (?,?,?)
         ORDER BY repository_id,source,target LIMIT 1",
            params![cursor.0, cursor.1, cursor.2],
            row,
        )
        .optional()?;
    let Some(pr) = pr else {
        *cursor = Cursor::default();
        return Ok(());
    };
    let repo = field(&pr, "repository_id")?;
    let source = field(&pr, "source")?;
    let target = field(&pr, "target")?;
    let n = number(&pr)?;
    *cursor = (repo.into(), source.into(), target.into());
    let record = store::repository(&c.db, repo)?.context("missing repository")?;
    if record.state != "active" || record.barrier.is_some() || !available(&c, repo)? {
        return Ok(());
    }
    let mut cfg = c.cfg.clone();
    drop(c);
    cfg.verify_volume()?;
    // No policy mutex or write transaction during history lookup or Git.
    let history = Connection::open_with_flags(
        cfg.data_root.join("control/service.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let Some(proof) = target_push(&history, cursor, n)? else {
        return Ok(());
    };
    // The shared repository lock keeps both tips stable until commit.
    let Ok(_slot) = SLOTS.acquire(&proof.0, repo) else {
        return Ok(());
    };
    let Ok(_lock) = git::lock(&cfg, repo, false) else {
        return Ok(());
    };
    let path = git::verify_identity(&cfg, &record)?;
    cfg.job_deadline = Some(Instant::now() + Duration::from_secs(5));
    let snapshot = Snapshot {
        cfg: &cfg,
        path: &path,
    };
    let cmp = snapshot.compare(source, target, false)?;
    if cmp["status"] != "integrated" {
        return Ok(());
    }
    let head = field(&cmp, "head")?;
    let tip = field(&cmp, "target_oid")?;
    // A push can finish between the initial filter and lock acquisition.
    if tip != proof.2 || target_push(&history, cursor, n)?.as_ref() != Some(&proof) {
        return Ok(());
    }
    drop(history);
    let (actor, session, _) = proof;
    let c = shared.lock().unwrap();
    let Some(current) = store::repository(&c.db, repo)? else {
        return Ok(());
    };
    if current.version != record.version
        || current.state != "active"
        || current.barrier.is_some()
        || !available(&c, repo)?
    {
        return Ok(());
    }
    c.cfg.verify_volume()?;
    git::capacity(&cfg, c.reserved(), 256 << 10)?;
    let tx = c.db.unchecked_transaction()?;
    crate::admission::metadata(&tx, "pull", &actor, Some(repo), 4096)?;
    let time = now();
    if tx.execute(
        "UPDATE pull_requests SET state='closed',version=version+1,updated_at=?,
        head=?,target_oid=?,base=?
        WHERE repository_id=? AND number=? AND state='open' AND version=?",
        params![time, head, tip, head, repo, n, pr["version"].as_i64()],
    )? == 0
    {
        return Ok(());
    }
    let body = "Automatically closed after a Git push integrated the source branch into the target outside Hub.";
    tx.execute(
        "INSERT INTO pull_events(repository_id,number,actor,action,body,head,target_oid,created_at)
         VALUES(?,?,?,'external_integration',?,?,?,?)",
        params![repo, n, actor, body, head, tip, time],
    )?;
    store::audit(
        &tx,
        "service",
        "pull.external_integration",
        repo,
        "completed",
        &session,
        json!({"number":n,"head":head,"target_oid":tip,"pushed_by":actor}),
    )?;
    tx.commit()?;
    Ok(())
}
