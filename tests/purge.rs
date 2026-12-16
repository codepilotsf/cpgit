use gitsvc::{config::Config, git, policy::Core, store};
use rusqlite::params;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

fn fixture(root: &Path) -> Config {
    fixture_with(root, |_| {})
}

fn fixture_with(root: &Path, configure: impl FnOnce(&mut Config)) -> Config {
    let mut cfg = Config {
        data_root: root.join("data"),
        runtime_root: root.join("run"),
        executable: env!("CARGO_BIN_EXE_gitsvc").into(),
        hooks: root.join("hooks"),
        development: true,
        minimum_free_bytes: 0,
        minimum_free_percent: 0,
        minimum_free_inodes: 0,
        git_uid: unsafe { libc::geteuid() },
        lookup_uid: unsafe { libc::geteuid() },
        ..Config::default()
    };
    configure(&mut cfg);
    cfg.validate().unwrap();
    store::bootstrap(&cfg).unwrap();
    gitsvc::ssh::install_hooks(&cfg).unwrap();
    cfg
}

fn active_repository(core: &mut Core, cfg: &Config) -> (String, String, String) {
    let repo = gitsvc::id();
    let op = gitsvc::id();
    core.db
        .execute("INSERT INTO repositories(id,name,state,default_branch,object_format,quota_bytes,created_at) VALUES(?,'Purge fixture','provisioning','main','sha1',10485760,?)",params![repo,gitsvc::now()])
        .unwrap();
    let clone = store::reserve_clone_name(&core.db, &repo, "Purge fixture", None).unwrap();
    gitsvc::api::operation_insert(core, &op, "provision", &repo, "pending").unwrap();
    let record = store::repository(&core.db, &repo).unwrap().unwrap();
    let stage = git::initialize(cfg, &record, &op).unwrap();
    git::publish(cfg, &record, &stage).unwrap();
    core.db
        .execute("UPDATE repositories SET state='active' WHERE id=?", [&repo])
        .unwrap();
    core.db
        .execute("UPDATE operations SET status='completed' WHERE id=?", [&op])
        .unwrap();
    let mut cmd = git::command(cfg);
    cmd.arg("--git-dir")
        .arg(cfg.repo(&repo).unwrap())
        .args(["hash-object", "-w", "--stdin"]);
    let oid = String::from_utf8(git::capture(cmd, Some(b"customer code"), 5, 1024).unwrap())
        .unwrap()
        .trim()
        .to_owned();
    git::run(
        cfg,
        &cfg.repo(&repo).unwrap(),
        &["update-ref", "refs/tags/purge-fixture", &oid],
    )
    .unwrap();
    (repo, op, clone)
}

fn purge_intent(core: &Core, repo: &str) -> String {
    let op = gitsvc::id();
    core.db
        .execute(
            "UPDATE repositories SET barrier='all',version=version+1 WHERE id=?",
            [repo],
        )
        .unwrap();
    gitsvc::api::operation_insert(core, &op, "purge", repo, "waiting_for_sessions").unwrap();
    op
}

fn artifact(root: &Path, kind: &str, id: &str) -> PathBuf {
    let path = root.join("data").join(kind).join(id);
    fs::create_dir(&path).unwrap();
    fs::write(path.join("payload"), b"fixture bytes").unwrap();
    path
}

fn op_status(core: &Core, op: &str) -> String {
    core.db
        .query_row("SELECT status FROM operations WHERE id=?", [op], |r| {
            r.get(0)
        })
        .unwrap()
}

fn operator(core: &Core) -> store::Caller {
    let user: String = core
        .db
        .query_row("SELECT id FROM users", [], |r| r.get(0))
        .unwrap();
    store::Caller {
        token_id: gitsvc::id(),
        user_id: user,
        admin: true,
        scopes: vec!["admin".into()],
        repositories: Vec::new(),
    }
}

fn completed_export(core: &Core, repo: &str, op: &str) {
    core.db
        .execute("INSERT INTO operations(id,kind,repository_id,phase,status,artifact,created_at,updated_at) VALUES(?,'export',?,'completed','completed',?,?,?)",params![op,repo,op,gitsvc::now(),gitsvc::now()])
        .unwrap();
}

