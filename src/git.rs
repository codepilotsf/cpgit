use crate::{
    config::{Config, nofollow},
    store::Repository,
};
use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub struct RepoLock(pub File);
pub fn lock(cfg: &Config, id: &str, write: bool) -> Result<RepoLock> {
    ensure!(crate::valid_id(id), "invalid repository ID");
    let path = cfg.data_root.join("locks").join(format!("{id}.lock"));
    let f = nofollow(&path, false)?;
    if write {
        f.try_lock_exclusive()?;
    } else {
        FileExt::try_lock_shared(&f)?;
    }
    Ok(RepoLock(f))
}
pub fn command(cfg: &Config) -> Command {
    let mut cmd = Command::new(&cfg.git);
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", cfg.data_root.join("empty-template"))
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GITSVC_STORAGE_ROOT", &cfg.data_root)
        .env(
            "GITSVC_MINIMUM_FREE_BYTES",
            cfg.minimum_free_bytes
                .max(fs2::total_space(&cfg.data_root).unwrap_or(0) / 100 * cfg.minimum_free_percent)
                .to_string(),
        )
        .env(
            "GITSVC_MINIMUM_FREE_INODES",
            cfg.minimum_free_inodes.to_string(),
        );
    if let Some(deadline) = cfg.job_deadline {
        cmd.env(
            "GITSVC_NATIVE_TIMEOUT_MS",
            deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .to_string(),
        );
    }
    for setting in [
        format!("core.hooksPath={}", cfg.hooks.display()),
        "core.fsmonitor=false".into(),
        "core.sharedRepository=group".into(),
        "core.attributesFile=/dev/null".into(),
        "gc.auto=0".into(),
        "maintenance.auto=false".into(),
        "receive.fsckObjects=true".into(),
        "transfer.fsckObjects=true".into(),
        "protocol.allow=never".into(),
        "protocol.ext.allow=never".into(),
        "protocol.file.allow=never".into(),
        "protocol.http.allow=never".into(),
        "protocol.https.allow=never".into(),
        "protocol.ssh.allow=never".into(),
        "protocol.git.allow=never".into(),
        "core.sshCommand=/bin/false".into(),
        "core.alternateRefsCommand=/bin/false".into(),
        "core.askPass=/bin/false".into(),
        "core.pager=/bin/false".into(),
        "credential.helper=".into(),
        "transfer.unpackLimit=1".into(),
        "receive.unpackLimit=1".into(),
        "fetch.unpackLimit=1".into(),
        format!("pack.threads={}", cfg.git_pack_threads),
        format!("pack.windowMemory={}", cfg.git_pack_window_memory_bytes),
        format!("pack.deltaCacheSize={}", cfg.git_delta_cache_bytes),
        format!(
            "core.deltaBaseCacheLimit={}",
            cfg.git_delta_base_cache_bytes
        ),
        format!("core.bigFileThreshold={}", cfg.git_big_file_threshold_bytes),
        format!("receive.maxInputSize={}", cfg.max_receive_pack_bytes),
    ] {
        cmd.arg("-c").arg(setting);
    }
    cmd
}
pub fn limits(cmd: &mut Command, seconds: u64) {
    cmd.process_group(0);
    // Children run native Git only; cap process resources in addition to deployment cgroups.
    unsafe {
        cmd.pre_exec(move || {
            for (resource, limit) in [
                (libc::RLIMIT_CPU, seconds.saturating_add(5)),
                (libc::RLIMIT_NOFILE, 256),
                (libc::RLIMIT_CORE, 0),
            ] {
                let r = libc::rlimit {
                    rlim_cur: limit as libc::rlim_t,
                    rlim_max: limit as libc::rlim_t,
                };
                if libc::setrlimit(resource, &r) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}
pub fn capture(cmd: Command, input: Option<&[u8]>, seconds: u64, cap: usize) -> Result<Vec<u8>> {
    capture_guarded(cmd, input, seconds, cap, || Ok(()))
}

/// Serialize launch with policy changes, then recheck while Git runs without
/// holding the policy mutex across long work or pipe I/O.
pub(crate) fn capture_guarded<G>(
    mut cmd: Command,
    input: Option<&[u8]>,
    seconds: u64,
    cap: usize,
    guard: impl Fn() -> Result<G>,
) -> Result<Vec<u8>> {
    let env = cmd
        .get_envs()
        .filter_map(|(k, v)| Some((k.to_str()?.to_owned(), v?.to_str()?.to_owned())))
        .collect::<BTreeMap<_, _>>();
    let monitor = env.get("GITSVC_STORAGE_ROOT").map(PathBuf::from);
    let work_root = env.get("GITSVC_WORK_ROOT").map(PathBuf::from);
    let work_bytes = env
        .get("GITSVC_WORK_BYTES")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let floor = env
        .get("GITSVC_MINIMUM_FREE_BYTES")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let inode_floor = env
        .get("GITSVC_MINIMUM_FREE_INODES")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let timeout = env
        .get("GITSVC_NATIVE_TIMEOUT_MS")
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(seconds))
        .min(Duration::from_secs(seconds));
    ensure!(!timeout.is_zero(), "Git analysis limit exceeded");
    limits(&mut cmd, seconds);
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = {
        let _guard = guard()?;
        cmd.spawn().context("start native Git")?
    };
    let overflow = Arc::new(AtomicBool::new(false));
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    fn drain(
        mut stream: impl Read + Send + 'static,
        cap: usize,
        overflow: Arc<AtomicBool>,
    ) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut buf = [0; 8192];
            loop {
                let n = stream.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                if out.len() + n > cap {
                    overflow.store(true, Ordering::SeqCst);
                } else {
                    out.extend_from_slice(&buf[..n]);
                }
            }
            Ok(out)
        })
    }
    let stdout = drain(out, cap, overflow.clone());
    let stderr = drain(err, 65536, overflow.clone());
    let stdin = child.stdin.take();
    let data = input.map(|i| i.to_vec());
    let writer = std::thread::spawn(move || {
        if let (Some(mut s), Some(data)) = (stdin, data) {
            let _ = s.write_all(&data);
        }
    });
    let start = Instant::now();
    let mut exceeded = false;
    let mut cancelled = None;
    let mut last_storage_check = Instant::now();
    loop {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        ensure!(
            unsafe {
                libc::waitid(
                    libc::P_PID,
                    child.id(),
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            } == 0,
            "cannot inspect Git child"
        );
        let info = unsafe { info.assume_init() };
        if unsafe { info.si_pid() } != 0 {
            break;
        }
        if start.elapsed() > timeout || overflow.load(Ordering::SeqCst) {
            exceeded = true;
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
        }
        if last_storage_check.elapsed() > Duration::from_millis(200) {
            if cancelled.is_none()
                && let Err(error) = guard()
            {
                cancelled = Some(error);
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
            }
            if let Some(root) = &work_root
                && !allocated_scan(root, true).is_ok_and(|bytes| bytes <= work_bytes)
            {
                exceeded = true;
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
            }
            if let Some(root) = &monitor {
                use std::{ffi::CString, os::unix::ffi::OsStrExt};
                let path = CString::new(root.as_os_str().as_bytes())?;
                let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
                let safe = unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } == 0 && {
                    let stat = unsafe { stat.assume_init() };
                    stat.f_bavail.saturating_mul(stat.f_frsize) >= floor
                        && stat.f_favail >= inode_floor
                };
                if !safe {
                    exceeded = true;
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                }
            }
            last_storage_check = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // Reap only after cleaning the group, so an unrelated reused PID cannot be signalled.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let status = child.wait()?;
    writer
        .join()
        .map_err(|_| anyhow::anyhow!("Git input worker failed"))?;
    let out = stdout
        .join()
        .map_err(|_| anyhow::anyhow!("Git output worker failed"))??;
    let _ = stderr.join();
    if let Some(error) = cancelled {
        return Err(error);
    }
    ensure!(
        !exceeded && !overflow.load(Ordering::SeqCst),
        "Git analysis limit exceeded"
    );
    ensure!(status.success(), "native Git validation failed");
    Ok(out)
}
pub fn run(cfg: &Config, path: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut cmd = command(cfg);
    cmd.arg("--git-dir").arg(path).args(args);
    capture(cmd, None, cfg.receive_timeout_seconds, 32 << 20)
}
pub fn valid_branch(cfg: &Config, branch: &str) -> Result<()> {
    ensure!(
        !branch.is_empty()
            && branch.len() <= 200
            && !branch.starts_with('-')
            && branch != "HEAD"
            && !branch.chars().any(char::is_control),
        "invalid branch"
    );
    let mut cmd = command(cfg);
    cmd.arg("check-ref-format")
        .arg(format!("refs/heads/{branch}"));
    capture(cmd, None, 5, 1024)?;
    Ok(())
}
pub fn valid_ref(name: &str) -> bool {
    (name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
        && name.len() <= 1024
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b"~^:?*[\\".contains(&b))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}
pub fn allocated(path: &Path) -> Result<u64> {
    allocated_scan(path, false)
}

#[cfg(test)]
mod allocation_tests {
    use super::*;

    #[test]
    fn live_scan_tolerates_git_finalization_without_weakening_strict_scan() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("temporary"), [42; 4096]).unwrap();
        fs::hard_link(root.path().join("temporary"), root.path().join("finalized")).unwrap();
        assert!(allocated(root.path()).is_err());
        assert!(allocated_scan(root.path(), true).is_ok());
        fs::remove_file(root.path().join("temporary")).unwrap();
        assert!(allocated(root.path()).is_ok());

        let running = Arc::new(AtomicBool::new(true));
        let flag = running.clone();
        let path = root.path().to_owned();
        let mover = std::thread::spawn(move || {
            while flag.load(Ordering::SeqCst) {
                fs::rename(path.join("finalized"), path.join("temporary")).unwrap();
                fs::rename(path.join("temporary"), path.join("finalized")).unwrap();
            }
        });
        let results = (0..100)
            .map(|_| allocated_scan(root.path(), true))
            .collect::<Vec<_>>();
        running.store(false, Ordering::SeqCst);
        mover.join().unwrap();
        assert!(results.into_iter().all(|r| r.is_ok()));
        assert!(allocated(root.path()).is_ok());
    }
}

