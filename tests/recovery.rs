use gitsvc::{config::Config, git, policy::Core, store};
use rusqlite::params;
use serde_json::json;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

fn fixture(root: &Path) -> Config {
    let cfg = Config {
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
    cfg.validate().unwrap();
    store::bootstrap(&cfg).unwrap();
    gitsvc::ssh::install_hooks(&cfg).unwrap();
    cfg
}
fn pending(core: &Core) -> (String, String) {
    let repo = gitsvc::id();
    let op = gitsvc::id();
    core.db.execute("INSERT INTO repositories(id,name,state,default_branch,object_format,quota_bytes,created_at) VALUES(?,'Crash fixture','provisioning','main','sha1',10485760,?)",params![repo,gitsvc::now()]).unwrap();
    gitsvc::api::operation_insert(core, &op, "provision", &repo, "pending").unwrap();
    (repo, op)
}
#[test]
fn pull_upgrade_from_six_is_atomic_and_preserves_web_and_import_state() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let db = store::open(&cfg).unwrap();
    db.execute_batch(
        "DROP TABLE operation_actors; DROP TABLE admission_usage; DROP INDEX queued_jobs; DROP INDEX key_owner; DROP INDEX receipt_operation; DROP TABLE pull_receipts; DROP TABLE pull_events; DROP TABLE pull_requests;
         DELETE FROM schema_migrations WHERE version>=7;
         INSERT INTO web_accounts SELECT id, 'owner@example.invalid' FROM users LIMIT 1;
         INSERT INTO web_sessions SELECT 'session',user_id,1,2000000000,123,100 FROM web_accounts;
         INSERT INTO repositories(id,name,state,default_branch,object_format,quota_bytes,created_at)
             VALUES('repo','Example','active','main','sha1',10485760,100);
         INSERT INTO operations(id,kind,repository_id,phase,status,created_at,updated_at)
             VALUES('op','import','repo','done','completed',100,101);
         INSERT INTO url_imports SELECT 'op','repo','https://example.invalid/test.git',user_id,1,NULL,100 FROM web_accounts;
         CREATE TRIGGER pull_schema_fault BEFORE INSERT ON audit_events
         WHEN NEW.action='service.schema_migration' AND json_extract(NEW.details,'$.schema_version')=7
         BEGIN SELECT RAISE(ABORT,'test'); END;",
    ).unwrap();
    let count = |db: &rusqlite::Connection, sql: &str| {
        db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap()
    };
    let audits = "SELECT count(*) FROM audit_events WHERE action='service.schema_migration' AND json_extract(details,'$.schema_version')=7";
    let prior = count(&db, audits);
    drop(db);
    assert!(store::open(&cfg).is_err());
    let db = rusqlite::Connection::open(cfg.data_root.join("control/service.sqlite3")).unwrap();
    assert_eq!(count(&db, "SELECT max(version) FROM schema_migrations"), 6);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name GLOB 'pull_*'"
        ),
        0
    );
    db.execute_batch("DROP TRIGGER pull_schema_fault").unwrap();
    drop(db);
    for _ in 0..2 {
        let db = store::open(&cfg).unwrap();
        assert_eq!(
            count(&db, "SELECT max(version) FROM schema_migrations"),
            store::SCHEMA_VERSION
        );
        assert_eq!(count(&db, audits), prior + 1);
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('pull_requests','pull_events','pull_receipts')"
            ),
            3
        );
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM web_sessions s JOIN url_imports i ON s.user_id=i.actor WHERE s.revoked_at=123 AND i.operation_id='op'"
            ),
            1
        );
        assert_eq!(
            count(&db, "SELECT count(*) FROM pragma_foreign_key_check"),
            0
        );
    }
}