fn export_artifact(root: &Path, repo: &str) -> (String, PathBuf) {
    let op = gitsvc::id();
    let dir = root.join("data/exports").join(&op);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("gitsvc-operation"), &op).unwrap();
    let bytes = b"exported repository bytes";
    fs::write(dir.join("bundle"), bytes).unwrap();
    let manifest = gitsvc::jobs::Manifest {
        version: 1,
        repository_id: repo.into(),
        name: "Purge fixture".into(),
        object_format: "sha1".into(),
        default_branch: "main".into(),
        refs: std::collections::BTreeMap::new(),
        state: "active".into(),
        created_at: gitsvc::now(),
        bundle_sha256: "0".repeat(64),
        bundle_bytes: bytes.len() as u64,
    };
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    (op, dir)
}

fn held_write_session(core: &Core, repo: &str) -> (String, String) {
    let caller = operator(core);
    let key = gitsvc::id();
    core.db
        .execute("INSERT INTO ssh_keys(id,user_id,public_key,fingerprint,label,created_at) VALUES(?,?,'fixture','SHA256:purge-session','fixture',?)",params![key,caller.user_id,gitsvc::now()])
        .unwrap();
    let session = gitsvc::id();
    core.db
        .execute("INSERT INTO sessions(id,boot,key_id,user_id,repository_id,operation,policy_revision,status,started_at) VALUES(?,'boot',?,?,?,'write',1,'active',?)",params![session,key,caller.user_id,repo,gitsvc::now()])
        .unwrap();
    (key, session)
}

fn retry(core: &Core, op: &str) {
    core.db
        .execute(
            "UPDATE operations SET status='pending',phase='retry_requested',error=NULL WHERE id=?",
            [op],
        )
        .unwrap();
}

#[test]
fn purge_waits_for_sessions_and_jobs_then_removes_repo_only_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, provision, clone) = active_repository(&mut core, &cfg);
    let user: String = core
        .db
        .query_row("SELECT id FROM users", [], |r| r.get(0))
        .unwrap();
    let key = gitsvc::id();
    core.db
        .execute("INSERT INTO ssh_keys(id,user_id,public_key,fingerprint,label,created_at) VALUES(?,?,'fixture','SHA256:purge-fixture','fixture',?)",params![key,user,gitsvc::now()])
        .unwrap();
    let session = gitsvc::id();
    core.db
        .execute("INSERT INTO sessions(id,boot,key_id,user_id,repository_id,operation,policy_revision,status,started_at) VALUES(?,'boot',?,?,?,'read',1,'active',?)",params![session,key,user,repo,gitsvc::now()])
        .unwrap();
    let export = gitsvc::id();
    core.db
        .execute("INSERT INTO operations(id,kind,repository_id,phase,status,created_at,updated_at) VALUES(?,'export',?,'pending','pending',?,?)",params![export,repo,gitsvc::now(),gitsvc::now()])
        .unwrap();
    let upload = gitsvc::id();
    core.db
        .execute(
            "INSERT INTO uploads(id,manifest,bytes,created_at,consumed_by) VALUES(?,'{}',1,?,?)",
            params![upload, gitsvc::now(), provision],
        )
        .unwrap();
    let failed_import = gitsvc::id();
    core.db
        .execute("INSERT INTO operations(id,kind,repository_id,phase,status,created_at,updated_at) VALUES(?,'import',?,'validation_failed','failed',?,?)",params![failed_import,repo,gitsvc::now(),gitsvc::now()])
        .unwrap();
    let export_dir = artifact(temp.path(), "exports", &export);
    fs::write(export_dir.join("gitsvc-operation"), &export).unwrap();
    let upload_dir = artifact(temp.path(), "uploads", &upload);
    let staging = artifact(temp.path(), "staging", &failed_import);
    let op = purge_intent(&core, &repo);
    let shared = Arc::new(Mutex::new(core));

    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        let status: String = core
            .db
            .query_row("SELECT status FROM operations WHERE id=?", [&op], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(status, "pending");
        assert!(cfg.repo(&repo).unwrap().exists());
        assert!(export_dir.exists() && upload_dir.exists() && staging.exists());
    }

    // End the recorded session but leave the sibling job queued. The purge must
    // still wait, then run only after that job has a terminal state.
    {
        let core = shared.lock().unwrap();
        core.db
            .execute(
                "UPDATE sessions SET ended_at=? WHERE id=?",
                params![gitsvc::now(), session],
            )
            .unwrap();
    }
    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        let status: String = core
            .db
            .query_row("SELECT status FROM operations WHERE id=?", [&op], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(status, "pending");
        assert!(cfg.repo(&repo).unwrap().exists());
    }
    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "purged");
        assert_eq!(record.measured_bytes, 0);
        assert!(record.purged_at.is_some());
        assert!(record.barrier.is_none());
        assert_eq!(
            core.db
                .query_row("SELECT status FROM operations WHERE id=?", [&op], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            "completed"
        );
        assert!(!cfg.repo(&repo).unwrap().exists());
        assert!(!export_dir.exists() && !upload_dir.exists() && !staging.exists());
        assert!(core.access(&key, &repo, false).is_err());
        assert!(store::reserve_clone_name(&core.db, &gitsvc::id(), "Reuse", Some(&clone)).is_err());
        let confirmed: i64 = core
            .db
            .query_row(
                "SELECT count(*) FROM audit_events WHERE action='operation.purge' AND result='completed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(confirmed, 1);
    }
}