fn allocated_scan(root: &Path, live: bool) -> Result<u64> {
    let mut pending = vec![root.to_path_buf()];
    let mut total = 0u64;
    let mut entries = 0usize;
    let started = Instant::now();
    while let Some(path) = pending.pop() {
        entries += 1;
        ensure!(
            entries <= 1_000_000 && started.elapsed() < Duration::from_secs(30),
            "storage scan limit exceeded"
        );
        // Native Git renames/unlinks temporary files and briefly hard-links
        // finalized objects while running. A live budget scan must tolerate
        // those transitions; the strict post-job ownership scan still rejects
        // hard links. Count every link conservatively rather than deduplicating.
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if live && path != root && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        ensure!(!meta.file_type().is_symlink(), "symlink in storage");
        total = total
            .checked_add(meta.blocks().saturating_mul(512))
            .context("size overflow")?;
        if meta.is_dir() {
            let children = match fs::read_dir(&path) {
                Ok(children) => children,
                Err(error)
                    if live && path != root && error.kind() == std::io::ErrorKind::NotFound =>
                {
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            for child in children {
                match child {
                    Ok(child) => pending.push(child.path()),
                    Err(error) if live && error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                }
                ensure!(pending.len() <= 1_000_000, "storage scan limit exceeded");
            }
        } else {
            ensure!(
                meta.is_file() && (live || meta.nlink() == 1),
                "unsupported storage entry"
            );
        }
    }
    Ok(total)
}
/// Remove a service-owned tree without following symlinks. A symlink, hard link,
/// or unexpected entry fails closed rather than escaping the canonical root.
pub fn remove_tree(path: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        !meta.file_type().is_symlink(),
        "unsafe purge target: symlink"
    );
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_tree(&entry?.path())?;
        }
        File::open(path)?.sync_all()?;
        fs::remove_dir(path)?;
    } else {
        ensure!(
            meta.is_file() && meta.nlink() == 1,
            "unsafe purge target: unexpected entry"
        );
        fs::remove_file(path)?;
    }
    Ok(())
}

