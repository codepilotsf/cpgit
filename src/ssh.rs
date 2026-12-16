use crate::{api, config::Config, git, policy::Core, store};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::fd::AsFd,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub struct GitRequest {
    pub repository_route: String,
    pub write: bool,
}
pub fn parse_command(command: &str) -> Result<Option<GitRequest>> {
    if command.is_empty() {
        return Ok(None);
    }
    ensure!(
        command.len() <= 256 && !command.chars().any(char::is_control),
        "unsupported Git command"
    );
    let (program, route) = command.split_once(' ').context("unsupported Git command")?;
    let write = match program {
        "git-upload-pack" => false,
        "git-receive-pack" => true,
        _ => anyhow::bail!("unsupported Git command"),
    };
    let route = if route.starts_with('\'') {
        ensure!(
            route.ends_with('\'') && route.len() >= 2,
            "unsupported quoting"
        );
        &route[1..route.len() - 1]
    } else {
        route
    };
    let route = route.strip_prefix('/').unwrap_or(route);
    let repository_route = route
        .strip_suffix(".git")
        .context("unsupported repository route")?;
    ensure!(
        valid_route(repository_route),
        "unsupported repository route"
    );
    Ok(Some(GitRequest {
        repository_route: repository_route.into(),
        write,
    }))
}
pub fn valid_route(route: &str) -> bool {
    if let Some(id) = route.strip_prefix("repos/") {
        crate::valid_id(id)
    } else {
        store::valid_clone_name(route)
    }
}
pub fn forced_identity(command: &str) -> Result<&str> {
    let key = command
        .strip_prefix("gitsvc-session ")
        .context("restricted login: command rejected")?;
    ensure!(crate::valid_id(key), "restricted login: command rejected");
    Ok(key)
}
pub fn lookup(cfg: &Config, key_type: &str, data: &str) -> Result<()> {
    ensure!(
        ["ssh-ed25519", "ssh-rsa"].contains(&key_type) && data.len() <= 16384,
        "invalid public key"
    );
    let (code, value) = api::client(
        &cfg.socket("lookup"),
        "POST",
        "/lookup",
        None,
        &json!({"public_key":format!("{key_type} {data}")}),
        None,
        None,
    )?;
    ensure!(code == 200, "key lookup unavailable");
    let line = value["line"].as_str().context("invalid key response")?;
    if !line.is_empty() {
        println!("{line}");
    }
    Ok(())
}
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
extern "C" fn stop(_: i32) {
    STOP.store(true, std::sync::atomic::Ordering::Relaxed);
}
struct ChildGroup {
    child: std::process::Child,
    done: bool,
}
impl ChildGroup {
    fn kill(&mut self) {
        if self.done {
            return;
        }
        // Only signal while our unreaped child handle owns the group-leader PID.
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGTERM);
        }
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.wait();
        self.done = true;
    }
}
impl Drop for ChildGroup {
    fn drop(&mut self) {
        self.kill();
    }
}
pub fn session(cfg: &Config, config_path: &Path, key: &str) -> Result<i32> {
    ensure!(crate::valid_id(key), "invalid key identity");
    let original = std::env::var("SSH_ORIGINAL_COMMAND").unwrap_or_default();
    if original == "cpgit-pr" {
        // The forced login fixes the identity. No remote command text or input
        // supplies a key ID, management route, program name or command arguments.
        unsafe {
            libc::alarm(20);
        }
        let mut bytes = Vec::new();
        std::io::stdin().take(32769).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 32768, "request too large");
        let request: Value =
            serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("invalid request"))?;
        let (status, body) = api::session_client(
            &cfg.socket("sessions"),
            "/pull",
            &json!({"key_id":key,"request":request}),
            12,
        )?;
        println!("{}", json!({"status":status,"body":body}));
        return Ok(if status == 200 { 0 } else { 1 });
    }
    let Some(request) = parse_command(&original)? else {
        eprintln!("Authenticated Git service. Interactive shells are disabled.");
        return Ok(0);
    };
    let source = std::env::var("SSH_CONNECTION")
        .ok()
        .and_then(|s| {
            s.split_whitespace()
                .next()?
                .parse::<std::net::IpAddr>()
                .ok()
        })
        .map(|ip| ip.to_string());
    let (code, admission) = api::client(
        &cfg.socket("sessions"),
        "POST",
        "/admit",
        None,
        &json!({"key_id":key,"repository_route":request.repository_route,"write":request.write,"source_address":source}),
        None,
        None,
    )?;
    ensure!(code == 200, "Git access denied or temporarily unavailable");
    let cap = admission["capability"]
        .as_str()
        .context("invalid admission response")?;
    let result = (|| {
        let repository_id = admission["repository_id"]
            .as_str()
            .context("invalid repository admission")?;
        ensure!(
            crate::valid_id(repository_id),
            "invalid repository admission"
        );
        let _lock = git::lock(cfg, repository_id, request.write)?;
        let path = cfg.repo(repository_id)?;
        ensure!(
            admission["path"].as_str() == path.to_str(),
            "invalid repository admission"
        );
        unsafe {
            libc::umask(0o007);
        }
        let mut cmd = git::command(cfg);
        // Repo roots belong to the daemon, while workers use a separate UID.
        // This path came from canonical ID admission under daemon-owned parents.
        cmd.arg("-c")
            .arg(format!("safe.directory={}", path.display()));
        if request.write {
            // Native Git sends keepalives during quiet server-side pack
            // processing. Keep them well inside our inactivity window.
            cmd.arg("-c")
                .arg(format!(
                    "receive.keepAlive={}",
                    (cfg.git_idle_seconds / 3).clamp(1, 5)
                ))
                .arg("receive-pack")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
        } else {
            cmd.arg("upload-pack")
                .arg(format!("--timeout={}", cfg.git_idle_seconds))
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit());
        }
        cmd.arg(&path).stderr(Stdio::inherit());
        cmd.env("GITSVC_CONFIG", config_path)
            .env("GITSVC_CAPABILITY", cap)
            .env("GITSVC_REPOSITORY", repository_id);
        if std::env::var("GIT_PROTOCOL").as_deref() == Ok("version=2") {
            cmd.env("GIT_PROTOCOL", "version=2");
        }
        git::limits(&mut cmd, cfg.receive_timeout_seconds);
        // If the wrapper is killed, terminate the immediate Git child as well.
        let parent = unsafe { libc::getpid() };
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(std::io::Error::other("session owner disappeared"));
                }
                Ok(())
            });
        }
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe {
                libc::signal(signal, stop as *const () as libc::sighandler_t);
            }
        }
        let mut child = ChildGroup {
            child: cmd.spawn()?,
            done: false,
        };
        let start = Instant::now();
        // Flow control stays with the pipes. Count native progress (including
        // Git keepalives), never the wrapper's policy heartbeat. Once stdin
        // reaches EOF the remaining work belongs to Git, under the wall limit.
        let progress = std::sync::Arc::new(std::sync::Mutex::new(Some(start)));
        if let Some(mut input) = child.child.stdin.take() {
            let progress = progress.clone();
            std::thread::Builder::new().spawn(move || {
                let mut bytes = [0; 32768];
                let mut source = std::io::stdin().lock();
                while let Ok(n) = source.read(&mut bytes) {
                    if n == 0 {
                        *progress.lock().unwrap() = None;
                        break;
                    }
                    if input.write_all(&bytes[..n]).is_err() {
                        break;
                    }
                    *progress.lock().unwrap() = Some(Instant::now());
                }
            })?;
        }
        let output = if let Some(mut source) = child.child.stdout.take() {
            let progress = progress.clone();
            let mut sink = fs::File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
            Some(
                std::thread::Builder::new().spawn(move || -> std::io::Result<()> {
                    let mut bytes = [0; 32768];
                    loop {
                        let n = source.read(&mut bytes)?;
                        if n == 0 {
                            return Ok(());
                        }
                        sink.write_all(&bytes[..n])?;
                        if let Some(last) = progress.lock().unwrap().as_mut() {
                            *last = Instant::now();
                        }
                    }
                })?,
            )
        } else {
            None
        };
        loop {
            // Keep the child unreaped until its entire process group is cleaned up.
            let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
            let wait = unsafe {
                libc::waitid(
                    libc::P_PID,
                    child.child.id(),
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            ensure!(wait == 0, "cannot inspect Git child");
            let info = unsafe { info.assume_init() };
            // Drain the final Git status before exiting, while still enforcing
            // the deadline if the client has stopped reading.
            if unsafe { info.si_pid() } != 0 && output.as_ref().is_none_or(|t| t.is_finished()) {
                let success = info.si_code == libc::CLD_EXITED && unsafe { info.si_status() } == 0;
                child.kill();
                if let Some(thread) = output {
                    thread
                        .join()
                        .map_err(|_| anyhow::anyhow!("Git output worker failed"))??;
                }
                return Ok((
                    if success { 0 } else { 1 },
                    if success { "success" } else { "failed" },
                ));
            }
            let check = api::client(
                &cfg.socket("sessions"),
                "POST",
                "/check",
                None,
                &json!({"capability":cap}),
                None,
                None,
            );
            let idle = request.write
                && progress.lock().unwrap().is_some_and(|last| {
                    last.elapsed().as_secs() >= u64::from(cfg.git_idle_seconds)
                })
                && !matches!(&check,Ok((200,reply)) if reply["validating"]==true);
            if idle
                || STOP.load(std::sync::atomic::Ordering::Relaxed)
                || start.elapsed().as_secs() >= cfg.receive_timeout_seconds
                || !matches!(check, Ok((200, _)))
            {
                child.kill();
                return Ok((1, "terminated"));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })();
    let status = result.as_ref().map(|(_, s)| *s).unwrap_or("failed");
    let finish = api::session_client(
        &cfg.socket("sessions"),
        "/finish",
        &json!({"capability":cap,"status":status}),
        45,
    );
    ensure!(
        matches!(finish, Ok((200, _))),
        "Git operation ended; outcome recording requires reconciliation"
    );
    Ok(result?.0)
}
pub fn hook(cfg: &Config, post: bool) -> Result<()> {
    let cap = std::env::var("GITSVC_CAPABILITY").context("missing session context")?;
    let repo = std::env::var("GITSVC_REPOSITORY").context("missing repository context")?;
    let mut input = String::new();
    std::io::stdin()
        .take((cfg.max_refs.saturating_mul(1200) + 1) as u64)
        .read_to_string(&mut input)?;
    ensure!(
        input.len() <= cfg.max_refs.saturating_mul(1200),
        "ref update limit"
    );
    let quarantine = std::env::var("GIT_OBJECT_DIRECTORY").ok();
    if !post && let Some(directory) = &quarantine {
        // Native Git uses mkdtemp(0700). The separate policy UID must read the
        // quarantine to inspect objects; grant only the configured data group.
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let path = Path::new(directory);
        let expected = cfg.repo(&repo)?.join("objects");
        ensure!(
            path.parent() == Some(expected.as_path())
                && path.file_name().and_then(|s| s.to_str()).is_some_and(|s| s
                    .starts_with("tmp_objdir-incoming-")
                    || s.starts_with("incoming-")),
            "invalid quarantine directory"
        );
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.uid() == unsafe { libc::geteuid() }
                && cfg.git_gid.is_none_or(|gid| gid == meta.gid()),
            "invalid quarantine ownership"
        );
        file.set_permissions(fs::Permissions::from_mode(0o2750))?;
    }
    let (status, _) = api::session_client(
        &cfg.socket("sessions"),
        if post {
            "/post-receive"
        } else {
            "/pre-receive"
        },
        &json!({"capability":cap,"repository_id":repo,"updates":input,"quarantine":quarantine}),
        cfg.receive_timeout_seconds.saturating_add(5),
    )?;
    ensure!(
        status == 200,
        "push denied by current policy or storage safeguards"
    );
    Ok(())
}
pub fn pre_receive(shared: &crate::policy::Shared, body: &Value, uid: u32) -> Result<Value> {
    let (cfg, repo, updates) = {
        let mut core = shared.lock().unwrap();
        ensure!(uid == core.cfg.git_uid, "forbidden");
        let cap = body["capability"].as_str().context("invalid_input")?;
        core.check(cap)?;
        let session = core
            .sessions
            .get(&crate::digest(cap.as_bytes()))
            .context("unknown session")?;
        ensure!(
            session.write && body["repository_id"].as_str() == Some(&session.repo),
            "invalid session context"
        );
        let repo = store::repository(&core.db, &session.repo)?.context("repository missing")?;
        let updates = git::parse_updates(
            body["updates"].as_str().context("invalid_input")?,
            &repo.object_format,
            core.cfg.max_refs,
        )?;
        core.sessions
            .get_mut(&crate::digest(cap.as_bytes()))
            .unwrap()
            .validating = true;
        (core.cfg.clone(), repo, updates)
    };
    let path = git::verify_identity(&cfg, &repo)?;
    let quarantine = body
        .get("quarantine")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    if let Some(q) = &quarantine {
        ensure!(
            q.parent() == Some(&path.join("objects"))
                && q.file_name().and_then(|s| s.to_str()).is_some_and(|s| s
                    .starts_with("tmp_objdir-incoming-")
                    || s.starts_with("incoming-")),
            "invalid quarantine context"
        );
        ensure!(
            !fs::symlink_metadata(q)?.file_type().is_symlink(),
            "unsafe quarantine"
        );
    }
    let allocated = git::allocated(&path)?; // Quarantine lies inside objects and is counted once.
    ensure!(
        allocated.saturating_add(allocated / 100 + 65536) <= repo.quota_bytes,
        "repository quota exceeded"
    );
    git::capacity(&cfg, 0, 65536)?;
    git::check_objects(&cfg, &path, &updates, quarantine.as_deref())?;
    let current = git::refs(&cfg, &path)?;
    let mut count = current.len();
    for u in &updates {
        if u.new.bytes().all(|b| b == b'0') {
            count = count.saturating_sub(usize::from(current.contains_key(&u.name)));
        } else if !current.contains_key(&u.name) {
            count += 1;
        }
    }
    ensure!(count <= cfg.max_refs, "too many refs");

    // Content analysis holds the repository writer lock in the Git wrapper,
    // not the policy mutex. Recheck committed policy after the scan.
    let mut core = shared.lock().unwrap();
    let cap = body["capability"].as_str().context("invalid_input")?;
    core.check(cap)?;
    let latest = store::repository(&core.db, &repo.id)?.context("repository missing")?;
    ensure!(
        git::allocated(&path)?.saturating_add(65536) <= latest.quota_bytes,
        "repository quota exceeded"
    );
    receive(&mut core, body, false)
}
pub fn receive(core: &mut Core, body: &Value, post: bool) -> Result<Value> {
    let cap = body["capability"].as_str().context("invalid_input")?;
    if !post {
        core.check(cap)?;
    }
    let s = core
        .sessions
        .get(&crate::digest(cap.as_bytes()))
        .context("unknown session")?;
    ensure!(
        s.write && body["repository_id"].as_str() == Some(&s.repo),
        "invalid session context"
    );
    let sid = s.id.clone();
    let repo_id = s.repo.clone();
    let user = s.user.clone();
    let repo = store::repository(&core.db, &repo_id)?.context("repository missing")?;
    let updates = git::parse_updates(
        body["updates"].as_str().context("invalid_input")?,
        &repo.object_format,
        core.cfg.max_refs,
    )?;
    if !post {
        let tx = core.db.transaction()?;
        // Reserve both intent and eventual audit space before authorizing Git.
        let cost = updates
            .iter()
            .map(|u| 2048 + u.name.len() * 2)
            .sum::<usize>();
        crate::admission::metadata(&tx, "git", &user, Some(&repo_id), cost)?;
        git::capacity(&core.cfg, 0, cost as u64)?;
        for u in &updates {
            tx.execute(
                "INSERT INTO receive_intents(session_id,ref,old_oid,new_oid) VALUES(?,?,?,?)",
                params![sid, u.name, u.old, u.new],
            )?;
        }
        store::audit(
            &tx,
            &user,
            "git.receive_intent",
            &repo_id,
            "intent",
            &sid,
            json!({"ref_count":updates.len()}),
        )?;
        tx.commit()?;
    } else {
        // post-receive runs only for refs that actually changed. Recheck the exact
        // previously recorded intent; never turn a requested update into success.
        let tx = core.db.transaction()?;
        for u in &updates {
            let changed=tx.execute("UPDATE receive_intents SET confirmed=1 WHERE session_id=? AND ref=? AND old_oid=? AND new_oid=? AND confirmed=0",params![sid,u.name,u.old,u.new])?;
            ensure!(changed == 1, "receive intent missing");
            store::audit(
                &tx,
                &user,
                "git.ref_update",
                &repo_id,
                "confirmed",
                &sid,
                json!({"ref":u.name,"old":u.old,"new":u.new}),
            )?;
        }
        tx.commit()?;
    }
    Ok(json!({"accepted":true}))
}
pub fn install_hooks(cfg: &Config) -> Result<()> {
    ensure!(
        !cfg.hooks.exists() || fs::read_dir(&cfg.hooks)?.next().is_none(),
        "hooks directory must be new or empty"
    );
    let mut missing = Vec::new();
    for path in cfg.hooks.ancestors() {
        if path.exists() {
            ensure!(
                !fs::symlink_metadata(path)?.file_type().is_symlink(),
                "unsafe hook parent"
            );
            break;
        }
        missing.push(path.to_path_buf());
    }
    for path in missing.into_iter().rev() {
        fs::create_dir(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    }
    fs::set_permissions(&cfg.hooks, fs::Permissions::from_mode(0o755))?;
    for name in ["pre-receive", "post-receive"] {
        std::os::unix::fs::symlink(&cfg.executable, cfg.hooks.join(name))?;
    }
    Ok(())
}
pub fn verify_hooks(cfg: &Config) -> Result<()> {
    let entries = fs::read_dir(&cfg.hooks)?.collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        entries.len() == 2,
        "only the fixed service hooks may be installed"
    );
    for path in cfg.hooks.ancestors() {
        let meta = fs::symlink_metadata(path)?;
        use std::os::unix::fs::MetadataExt;
        ensure!(
            meta.is_dir() && !meta.file_type().is_symlink(),
            "unsafe hook directory"
        );
        if !cfg.development {
            ensure!(
                meta.mode() & 0o022 == 0
                    && meta.uid() != cfg.git_uid
                    && meta.uid() != cfg.lookup_uid
                    && Some(meta.uid()) != cfg.web_uid,
                "Git workers must not control hooks"
            );
        }
    }
    for name in ["pre-receive", "post-receive"] {
        ensure!(
            fs::read_link(cfg.hooks.join(name))? == cfg.executable,
            "invalid fixed hook target"
        );
    }
    Ok(())
}
use std::os::unix::fs::PermissionsExt;