#[test]
fn incompatible_pre_release_schema_is_refused_before_any_upgrade() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let db = store::open(&cfg).unwrap();
    db.execute_batch(
        "DROP TABLE url_imports; DROP TABLE web_uploads; DROP TABLE web_login_limits;
        DROP TABLE web_sessions; DROP TABLE web_challenges; DROP TABLE web_accounts;
        DELETE FROM schema_migrations WHERE version>5;",
    )
    .unwrap();
    drop(db);
    assert!(store::open(&cfg).is_err());
    let db = rusqlite::Connection::open(cfg.data_root.join("control/service.sqlite3")).unwrap();
    assert_eq!(
        db.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        5
    );
}

#[test]
fn url_import_schema_migration_is_audited_and_atomic() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let db = store::open(&cfg).unwrap();
    db.execute_batch("DROP TABLE operation_actors; DROP TABLE admission_usage; DROP INDEX queued_jobs; DROP INDEX key_owner; DROP INDEX receipt_operation; DROP TABLE pull_receipts; DROP TABLE pull_events; DROP TABLE pull_requests; DROP TABLE url_imports;DELETE FROM schema_migrations WHERE version>=6;CREATE TRIGGER url_schema_fault BEFORE INSERT ON audit_events WHEN NEW.action='service.schema_migration' AND json_extract(NEW.details,'$.schema_version')=6 BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    drop(db);
    assert!(store::open(&cfg).is_err());
    let db = rusqlite::Connection::open(cfg.data_root.join("control/service.sqlite3")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='url_imports'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        5
    );
    db.execute_batch("DROP TRIGGER url_schema_fault").unwrap();
    drop(db);
    let db = store::open(&cfg).unwrap();
    assert_eq!(
        db.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        store::SCHEMA_VERSION
    );
}
#[test]
fn friendly_route_migration_is_atomic_deterministic_and_retains_storage() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let core = Core::new(cfg.clone()).unwrap();
    let (first, op) = pending(&core);
    let (second, _) = pending(&core);
    let record = store::repository(&core.db, &first).unwrap().unwrap();
    let stage = git::initialize(&cfg, &record, &op).unwrap();
    git::publish(&cfg, &record, &stage).unwrap();
    // Recreate the exact version-1 shape, including a deleted name collision.
    core.db
        .execute_batch(
            "DROP TABLE operation_actors; DROP TABLE admission_usage; DROP INDEX queued_jobs; DROP INDEX key_owner; DROP INDEX receipt_operation; DROP TABLE pull_receipts; DROP TABLE pull_events; DROP TABLE pull_requests; DROP TABLE repository_routes; DROP TABLE url_imports; DROP TABLE web_uploads; DROP TABLE web_login_limits; DROP TABLE web_sessions; DROP TABLE web_challenges; DROP TABLE web_accounts; DELETE FROM schema_migrations WHERE version>=2;",
        )
        .unwrap();
    core.db
        .execute(
            "UPDATE repositories SET name='cpgit',state='active',created_at=1 WHERE id=?",
            [&first],
        )
        .unwrap();
    core.db
        .execute(
            "UPDATE repositories SET name='CPGit',state='deleted',created_at=2 WHERE id=?",
            [&second],
        )
        .unwrap();
    core.db.execute_batch("CREATE TRIGGER migration_audit_fault BEFORE INSERT ON audit_events WHEN NEW.action='repository.clone_name' BEGIN SELECT RAISE(ABORT,'test audit failure'); END;").unwrap();
    drop(core);
    assert!(store::open(&cfg).is_err());
    let db = rusqlite::Connection::open(cfg.data_root.join("control/service.sqlite3")).unwrap();
    assert_eq!(
        db.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='repository_routes'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    db.execute_batch("DROP TRIGGER migration_audit_fault")
        .unwrap();
    drop(db);
    let db = store::open(&cfg).unwrap();
    assert_eq!(store::clone_name(&db, &first).unwrap(), "cpgit");
    assert_eq!(store::clone_name(&db, &second).unwrap(), "cpgit-2");
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM audit_events WHERE action='repository.clone_name'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert!(store::reserve_clone_name(&db, &first, "Reuse", Some("cpgit-2")).is_err());
    assert!(
        db.execute(
            "UPDATE repository_routes SET name='stolen' WHERE repository_id=?",
            [&first]
        )
        .is_err()
    );
    assert!(
        db.execute(
            "DELETE FROM repository_routes WHERE repository_id=?",
            [&second]
        )
        .is_err()
    );
    git::verify_identity(&cfg, &record).unwrap();
    drop(db);
    let db = store::open(&cfg).unwrap();
    assert_eq!(store::clone_name(&db, &first).unwrap(), "cpgit");
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM audit_events WHERE action='repository.clone_name'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
}
#[test]
fn provisioning_reconciles_before_initialization_after_init_and_after_rename() {
    for phase in 0..3 {
        let temp = tempfile::tempdir().unwrap();
        let cfg = fixture(temp.path());
        let core = Core::new(cfg.clone()).unwrap();
        let (repo, op) = pending(&core);
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        if phase > 0 {
            let stage = git::initialize(&cfg, &record, &op).unwrap();
            if phase > 1 {
                git::publish(&cfg, &record, &stage).unwrap();
            }
        }
        core.db
            .execute("UPDATE operations SET status='running' WHERE id=?", [&op])
            .unwrap();
        drop(core);
        let shared = Arc::new(Mutex::new(Core::new(cfg.clone()).unwrap()));
        gitsvc::jobs::recover(&shared).unwrap();
        gitsvc::jobs::tick(&shared).unwrap();
        let core = shared.lock().unwrap();
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "active", "phase {phase}");
        git::verify_identity(&cfg, &record).unwrap();
        assert_eq!(
            core.db
                .query_row("SELECT count(*) FROM repositories", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            core.db
                .query_row("SELECT status FROM operations WHERE id=?", [&op], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            "completed"
        );
    }
}
#[test]
fn audit_failure_denies_git_admission_and_never_leaves_a_live_session() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, op) = pending(&core);
    let r = store::repository(&core.db, &repo).unwrap().unwrap();
    let stage = git::initialize(&cfg, &r, &op).unwrap();
    git::publish(&cfg, &r, &stage).unwrap();
    core.db
        .execute("UPDATE repositories SET state='active' WHERE id=?", [&repo])
        .unwrap();
    let user: String = core
        .db
        .query_row("SELECT id FROM users", [], |r| r.get(0))
        .unwrap();
    let key = gitsvc::id();
    core.db.execute("INSERT INTO ssh_keys(id,user_id,public_key,fingerprint,label,created_at) VALUES(?,?,'fixture','SHA256:fixture','fixture',?)",params![key,user,gitsvc::now()]).unwrap();
    core.db.execute_batch("CREATE TRIGGER injected_audit_fault BEFORE INSERT ON audit_events BEGIN SELECT RAISE(ABORT,'test audit failure'); END;").unwrap();
    assert!(
        core.admit(&key, &repo, false, unsafe { libc::getpid() }, None)
            .is_err()
    );
    assert!(core.sessions.is_empty());
    assert_eq!(
        core.db
            .query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(core.db.execute("DELETE FROM audit_events", []).is_err());
    assert!(
        core.db
            .execute("UPDATE audit_events SET result='changed'", [])
            .is_err()
    );
}
#[test]
fn push_reconciliation_records_observation_instead_of_inventing_hook_confirmation() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let mut core = Core::new(cfg.clone()).unwrap();
    let (repo, op) = pending(&core);
    let r = store::repository(&core.db, &repo).unwrap().unwrap();
    let stage = git::initialize(&cfg, &r, &op).unwrap();
    git::publish(&cfg, &r, &stage).unwrap();
    core.db
        .execute("UPDATE repositories SET state='active' WHERE id=?", [&repo])
        .unwrap();
    let user: String = core
        .db
        .query_row("SELECT id FROM users", [], |r| r.get(0))
        .unwrap();
    let key = gitsvc::id();
    let sid = gitsvc::id();
    core.db.execute("INSERT INTO ssh_keys(id,user_id,public_key,fingerprint,label,created_at) VALUES(?,?,'fixture','SHA256:fixture','fixture',?)",params![key,user,gitsvc::now()]).unwrap();
    core.db.execute("INSERT INTO sessions(id,boot,key_id,user_id,repository_id,operation,policy_revision,status,started_at) VALUES(?,'old-boot',?,?,?,'write',1,'active',?)",params![sid,key,user,repo,gitsvc::now()]).unwrap();
    let mut cmd = git::command(&cfg);
    cmd.arg("--git-dir")
        .arg(cfg.repo(&repo).unwrap())
        .args(["hash-object", "-w", "--stdin"]);
    let oid = String::from_utf8(git::capture(cmd, Some(b"disposable object"), 5, 1024).unwrap())
        .unwrap()
        .trim()
        .to_owned();
    core.db
        .execute(
            "INSERT INTO receive_intents VALUES(?,'refs/tags/recovered',?,?,0)",
            params![sid, "0".repeat(40), oid],
        )
        .unwrap();
    git::run(
        &cfg,
        &cfg.repo(&repo).unwrap(),
        &["update-ref", "refs/tags/recovered", &oid],
    )
    .unwrap();
    core.reconcile_refs(&sid, &repo).unwrap();
    let result:String=core.db.query_row("SELECT result FROM audit_events WHERE action='git.ref_reconciliation' AND correlation_id=?",[&sid],|r|r.get(0)).unwrap();
    assert_eq!(result, "reconciled");
    let confirmed:i64=core.db.query_row("SELECT count(*) FROM audit_events WHERE action='git.ref_update' AND result='confirmed'",[],|r|r.get(0)).unwrap();
    assert_eq!(confirmed, 0);
    store::audit(
        &core.db,
        "fixture",
        "test.complete",
        &repo,
        "completed",
        &sid,
        json!({}),
    )
    .unwrap();
}