#[test]
fn purge_restart_recovers_partial_removal_without_recreating_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    // Hub's cascade normally soft-deletes first; purge must handle that state too.
    core.db
        .execute(
            "UPDATE repositories SET state='deleted' WHERE id=?",
            [&repo],
        )
        .unwrap();
    let export = gitsvc::id();
    core.db
        .execute("INSERT INTO operations(id,kind,repository_id,phase,status,created_at,updated_at) VALUES(?,'export',?,'completed','completed',?,?)",params![export,repo,gitsvc::now(),gitsvc::now()])
        .unwrap();
    let export_dir = artifact(temp.path(), "exports", &export);
    let op = purge_intent(&core, &repo);
    core.db
        .execute("UPDATE operations SET status='running' WHERE id=?", [&op])
        .unwrap();
    // Simulate a crash after the repository tree was removed but before the
    // terminal operation/repository update committed.
    git::purge_repository_storage(&cfg, &repo).unwrap();
    drop(core);

    let shared = Arc::new(Mutex::new(Core::new(cfg.clone()).unwrap()));
    gitsvc::jobs::recover(&shared).unwrap();
    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    let record = store::repository(&core.db, &repo).unwrap().unwrap();
    assert_eq!(record.state, "purged");
    assert!(record.purged_at.is_some());
    assert_eq!(
        core.db
            .query_row("SELECT status FROM operations WHERE id=?", [&op], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
        "completed"
    );
    assert!(!cfg.repo(&repo).unwrap().exists());
    assert!(!export_dir.exists());
}

#[test]
fn purge_symlink_fails_closed_and_can_be_retried() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"not repository bytes").unwrap();
    let link = cfg.repo(&repo).unwrap().join("objects/outside-link");
    symlink(&outside, &link).unwrap();
    let op = purge_intent(&core, &repo);
    let shared = Arc::new(Mutex::new(core));
    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "active");
        assert_eq!(record.barrier.as_deref(), Some("all"));
        assert_eq!(
            core.db
                .query_row("SELECT status FROM operations WHERE id=?", [&op], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            "failed"
        );
        assert!(cfg.repo(&repo).unwrap().exists());
        assert!(outside.join("keep").exists());
    }
    fs::remove_file(link).unwrap();
    {
        let core = shared.lock().unwrap();
        core.db
            .execute(
                "UPDATE operations SET status='pending',phase='retry_requested',error=NULL WHERE id=?",
                [&op],
            )
            .unwrap();
    }
    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    assert_eq!(
        store::repository(&core.db, &repo).unwrap().unwrap().state,
        "purged"
    );
    assert!(!cfg.repo(&repo).unwrap().exists());
    assert!(outside.join("keep").exists());
}