fn require_real_dir(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir() && !meta.file_type().is_symlink(),
        "unsafe purge ancestor"
    );
    Ok(())
}

fn require_absent(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
        "purge target remains"
    );
    Ok(())
}

/// Remove one operation/upload directory by opaque ID under a fixed service root.
pub fn remove_owned_dir(base: &Path, id: &str) -> Result<()> {
    ensure!(crate::valid_id(id), "invalid purge artifact ID");
    require_real_dir(base)?;
    let path = base.join(id);
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            ensure!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "unsafe purge artifact"
            );
            remove_tree(&path)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    File::open(base)?.sync_all()?;
    require_absent(&path)
}

/// Physically remove the one canonical UUID repository tree. The caller holds the
/// exclusive repository lock and has already drained every admitted operation.
pub fn purge_repository_storage(cfg: &Config, repo_id: &str) -> Result<()> {
    ensure!(crate::valid_id(repo_id), "invalid repository ID");
    require_real_dir(&cfg.data_root)?;
    let repos = cfg.data_root.join("repos");
    require_real_dir(&repos)?;
    let path = cfg.repo(repo_id)?;
    let shard = path.parent().context("invalid repository path")?;
    match fs::symlink_metadata(shard) {
        Ok(meta) => ensure!(
            meta.is_dir() && !meta.file_type().is_symlink(),
            "unsafe repository shard"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            ensure!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "unsafe repository purge target"
            );
            remove_tree(&path)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if shard.exists() {
        File::open(shard)?.sync_all()?;
    }
    File::open(&repos)?.sync_all()?;
    require_absent(&path)
}

pub fn capacity(cfg: &Config, reserved: u64, requested: u64) -> Result<Value> {
    let report = capacity_report(cfg, reserved)?;
    ensure!(
        report["free_bytes"].as_u64().unwrap_or(0)
            >= report["floor_bytes"]
                .as_u64()
                .unwrap_or(u64::MAX)
                .saturating_add(reserved)
                .saturating_add(requested)
            && report["free_inodes"].as_u64().unwrap_or(0) >= cfg.minimum_free_inodes.max(1),
        "storage safety threshold"
    );
    Ok(report)
}
pub fn capacity_report(cfg: &Config, reserved: u64) -> Result<Value> {
    let free = fs2::available_space(&cfg.data_root)?;
    let total = fs2::total_space(&cfg.data_root)?;
    let floor = cfg
        .minimum_free_bytes
        .max(65536)
        .max(total / 100 * cfg.minimum_free_percent);
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(cfg.data_root.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    ensure!(
        unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } == 0,
        "filesystem statistics unavailable"
    );
    let stat = unsafe { stat.assume_init() };
    Ok(
        json!({"free_bytes":free,"total_bytes":total,"floor_bytes":floor,"free_inodes":stat.f_favail,"reserved_bytes":reserved,"hard_boundary_confirmed":cfg.storage_boundary_confirmed,"development":cfg.development,"safe":free>=floor.saturating_add(reserved) && stat.f_favail>=cfg.minimum_free_inodes.max(1)}),
    )
}
pub fn verify_identity(cfg: &Config, repo: &Repository) -> Result<PathBuf> {
    let path = cfg.repo(&repo.id)?;
    for item in [&cfg.data_root.join("repos"), path.parent().unwrap(), &path] {
        let m = fs::symlink_metadata(item)?;
        ensure!(
            m.is_dir() && !m.file_type().is_symlink(),
            "repository storage missing or unsafe"
        );
    }
    let marker = fs::symlink_metadata(path.join("gitsvc-id"))?;
    ensure!(
        marker.is_file()
            && !marker.file_type().is_symlink()
            && marker.nlink() == 1
            && marker.len() == 36,
        "invalid repository marker"
    );
    ensure!(
        fs::read_to_string(path.join("gitsvc-id"))? == repo.id,
        "repository identity mismatch"
    );
    for item in ["config", "HEAD", "objects", "refs"] {
        let m = fs::symlink_metadata(path.join(item))?;
        ensure!(!m.file_type().is_symlink(), "unsafe repository entry");
    }
    ensure!(
        !path.join("objects/info/alternates").try_exists()?
            && !path.join("shallow").try_exists()?
            && !path.join("commondir").try_exists()?
            && !path.join("config.worktree").try_exists()?,
        "unsupported object store"
    );
    verify_safe_config(&path)?;
    Ok(path)
}
/// Reject any repository-local Git configuration outside the fixed bare-repo allowlist.
/// Prevents restored or modified local config from enabling promisor remotes, includes,
/// hooks, fsmonitor, or arbitrary command execution keys.
fn verify_safe_config(repo_path: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(repo_path.join("config"))?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1 && meta.len() <= 16384,
        "unsafe repository config"
    );
    let mut text = String::new();
    file.take(16385).read_to_string(&mut text)?;
    ensure!(text.len() <= 16384, "unsafe repository config");
    let mut section: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        ensure!(!line.ends_with('\\'), "unsafe repository config");
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let name = inner.trim();
            ensure!(
                !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "unsafe repository config section"
            );
            section = Some(name.to_ascii_lowercase());
            continue;
        }
        let sec = section.as_deref().context("unsafe repository config")?;
        let (key, value) = line.split_once('=').context("unsafe repository config")?;
        let key = key.trim().to_ascii_lowercase();
        let allowed = matches!(
            (sec, key.as_str()),
            (
                "core",
                "repositoryformatversion"
                    | "filemode"
                    | "bare"
                    | "sharedrepository"
                    | "logallrefupdates"
                    | "ignorecase"
                    | "precomposeunicode"
                    | "symlinks"
            ) | ("extensions", "objectformat")
                | ("gc", "auto")
                | ("maintenance", "auto")
                | (
                    "receive",
                    "fsckobjects" | "denycurrentbranch" | "denynonfastforwards"
                )
        );
        ensure!(
            allowed && value.trim().bytes().all(|b| b.is_ascii_alphanumeric()),
            "unsafe repository config key"
        );
    }
    Ok(())
}
pub fn initialize(cfg: &Config, repo: &Repository, operation: &str) -> Result<PathBuf> {
    initialize_guarded(cfg, repo, operation, || Ok(()))
}
pub(crate) fn initialize_guarded<G>(
    cfg: &Config,
    repo: &Repository,
    operation: &str,
    guard: impl Fn() -> Result<G>,
) -> Result<PathBuf> {
    ensure!(crate::valid_id(operation), "invalid operation ID");
    let stage = cfg.data_root.join("staging").join(operation);
    if stage.exists() {
        let meta = fs::symlink_metadata(&stage)?;
        ensure!(
            meta.is_dir() && !meta.file_type().is_symlink(),
            "unsafe staging entry"
        );
        if stage.join("gitsvc-id").exists() {
            ensure!(
                fs::read_to_string(stage.join("gitsvc-id"))? == repo.id,
                "unrecognized staging directory"
            );
        } else {
            ensure!(
                fs::read_dir(&stage)?.next().is_none(),
                "unrecognized staging directory"
            );
        }
        // A known incomplete service-created stage may be rebuilt, but never a published repository.
        fs::remove_dir_all(&stage)?;
    }
    {
        let _guard = guard()?;
        fs::create_dir(&stage)?;
        fs::write(stage.join("gitsvc-id"), &repo.id)?;
    }
    let mut cmd = command(cfg);
    cmd.arg("init")
        .arg("--bare")
        .arg(format!("--object-format={}", repo.object_format))
        .arg(format!("--initial-branch={}", repo.default_branch))
        .arg(format!(
            "--template={}",
            cfg.data_root.join("empty-template").display()
        ))
        .arg(&stage);
    capture_guarded(cmd, None, 30, 4096, &guard)?;
    // No imported configuration, hooks, alternates or remote credentials survive initialization.
    for (name, value) in [
        ("gc.auto", "0"),
        ("maintenance.auto", "false"),
        ("receive.fsckObjects", "true"),
        ("receive.denyCurrentBranch", "ignore"),
        ("core.logAllRefUpdates", "true"),
    ] {
        let mut cmd = command(cfg);
        cmd.arg("--git-dir")
            .arg(&stage)
            .args(["config", name, value]);
        capture_guarded(cmd, None, cfg.receive_timeout_seconds, 4096, &guard)?;
    }
    Ok(stage)
}
pub fn publish(cfg: &Config, repo: &Repository, stage: &Path) -> Result<()> {
    prepare_publication(cfg, repo, stage)?;
    publish_prepared(cfg, repo, stage)
}
pub fn prepare_publication(cfg: &Config, repo: &Repository, stage: &Path) -> Result<()> {
    let path = cfg.repo(&repo.id)?;
    let parent = path.parent().unwrap();
    if !parent.exists() {
        fs::create_dir(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o750))?;
        if let Some(gid) = cfg.git_gid {
            crate::config::group(parent, gid)?;
        }
    }
    ensure!(!path.exists(), "destination already exists");
    fn sync_tree(path: &Path, cfg: &Config) -> Result<()> {
        let m = fs::symlink_metadata(path)?;
        ensure!(!m.file_type().is_symlink(), "unsafe staged entry");
        if m.is_dir() {
            for e in fs::read_dir(path)? {
                sync_tree(&e?.path(), cfg)?;
            }
            fs::set_permissions(path, fs::Permissions::from_mode(0o2770))?;
        } else {
            ensure!(m.is_file(), "unsafe staged file");
            fs::set_permissions(path, fs::Permissions::from_mode(0o660))?;
        }
        if let Some(gid) = cfg.git_gid {
            crate::config::group(path, gid)?;
        }
        File::open(path)?.sync_all()?;
        Ok(())
    }
    sync_tree(stage, cfg)?;
    Ok(())
}
pub fn publish_prepared(cfg: &Config, repo: &Repository, stage: &Path) -> Result<()> {
    let path = cfg.repo(&repo.id)?;
    let parent = path.parent().unwrap();
    // Linux renameat2 NOREPLACE makes publication immune to destination replacement.
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let src = CString::new(stage.as_os_str().as_bytes())?;
    let dst = CString::new(path.as_os_str().as_bytes())?;
    ensure!(
        unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                src.as_ptr(),
                libc::AT_FDCWD,
                dst.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } == 0,
        "atomic repository publication failed"
    );
    File::open(parent)?.sync_all()?;
    File::open(stage.parent().unwrap())?.sync_all()?;
    Ok(())
}
pub fn refs(cfg: &Config, path: &Path) -> Result<BTreeMap<String, String>> {
    let out = run(
        cfg,
        path,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    )?;
    let text = String::from_utf8(out)?;
    let mut refs = BTreeMap::new();
    for line in text.lines() {
        let (name, oid) = line.split_once(' ').context("invalid ref listing")?;
        ensure!(
            name.starts_with("refs/heads/") || name.starts_with("refs/tags/"),
            "unsupported ref namespace"
        );
        refs.insert(name.to_owned(), oid.to_owned());
        ensure!(refs.len() <= cfg.max_refs, "too many refs");
    }
    Ok(refs)
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RefUpdate {
    pub old: String,
    pub new: String,
    pub name: String,
}
pub fn parse_updates(input: &str, format: &str, max: usize) -> Result<Vec<RefUpdate>> {
    let width = if format == "sha256" { 64 } else { 40 };
    let mut out = Vec::new();
    let mut names = std::collections::HashSet::new();
    for line in input.lines() {
        let fields: Vec<_> = line.split(' ').collect();
        ensure!(fields.len() == 3, "invalid ref update");
        let (old, new, name) = (fields[0], fields[1], fields[2]);
        ensure!(
            [old, new].iter().all(|s| s.len() == width
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())),
            "invalid object ID"
        );
        ensure!(
            valid_ref(name) && names.insert(name),
            "unsupported or duplicate ref"
        );
        out.push(RefUpdate {
            old: old.into(),
            new: new.into(),
            name: name.into(),
        });
        ensure!(out.len() <= max, "too many ref updates");
    }
    ensure!(!out.is_empty(), "empty ref update set");
    Ok(out)
}
fn check_object_batch(cfg: &Config, sizes: &[u8]) -> Result<()> {
    let mut count = 0usize;
    for line in std::str::from_utf8(sizes)?.lines() {
        if line.is_empty() {
            continue;
        }
        count += 1;
        ensure!(count <= cfg.max_objects, "too many objects");
        let f: Vec<_> = line.split(' ').collect();
        ensure!(f.len() == 3, "object missing");
        let size: u64 = f[2].parse()?;
        if f[1] == "blob" {
            ensure!(size <= cfg.max_blob_bytes, "blob exceeds configured limit");
        }
    }
    Ok(())
}
pub fn check_objects(
    cfg: &Config,
    path: &Path,
    updates: &[RefUpdate],
    quarantine: Option<&Path>,
) -> Result<()> {
    if let Some(q) = quarantine {
        // Inspect every object physically present in the quarantine (including unreachable
        // objects, even on delete-only pushes) without consulting repository alternates.
        let mut all = command(cfg);
        all.arg("--git-dir")
            .arg(path)
            .args([
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname) %(objecttype) %(objectsize)",
            ])
            .env("GIT_OBJECT_DIRECTORY", q);
        let q_sizes = capture(
            all,
            None,
            60,
            cfg.max_objects.saturating_mul(100).max(65536),
        )?;
        check_object_batch(cfg, &q_sizes)?;
    }
    let mut cmd = command(cfg);
    cmd.arg("--git-dir").arg(path).args([
        "rev-list",
        "--objects",
        "--no-object-names",
        "--stdin",
        "--not",
        "--all",
    ]);
    if let Some(q) = quarantine {
        cmd.env("GIT_OBJECT_DIRECTORY", q)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", path.join("objects"));
    }
    let input = updates
        .iter()
        .filter(|u| !u.new.bytes().all(|b| b == b'0'))
        .map(|u| format!("{}\n", u.new))
        .collect::<String>();
    if input.is_empty() {
        return Ok(());
    }
    let out = capture(
        cmd,
        Some(input.as_bytes()),
        60,
        cfg.max_objects.saturating_mul(65),
    )?;
    ensure!(
        out.split(|b| *b == b'\n').filter(|s| !s.is_empty()).count() <= cfg.max_objects,
        "too many objects"
    );
    let mut cmd = command(cfg);
    cmd.arg("--git-dir")
        .arg(path)
        .arg("cat-file")
        .arg("--batch-check=%(objectname) %(objecttype) %(objectsize)");
    if let Some(q) = quarantine {
        cmd.env("GIT_OBJECT_DIRECTORY", q)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", path.join("objects"));
    }
    let sizes = capture(cmd, Some(&out), 60, cfg.max_objects.saturating_mul(100))?;
    check_object_batch(cfg, &sizes)?;
    Ok(())
}
pub fn require_no_lfs(cfg: &Config, path: &Path) -> Result<()> {
    // Fresh imports have no pre-existing objects. Check the whole store,
    // including any extra objects supplied alongside the advertised refs.
    let mut cmd = command(cfg);
    cmd.arg("--git-dir").arg(path).args([
        "cat-file",
        "--batch-all-objects",
        "--batch-check=%(objectname) %(objecttype) %(objectsize)",
    ]);
    let sizes = capture(cmd, None, 60, cfg.max_objects.saturating_mul(100))?;
    ensure!(
        std::str::from_utf8(&sizes)?.lines().count() <= cfg.max_objects,
        "import object limit"
    );
    let mut small = Vec::new();
    for line in std::str::from_utf8(&sizes)?.lines() {
        let f: Vec<_> = line.split(' ').collect();
        ensure!(f.len() == 3, "invalid object");
        let size: u64 = f[2].parse()?;
        if f[1] == "blob" {
            ensure!(size <= cfg.max_blob_bytes, "import blob exceeds limit");
            if size <= 1024 {
                small.push(f[0]);
            }
        }
    }
    for chunk in small.chunks(256) {
        let input = chunk
            .iter()
            .map(|oid| format!("{oid}\n"))
            .collect::<String>();
        let mut cmd = command(cfg);
        cmd.arg("--git-dir").arg(path).args(["cat-file", "--batch"]);
        let blobs = capture(cmd, Some(input.as_bytes()), 60, 512 << 10)?;
        let mut remaining = blobs.as_slice();
        for _ in chunk {
            let boundary = remaining
                .iter()
                .position(|b| *b == b'\n')
                .context("invalid object response")?;
            let header = std::str::from_utf8(&remaining[..boundary])?;
            let fields: Vec<_> = header.split(' ').collect();
            ensure!(
                fields.len() == 3 && fields[1] == "blob",
                "invalid object response"
            );
            let bytes = fields[2].parse::<usize>()?;
            remaining = &remaining[boundary + 1..];
            ensure!(
                bytes <= 1024 && remaining.len() > bytes,
                "invalid object response"
            );
            if remaining[..bytes].starts_with(b"version https://git-lfs.github.com/spec/v1\n") {
                bail!("LFS pointer requires an explicit external-data decision");
            }
            remaining = &remaining[bytes + 1..];
        }
        ensure!(remaining.is_empty(), "invalid object response");
    }
    Ok(())
}
