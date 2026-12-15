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
        "DROP TABLE pull_receipts; DROP TABLE pull_events; DROP TABLE pull_requests;
         DELETE FROM schema_migrations WHERE version=7;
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
        assert_eq!(count(&db, "SELECT max(version) FROM schema_migrations"), 7);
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
    db.execute_batch("DROP TABLE pull_receipts; DROP TABLE pull_events; DROP TABLE pull_requests; DROP TABLE url_imports;DELETE FROM schema_migrations WHERE version>=6;CREATE TRIGGER url_schema_fault BEFORE INSERT ON audit_events WHEN NEW.action='service.schema_migration' AND json_extract(NEW.details,'$.schema_version')=6 BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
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
            "DROP TABLE pull_receipts; DROP TABLE pull_events; DROP TABLE pull_requests; DROP TABLE repository_routes; DROP TABLE url_imports; DROP TABLE web_uploads; DROP TABLE web_login_limits; DROP TABLE web_sessions; DROP TABLE web_challenges; DROP TABLE web_accounts; DELETE FROM schema_migrations WHERE version>=2;",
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
        "#!/usr/bin/python3\nimport os,sys,time\nif 'bundle' in sys.argv and 'create' in sys.argv:\n open({},'w').close()\n time.sleep(0.3)\nos.execv('/usr/bin/git',['git',*sys.argv[1:]])\n",
        serde_json::to_string(&marker.to_str().unwrap()).unwrap()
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
    worker.join().unwrap().unwrap();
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