#[test]
fn sibling_lifecycle_completion_keeps_the_purge_fence() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    let (key, session) = held_write_session(&core, &repo);
    // Archive intent with a held writer, then a purge intent while archive is
    // still pending. Ordering is explicit so the purge cannot be selected first.
    core.db
        .execute(
            "UPDATE repositories SET barrier='writes',version=version+1 WHERE id=?",
            [&repo],
        )
        .unwrap();
    let archive = gitsvc::id();
    gitsvc::api::operation_insert(&core, &archive, "archive", &repo, "waiting_for_sessions")
        .unwrap();
    core.db
        .execute("UPDATE operations SET created_at=1 WHERE id=?", [&archive])
        .unwrap();
    let purge = purge_intent(&core, &repo);
    core.db
        .execute("UPDATE operations SET created_at=2 WHERE id=?", [&purge])
        .unwrap();
    // The writer exits. The archive job completes while the purge is still pending.
    core.db
        .execute(
            "UPDATE sessions SET ended_at=? WHERE id=?",
            params![gitsvc::now(), session],
        )
        .unwrap();
    let shared = Arc::new(Mutex::new(core));

    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        assert_eq!(op_status(&core, &archive), "completed");
        assert_eq!(op_status(&core, &purge), "pending");
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "archived");
        assert_eq!(record.barrier.as_deref(), Some("all"));
        // Reads and writes stay denied; unarchive also requires a clear barrier,
        // so the sibling completion cannot re-open the repository.
        let error = core.access(&key, &repo, false).unwrap_err().to_string();
        assert!(error.contains("transition"), "{error}");
        assert!(core.access(&key, &repo, true).is_err());
    }

    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    assert_eq!(
        store::repository(&core.db, &repo).unwrap().unwrap().state,
        "purged"
    );
    assert_eq!(op_status(&core, &purge), "completed");
    assert!(!cfg.repo(&repo).unwrap().exists());
}

#[test]
fn sibling_failure_keeps_the_purge_fence() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    let purge = purge_intent(&core, &repo);
    core.db
        .execute("UPDATE operations SET created_at=2 WHERE id=?", [&purge])
        .unwrap();
    // A queued set-head job whose branch does not exist fails with
    // default_branch_missing, the one sibling failure that used to clear the
    // barrier unconditionally.
    let head = gitsvc::id();
    gitsvc::api::operation_insert(&core, &head, "set-head", &repo, "waiting_for_sessions").unwrap();
    core.db
        .execute(
            "UPDATE operations SET artifact='missing-branch',created_at=1 WHERE id=?",
            [&head],
        )
        .unwrap();
    let shared = Arc::new(Mutex::new(core));

    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        assert_eq!(op_status(&core, &head), "failed");
        assert_eq!(op_status(&core, &purge), "pending");
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "active");
        assert_eq!(record.barrier.as_deref(), Some("all"));
    }

    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    assert_eq!(
        store::repository(&core.db, &repo).unwrap().unwrap().state,
        "purged"
    );
    assert_eq!(op_status(&core, &purge), "completed");
    assert!(!cfg.repo(&repo).unwrap().exists());
}

#[test]
fn failed_purge_denies_residual_export_downloads_across_restart() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, provision, _) = active_repository(&mut core, &cfg);
    let caller = operator(&core);
    let (export, export_dir) = export_artifact(temp.path(), &repo);
    completed_export(&core, &repo, &export);
    // The export is downloadable before the irreversible intent commits.
    assert!(gitsvc::jobs::download(&core, &caller, &export, 0).is_ok());
    // Fail the purge before export removal: an unsafe symlink in a sibling
    // staging directory is processed first (operation rowid order).
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"outside bytes").unwrap();
    let staging = cfg.data_root.join("staging").join(&provision);
    fs::create_dir(&staging).unwrap();
    symlink(&outside, staging.join("unsafe-link")).unwrap();
    let op = purge_intent(&core, &repo);
    let shared = Arc::new(Mutex::new(core));

    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        assert_eq!(op_status(&core, &op), "failed");
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "active");
        assert_eq!(record.barrier.as_deref(), Some("all"));
        // Residual export bytes really are still on disk, but the durable intent
        // must deny future chunks even though the purge failed.
        assert!(export_dir.join("bundle").exists());
        assert_eq!(
            gitsvc::jobs::download(&core, &caller, &export, 0)
                .unwrap_err()
                .to_string(),
            "not_found"
        );
    }
    drop(shared);

    // A restart must not clear the fence or relabel the repository as `error`.
    let shared = Arc::new(Mutex::new(Core::new(cfg.clone()).unwrap()));
    gitsvc::jobs::recover(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "active");
        assert_eq!(record.barrier.as_deref(), Some("all"));
        assert_eq!(
            gitsvc::jobs::download(&core, &caller, &export, 0)
                .unwrap_err()
                .to_string(),
            "not_found"
        );
    }

    fs::remove_file(staging.join("unsafe-link")).unwrap();
    {
        let core = shared.lock().unwrap();
        retry(&core, &op);
    }
    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    assert_eq!(
        store::repository(&core.db, &repo).unwrap().unwrap().state,
        "purged"
    );
    assert!(!export_dir.exists());
    assert_eq!(
        gitsvc::jobs::download(&core, &caller, &export, 0)
            .unwrap_err()
            .to_string(),
        "not_found"
    );
}