#[test]
fn export_completion_preserves_a_concurrent_archive_admission_barrier() {
    concurrent_export(false);
}

#[test]
fn deny_during_bundle_creation_interrupts_and_defers_export() {
    concurrent_export(true);
}

// A parallel test can fork with the export's lock fd just before it closes.
// Wait only for that descriptor to reach exec (CLOEXEC). The next tick must
// still complete the operation, exactly as it does with an uncontended lock.
fn wait_for_export_unlock(cfg: &Config, repo: &str) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match git::lock(cfg, repo, true) {
            Ok(_) => return,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
                    && std::time::Instant::now() < until =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => panic!("export lock unavailable: {error}"),
        }
    }
}

fn concurrent_export(deny: bool) {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = fixture(temp.path());
    let core = Core::new(cfg.clone()).unwrap();
    let (repo, provision) = pending(&core);
    let record = store::repository(&core.db, &repo).unwrap().unwrap();
    let stage = git::initialize(&cfg, &record, &provision).unwrap();
    git::publish(&cfg, &record, &stage).unwrap();
    core.db
        .execute("UPDATE repositories SET state='active' WHERE id=?", [&repo])
        .unwrap();
    core.db
        .execute(
            "UPDATE operations SET status='completed' WHERE id=?",
            [&provision],
        )
        .unwrap();
    let mut cmd = git::command(&cfg);
    cmd.arg("--git-dir")
        .arg(cfg.repo(&repo).unwrap())
        .args(["hash-object", "-w", "--stdin"]);
    let oid = String::from_utf8(git::capture(cmd, Some(b"export fixture"), 5, 1024).unwrap())
        .unwrap()
        .trim()
        .to_owned();
    git::run(
        &cfg,
        &cfg.repo(&repo).unwrap(),
        &["update-ref", "refs/tags/fixture", &oid],
    )
    .unwrap();
    let marker = temp.path().join("bundle-started");
    let wrapper = temp.path().join("controlled-git-delay");
    let script = format!(
        r#"#!/usr/bin/python3
import os,sys,time
if 'bundle' in sys.argv and 'create' in sys.argv:
    marker = {}
    open(marker,'w').close()
    deadline = time.monotonic() + 5
    while os.path.exists(marker) and time.monotonic() < deadline:
        time.sleep(.01)
    open(marker + '.continued','w').close()
os.execv('/usr/bin/git',['git',*sys.argv[1:]])
"#,
        serde_json::to_string(&marker.to_str().unwrap()).unwrap(),
    );
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    cfg.git = wrapper;
    drop(core);
    let core = Core::new(cfg.clone()).unwrap();
    let export = gitsvc::id();
    gitsvc::api::operation_insert(&core, &export, "export", &repo, "pending").unwrap();
    let shared = Arc::new(Mutex::new(core));
    let worker_shared = shared.clone();
    let worker = std::thread::spawn(move || gitsvc::jobs::tick(&worker_shared));
    for _ in 0..200 {
        if marker.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(marker.exists());
    if deny {
        shared
            .lock()
            .unwrap()
            .db
            .execute(
                "INSERT INTO emergency_denies VALUES(?,'repository',?,'fixture','operator',1,NULL)",
                params![gitsvc::id(), repo],
            )
            .unwrap();
        worker.join().unwrap().unwrap();
        assert!(!marker.with_extension("continued").exists());
        let dest = cfg.data_root.join("exports").join(&export);
        assert!(!dest.exists());
        {
            let mut core = shared.lock().unwrap();
            let blocked: bool = core.db.query_row(
                "SELECT status='pending' AND phase='blocked_by_deny' AND reserved_bytes=0 FROM operations WHERE id=?",
                [&export], |row| row.get(0)).unwrap();
            assert!(blocked);
            assert_eq!(core.job_reservation, 0);
            core.db
                .execute(
                    "UPDATE emergency_denies SET cleared_at=2 WHERE target_id=?",
                    [&repo],
                )
                .unwrap();
            core.cfg.git = "/usr/bin/git".into();
        }
        wait_for_export_unlock(&cfg, &repo);
        gitsvc::jobs::tick(&shared).unwrap();
        assert!(dest.join("manifest.json").is_file());
        return;
    }
    let archive = gitsvc::id();
    {
        let core = shared.lock().unwrap();
        core.db
            .execute(
                "UPDATE repositories SET barrier='writes' WHERE id=?",
                [&repo],
            )
            .unwrap();
        gitsvc::api::operation_insert(&core, &archive, "archive", &repo, "waiting_for_sessions")
            .unwrap();
    }
    std::fs::remove_file(&marker).unwrap();
    worker.join().unwrap().unwrap();
    wait_for_export_unlock(&cfg, &repo);
    {
        let core = shared.lock().unwrap();
        let record = store::repository(&core.db, &repo).unwrap().unwrap();
        assert_eq!(record.state, "active");
        assert_eq!(record.barrier.as_deref(), Some("writes"));
    }
    gitsvc::jobs::tick(&shared).unwrap();
    assert_eq!(
        store::repository(&shared.lock().unwrap().db, &repo)
            .unwrap()
            .unwrap()
            .state,
        "archived"
    );
}

#[test]
fn admission_upgrade_is_atomic_and_audited() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let db = store::open(&cfg).unwrap();
    db.execute_batch("DROP TABLE operation_actors; DROP TABLE admission_usage; DROP INDEX queued_jobs; DROP INDEX key_owner; DROP INDEX receipt_operation;
            DELETE FROM schema_migrations WHERE version=8;
            CREATE TRIGGER admission_fault BEFORE INSERT ON audit_events WHEN NEW.action='service.schema_migration' BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    drop(db);
    assert!(store::open(&cfg).is_err());
    let db = rusqlite::Connection::open(cfg.data_root.join("control/service.sqlite3")).unwrap();
    assert_eq!(
        db.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        7
    );
    assert!(!db.table_exists(None, "admission_usage").unwrap());
    db.execute_batch("DROP TRIGGER admission_fault").unwrap();
    drop(db);
    let db = store::open(&cfg).unwrap();
    assert!(db.table_exists(None, "admission_usage").unwrap());
}

#[test]
fn deny_at_import_selection_stops_staging() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let core = Core::new(cfg.clone()).unwrap();
    let (repo, op) = pending(&core);
    let upload = gitsvc::id();
    core.db
        .execute(
            "INSERT INTO uploads VALUES(?,'{}',1,1,?)",
            params![upload, op],
        )
        .unwrap();
    core.db
        .execute(
            "UPDATE operations SET kind='import',artifact=? WHERE id=?",
            params![upload, op],
        )
        .unwrap();
    // Make the deny visible at the exact boundary between selection and execution.
    core.db.execute_batch("CREATE TRIGGER deny_selected AFTER UPDATE OF status ON operations
        WHEN NEW.status='running'
        BEGIN INSERT INTO emergency_denies VALUES('deny','repository',NEW.repository_id,'fixture','operator',1,NULL); END;").unwrap();
    let shared = Arc::new(Mutex::new(core));
    gitsvc::jobs::tick(&shared).unwrap();
    assert!(!cfg.data_root.join("staging").join(&op).exists());
    assert!(!cfg.repo(&repo).unwrap().exists());
    let core = shared.lock().unwrap();
    let phase: String = core
        .db
        .query_row("SELECT phase FROM operations WHERE id=?", [op], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(phase, "blocked_by_deny");
}

#[test]
fn denied_queue_does_not_hide_eligible_work_and_resumes_on_clear() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = fixture(temp.path());
    let core = Core::new(cfg.clone()).unwrap();
    let mut blocked = Vec::new();
    for _ in 0..101 {
        let (repo, op) = pending(&core);
        core.db
            .execute(
                "INSERT INTO emergency_denies VALUES(?,'repository',?,'fixture','operator',1,NULL)",
                params![gitsvc::id(), repo],
            )
            .unwrap();
        blocked.push((repo, op));
    }
    let (other, op) = pending(&core);
    core.db
        .execute(
            "UPDATE operations SET created_at=created_at+1 WHERE id=?",
            [op],
        )
        .unwrap();
    let shared = Arc::new(Mutex::new(core));
    gitsvc::jobs::tick(&shared).unwrap();
    assert!(cfg.repo(&other).unwrap().exists());
    let repo = &blocked[0].0;
    assert!(!cfg.repo(repo).unwrap().exists());
    shared
        .lock()
        .unwrap()
        .db
        .execute(
            "UPDATE emergency_denies SET cleared_at=2 WHERE target_id=?",
            [repo],
        )
        .unwrap();
    gitsvc::jobs::tick(&shared).unwrap();
    assert!(cfg.repo(repo).unwrap().exists());
}

#[test]
fn quarantine_checks_include_objects_outside_the_update_graph() {
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = fixture(temp.path());
    let core = Core::new(cfg.clone()).unwrap();
    let (repo, op) = pending(&core);
    let record = store::repository(&core.db, &repo).unwrap().unwrap();
    let stage = git::initialize(&cfg, &record, &op).unwrap();
    let quarantine = stage.join("objects/incoming-fixture");
    std::fs::create_dir(&quarantine).unwrap();
    let mut cmd = git::command(&cfg);
    cmd.arg("--git-dir")
        .arg(&stage)
        .args(["hash-object", "-w", "--stdin"])
        .env("GIT_OBJECT_DIRECTORY", &quarantine);
    git::capture(cmd, Some(b"unreferenced"), 5, 1024).unwrap();
    cfg.max_blob_bytes = 4;
    assert!(git::check_objects(&cfg, &stage, &[], Some(&quarantine)).is_err());
    cfg.max_blob_bytes = 100;
    git::check_objects(&cfg, &stage, &[], Some(&quarantine)).unwrap();
}