#[test]
fn purge_is_not_deferred_by_the_non_destructive_storage_floor() {
    let temp = tempfile::tempdir().unwrap();
    // A floor far above the volume's capacity: only deletion can restore space,
    // so a purge must not be parked behind the admission check.
    let cfg = fixture_with(temp.path(), |cfg| cfg.minimum_free_bytes = u64::MAX / 2);
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    assert!(git::capacity(&cfg, 0, 0).is_err());
    let op = purge_intent(&core, &repo);
    let shared = Arc::new(Mutex::new(core));

    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    assert_eq!(op_status(&core, &op), "completed");
    let record = store::repository(&core.db, &repo).unwrap().unwrap();
    assert_eq!(record.state, "purged");
    assert!(record.barrier.is_none());
    assert!(!cfg.repo(&repo).unwrap().exists());
    let exempted: i64 = core
        .db
        .query_row(
            "SELECT count(*) FROM audit_events WHERE action='storage.floor_exempt' AND correlation_id=?",
            [&op],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(exempted, 1);
}

#[test]
fn purge_hardlink_fails_closed_without_touching_outside_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"not repository bytes").unwrap();
    let link = cfg.repo(&repo).unwrap().join("objects/purge-hardlink");
    fs::hard_link(outside.join("keep"), &link).unwrap();
    let op = purge_intent(&core, &repo);
    let shared = Arc::new(Mutex::new(core));

    gitsvc::jobs::tick(&shared).unwrap();
    {
        let core = shared.lock().unwrap();
        assert_eq!(op_status(&core, &op), "failed");
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "active");
        assert_eq!(record.barrier.as_deref(), Some("all"));
        assert!(cfg.repo(&repo).unwrap().exists());
        assert_eq!(
            fs::read(outside.join("keep")).unwrap(),
            b"not repository bytes"
        );
    }

    fs::remove_file(&link).unwrap();
    {
        let core = shared.lock().unwrap();
        retry(&core, &op);
    }
    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    assert_eq!(
        store::repository(&core.db, &repo).unwrap().unwrap().state,
        "purged"
    );
    assert!(!cfg.repo(&repo).unwrap().exists());
    assert_eq!(
        fs::read(outside.join("keep")).unwrap(),
        b"not repository bytes"
    );
}

#[test]
fn download_checks_all_barrier_even_without_a_purge_intent() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    let (op, _) = export_artifact(temp.path(), &repo);
    completed_export(&core, &repo, &op);
    let caller = operator(&core);
    gitsvc::jobs::download(&core, &caller, &op, 0).unwrap();
    core.db
        .execute("UPDATE repositories SET barrier='all' WHERE id=?", [repo])
        .unwrap();
    assert!(gitsvc::jobs::download(&core, &caller, &op, 1).is_err());
}

#[test]
fn archive_completion_keeps_owner_lost_read_fence() {
    check_archive_fence(false);
}

#[test]
fn archive_after_restart_keeps_unreconciled_read_fence() {
    check_archive_fence(true);
}

fn check_archive_fence(restart: bool) {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, _, _) = active_repository(&mut core, &cfg);
    let (_, session) = held_write_session(&core, &repo);
    core.db
        .execute(
            "UPDATE sessions SET status=?,operation='read' WHERE id=?",
            params![if restart { "active" } else { "owner_lost" }, session],
        )
        .unwrap();
    core.db
        .execute(
            "UPDATE repositories SET barrier=? WHERE id=?",
            params![if restart { "writes" } else { "all" }, repo],
        )
        .unwrap();
    let op = gitsvc::id();
    gitsvc::api::operation_insert(&core, &op, "archive", &repo, "waiting_for_sessions").unwrap();
    let shared = Arc::new(Mutex::new(core));
    if restart {
        gitsvc::jobs::recover(&shared).unwrap();
    }
    gitsvc::jobs::tick(&shared).unwrap();
    let core = shared.lock().unwrap();
    assert_eq!(op_status(&core, &op), "completed");
    assert_eq!(
        store::repository(&core.db, &repo)
            .unwrap()
            .unwrap()
            .barrier
            .as_deref(),
        Some("all")
    );
}
