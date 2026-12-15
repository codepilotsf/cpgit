//! One-connection native-Git worker. Runs as a fifth, isolated OS identity.
//!
//! A pinned CONNECT tunnel is the only HTTP proxy available to Git. Unlike DNS
//! pinning alone, it also confines dumb-HTTP alternates to the original origin.
use crate::{
    config::Config,
    git, id,
    jobs::{self, Manifest},
    now,
    url_import::source_url,
};
use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    pub root: PathBuf,
    pub git: PathBuf,
    pub askpass: PathBuf,
    pub daemon_uid: u32,
    pub worker_uid: u32,
    pub max_bytes: u64,
    pub timeout_seconds: u64,
    pub minimum_free_bytes: u64,
    pub minimum_free_percent: u64,
    pub minimum_free_inodes: u64,
    #[serde(default)]
    pub development: bool,
    #[serde(default)]
    pub development_ca: Option<PathBuf>,
}
impl WorkerConfig {
    fn load(path: &Path) -> Result<Self> {
        let cfg: Self = toml::from_str(&fs::read_to_string(path)?)?;
        ensure!(
            cfg.root.is_absolute()
                && cfg.git.is_absolute()
                && cfg.askpass.is_absolute()
                && cfg.max_bytes > 0
                && cfg.max_bytes <= i64::MAX as u64
                && cfg.minimum_free_percent < 100
                && (1..=900).contains(&cfg.timeout_seconds),
            "invalid fetch configuration"
        );
        ensure!(
            cfg.worker_uid == unsafe { libc::geteuid() },
            "incorrect fetch worker identity"
        );
        if !cfg.development {
            ensure!(
                cfg.worker_uid != 0
                    && cfg.worker_uid != cfg.daemon_uid
                    && cfg.development_ca.is_none(),
                "unsafe fetch identity/configuration"
            );
            for path in [path, &cfg.git, &cfg.askpass] {
                let meta = fs::metadata(path)?;
                ensure!(
                    meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.is_file(),
                    "unsafe fetch executable/configuration"
                );
            }
        }
        let root = fs::symlink_metadata(&cfg.root)?;
        ensure!(
            root.is_dir()
                && !root.file_type().is_symlink()
                && root.uid() == cfg.worker_uid
                && root.mode() & 0o077 == 0,
            "unsafe fetch root"
        );
        Ok(cfg)
    }
}
pub fn peer_uid(stream: &UnixStream) -> Result<u32> {
    let mut cred = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    ensure!(
        unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                cred.as_mut_ptr().cast(),
                &mut len,
            )
        } == 0
            && len as usize == std::mem::size_of::<libc::ucred>(),
        "missing fetch peer credentials"
    );
    Ok(unsafe { cred.assume_init() }.uid)
}

/// Conservative global-unicast policy. IPv6 is restricted to 2000::/3 with
/// special-purpose blocks removed; mapped IPv4 uses the same IPv4 checks.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let n = u32::from(ip);
            ![
                (0, 8),
                (0x0a000000, 8),
                (0x64400000, 10),
                (0x7f000000, 8),
                (0xa9fe0000, 16),
                (0xac100000, 12),
                (0xc0000000, 24),
                (0xc0000200, 24),
                (0xc0586300, 24),
                (0xc0a80000, 16),
                (0xc6120000, 15),
                (0xc6336400, 24),
                (0xcb007100, 24),
                (0xe0000000, 3),
            ]
            .iter()
            .any(|(base, bits)| n >> (32 - bits) == base >> (32 - bits))
        }
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let s = ip.segments();
            s[0]&0xe000==0x2000
                && !(s[0]==0x2001 && (s[1]<0x0200 || s[1]==0x0db8))
                && s[0]!=0x2002 // 6to4 can encapsulate a private IPv4 destination.
                && !(s[0]==0x3fff && s[1]<0x1000)
        }
    }
}
fn addresses(url: &url::Url, development: bool) -> Result<Vec<SocketAddr>> {
    let host = url
        .host_str()
        .context("invalid_source_url")?
        .trim_matches(['[', ']']);
    let addresses = (host, url.port_or_known_default().unwrap())
        .to_socket_addrs()
        .map_err(|_| anyhow::anyhow!("source_dns_failed"))?
        .collect::<Vec<_>>();
    ensure!(
        !addresses.is_empty()
            && addresses.len() <= 32
            && addresses
                .iter()
                .all(|a| public_ip(a.ip()) || (development && a.ip().is_loopback())),
        "source_address_blocked"
    );
    Ok(addresses)
}

struct Tunnel {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
impl Tunnel {
    fn start(authority: String, addresses: Vec<SocketAddr>, seconds: u64) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let end = stop.clone();
        let thread = std::thread::spawn(move || {
            let active = Arc::new(AtomicUsize::new(0));
            let deadline = Instant::now() + Duration::from_secs(seconds);
            while !end.load(Ordering::SeqCst) && Instant::now() < deadline {
                match listener.accept() {
                    Ok((client, _)) => {
                        if active.fetch_add(1, Ordering::SeqCst) >= 4 {
                            active.fetch_sub(1, Ordering::SeqCst);
                            continue;
                        }
                        let count = active.clone();
                        let expected = authority.clone();
                        let addresses = addresses.clone();
                        let stop = end.clone();
                        std::thread::spawn(move || {
                            let _ = tunnel(client, &expected, &addresses, &stop, deadline);
                            count.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            address,
            stop,
            thread: Some(thread),
        })
    }
}
fn tunnel(
    mut client: TcpStream,
    authority: &str,
    addresses: &[SocketAddr],
    stop: &AtomicBool,
    deadline: Instant,
) -> Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(5)))?;
    client.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut header = Vec::new();
    // Read one byte at a time only for the small CONNECT preamble so no TLS
    // bytes are lost in buffering. No ordinary HTTP or proxy authentication.
    while header.len() < 8192 && !header.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        client.read_exact(&mut byte)?;
        header.push(byte[0]);
    }
    let header = std::str::from_utf8(&header)?;
    ensure!(header.ends_with("\r\n\r\n"), "invalid CONNECT header");
    let line = header.lines().next().context("invalid CONNECT")?;
    ensure!(
        line == format!("CONNECT {authority} HTTP/1.1")
            || line == format!("CONNECT {authority} HTTP/1.0"),
        "source proxy origin mismatch"
    );
    let mut upstream = None;
    for address in addresses.iter().take(4) {
        if let Ok(stream) = TcpStream::connect_timeout(address, Duration::from_secs(3)) {
            upstream = Some(stream);
            break;
        }
    }
    let mut upstream = upstream.context("source connection failed")?;
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    client.set_nonblocking(true)?;
    upstream.set_nonblocking(true)?;
    // Bounded buffers and deadline; no helper threads can outlive the worker.
    let mut a = Vec::new();
    let mut b = Vec::new();
    let mut buf = [0; 16384];
    let mut client_eof = false;
    let mut upstream_eof = false;
    while !stop.load(Ordering::SeqCst) && Instant::now() < deadline {
        for (source, pending, eof) in [
            (&mut client, &mut a, &mut client_eof),
            (&mut upstream, &mut b, &mut upstream_eof),
        ] {
            if pending.len() < 65536 && !*eof {
                match source.read(&mut buf) {
                    Ok(0) => *eof = true,
                    Ok(n) => pending.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => *eof = true,
                }
            }
        }
        for (target, pending) in [(&mut upstream, &mut a), (&mut client, &mut b)] {
            if !pending.is_empty() {
                match target.write(pending) {
                    Ok(n) => {
                        pending.drain(..n);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => return Ok(()),
                }
            }
        }
        if (client_eof && a.is_empty()) || (upstream_eof && b.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

// Anonymous, sealed descriptor: no token in argv, environment, Git config or
// filesystem. Only the fixed askpass executable reads it; native stderr is discarded.
fn credential_fd(username: &str, token: &str) -> Result<File> {
    ensure!(
        username.len() <= 256
            && token.len() <= 8192
            && !username.chars().any(char::is_control)
            && !token.chars().any(char::is_control),
        "invalid credentials"
    );
    let fd = unsafe {
        libc::memfd_create(
            c"gitsvc-credential".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    ensure!(fd >= 0, "credential descriptor unavailable");
    let mut file = unsafe { File::from_raw_fd(fd) };
    writeln!(file, "{username}\n{token}")?;
    ensure!(
        unsafe {
            libc::fcntl(
                fd,
                libc::F_ADD_SEALS,
                libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL,
            )
        } == 0,
        "cannot seal credential descriptor"
    );
    Ok(file)
}
pub fn askpass() -> Result<()> {
    let mut data = [0; 8704];
    let n = unsafe { libc::pread(198, data.as_mut_ptr().cast(), data.len(), 0) };
    ensure!(n > 0, "missing credential descriptor");
    let text = std::str::from_utf8(&data[..n as usize])?;
    let (username, token) = text
        .trim_end_matches('\n')
        .split_once('\n')
        .context("invalid credentials")?;
    let prompt = std::env::args().nth(1).unwrap_or_default();
    if prompt.starts_with("Username") {
        println!("{username}");
    } else if prompt.starts_with("Password") {
        println!("{token}");
    } else {
        anyhow::bail!("unsupported credential prompt");
    }
    Ok(())
}

fn work(cfg: &WorkerConfig, body: &Value) -> Result<(Manifest, PathBuf)> {
    let repo = body["repository_id"]
        .as_str()
        .context("invalid repository")?;
    ensure!(crate::valid_id(repo), "invalid repository");
    let url = source_url(body["source_url"].as_str().context("invalid_source_url")?)?;
    let name = body["name"].as_str().context("invalid name")?;
    crate::label(name)?;
    let bytes = body["max_bytes"]
        .as_u64()
        .context("invalid size")?
        .min(cfg.max_bytes);
    ensure!(bytes > 0, "invalid size");
    let dir = cfg.root.join(repo);
    if !dir.exists() {
        fs::create_dir(&dir)?;
        File::open(&cfg.root)?.sync_all()?;
    }
    // The daemon holds its repository lock; the worker's independent flock also
    // survives a lost daemon connection and prevents purge racing orphaned Git.
    let result = dir.join("result.json");
    if result.exists() {
        let result: Value = serde_json::from_slice(&fs::read(&result)?)?;
        ensure!(result["url"] == url.as_str(), "source result mismatch");
        let m: Manifest = serde_json::from_value(result["manifest"].clone())?;
        let attempt = result["attempt"]
            .as_str()
            .context("invalid source attempt")?;
        ensure!(crate::valid_id(attempt), "invalid source attempt");
        let bundle = dir.join(attempt).join("bundle");
        ensure!(
            jobs::hash_file(&bundle)? == (m.bundle_sha256.clone(), m.bundle_bytes),
            "source checksum mismatch"
        );
        return Ok((m, bundle));
    }
    ensure!(body["replay_only"] != true, "credentials_required");
    let addresses = addresses(&url, cfg.development)?;
    let authority = format!(
        "{}:{}",
        url.host_str().unwrap(),
        url.port_or_known_default().unwrap()
    );
    let proxy = Tunnel::start(authority, addresses, cfg.timeout_seconds)?;
    ensure!(
        git::allocated(&dir)? < bytes.saturating_mul(3),
        "source resource limit"
    );
    let attempt = id();
    let work = dir.join(&attempt);
    fs::create_dir(&work)?;
    let bare = work.join("repository.git");
    let native = Config {
        data_root: cfg.root.clone(),
        git: cfg.git.clone(),
        hooks: "/dev/null".into(),
        minimum_free_bytes: cfg.minimum_free_bytes,
        minimum_free_percent: cfg.minimum_free_percent,
        minimum_free_inodes: cfg.minimum_free_inodes,
        receive_timeout_seconds: cfg.timeout_seconds,
        max_receive_pack_bytes: bytes,
        job_deadline: Some(Instant::now() + Duration::from_secs(cfg.timeout_seconds)),
        ..Config::default()
    };
    let username = body["username"].as_str().unwrap_or("git");
    let token = body["token"].as_str().unwrap_or("");
    let credential = credential_fd(username, token)?;
    let mut cmd = git::command(&native);
    for setting in [
        "protocol.https.allow=always".to_owned(),
        "credential.helper=".into(),
        "http.followRedirects=false".into(),
        "http.sslVerify=true".into(),
        "http.lowSpeedLimit=1024".into(),
        "http.lowSpeedTime=20".into(),
        "http.maxRequests=2".into(),
        format!("http.proxy=http://{}", proxy.address),
    ] {
        cmd.args(["-c", &setting]);
    }
    if let Some(ca) = &cfg.development_ca {
        cmd.arg("-c")
            .arg(format!("http.sslCAInfo={}", ca.display()));
    }
    cmd.env("GIT_ASKPASS", &cfg.askpass)
        .env("no_proxy", "")
        .env("GITSVC_WORK_ROOT", &dir)
        .env("GITSVC_WORK_BYTES", bytes.saturating_mul(3).to_string())
        .args([
            "clone",
            "--bare",
            "--no-local",
            "--no-hardlinks",
            "--no-recurse-submodules",
            "--template=",
        ])
        .arg(url.as_str())
        .arg(&bare);
    let fd = credential.as_raw_fd();
    unsafe {
        cmd.pre_exec(move || {
            if libc::dup2(fd, 198) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let limit = libc::rlimit {
                rlim_cur: bytes,
                rlim_max: bytes,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    git::capture(cmd, None, cfg.timeout_seconds, 65536)
        .map_err(|_| anyhow::anyhow!("source_fetch_failed"))?;
    drop(credential);
    drop(proxy);
    let refs = git::refs(&native, &bare)?;
    ensure!(
        refs.len() <= native.max_refs && refs.keys().all(|r| git::valid_ref(r)),
        "source ref limit"
    );
    git::run(&native, &bare, &["fsck", "--full", "--strict"])?;
    git::require_no_lfs(&native, &bare)?;
    let format = String::from_utf8(git::run(
        &native,
        &bare,
        &["rev-parse", "--show-object-format"],
    )?)?
    .trim()
    .to_owned();
    let branch = git::run(
        &native,
        &bare,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
    )
    .ok()
    .and_then(|v| String::from_utf8(v).ok())
    .map(|v| v.trim().to_owned())
    .filter(|b| refs.is_empty() || refs.contains_key(&format!("refs/heads/{b}")))
    .or_else(|| {
        refs.keys()
            .find_map(|r| r.strip_prefix("refs/heads/").map(str::to_owned))
    })
    .unwrap_or_else(|| "main".into());
    git::valid_branch(&native, &branch)?;
    let bundle = work.join("bundle");
    if refs.is_empty() {
        File::create(&bundle)?.sync_all()?;
    } else {
        let mut cmd = git::command(&native);
        cmd.env("GITSVC_WORK_ROOT", &dir)
            .env("GITSVC_WORK_BYTES", bytes.saturating_mul(3).to_string())
            .arg("--git-dir")
            .arg(&bare)
            .args(["bundle", "create", "--version=3"])
            .arg(&bundle)
            .args(["--branches", "--tags"]);
        git::capture(cmd, None, cfg.timeout_seconds, 65536)?;
    }
    let (bundle_sha256, bundle_bytes) = jobs::hash_file(&bundle)?;
    ensure!(
        bundle_bytes <= bytes && git::allocated(&dir)? <= bytes.saturating_mul(3),
        "source resource limit"
    );
    let manifest = Manifest {
        version: 1,
        repository_id: repo.into(),
        name: name.into(),
        object_format: format,
        default_branch: branch,
        refs,
        state: "active".into(),
        created_at: now(),
        bundle_sha256,
        bundle_bytes,
    };
    jobs::validate_manifest(&native, &manifest)?;
    let result_stage = work.join("result.json");
    let mut file = crate::config::nofollow(&result_stage, true)?;
    file.write_all(&serde_json::to_vec(
        &json!({"url":url.as_str(),"attempt":attempt,"manifest":manifest}),
    )?)?;
    file.sync_all()?;
    File::open(&bundle)?.sync_all()?;
    fs::rename(&result_stage, &result)?;
    File::open(&work)?.sync_all()?;
    File::open(&dir)?.sync_all()?;
    Ok((manifest, bundle))
}
fn serve_one(cfg: &WorkerConfig, mut stream: UnixStream) -> Result<()> {
    ensure!(peer_uid(&stream)? == cfg.daemon_uid, "forbidden fetch peer");
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut line = Vec::new();
    BufReader::new(stream.try_clone()?)
        .take(16384)
        .read_until(b'\n', &mut line)?;
    ensure!(line.last() == Some(&b'\n'), "invalid fetch request");
    let body: Value = serde_json::from_slice(&line)?;
    let repo = body["repository_id"]
        .as_str()
        .context("invalid repository")?;
    ensure!(crate::valid_id(repo), "invalid repository");
    let lockdir = cfg.root.join(".locks");
    fs::create_dir_all(&lockdir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .mode(0o600)
        .open(lockdir.join(repo))?;
    let outcome = (|| -> Result<Option<(Manifest, PathBuf)>> {
        lock.try_lock_exclusive().context("source busy")?;
        let tombstones = cfg.root.join(".tombstones");
        fs::create_dir_all(&tombstones)?;
        File::open(&cfg.root)?.sync_all()?;
        if body["action"] == "purge" {
            let tombstone = tombstones.join(repo);
            if !tombstone.exists() {
                crate::config::nofollow(&tombstone, true)?.sync_all()?;
                File::open(&tombstones)?.sync_all()?;
            }
            git::remove_owned_dir(&cfg.root, repo)?;
            return Ok(None);
        }
        ensure!(
            body["action"] == "fetch" && !tombstones.join(repo).exists(),
            "source tombstoned"
        );
        work(cfg, &body).map(Some)
    })();
    drop(body);
    match outcome {
        Ok(Some((manifest, path))) => {
            writeln!(stream, "{}", json!({"ok":true,"manifest":manifest}))?;
            let mut file = File::open(path)?;
            std::io::copy(&mut file, &mut stream)?;
        }
        Ok(None) => writeln!(stream, "{}", json!({"ok":true}))?,
        Err(error) => {
            let code = match error.to_string().as_str() {
                "credentials_required" => "credentials_required",
                "source_address_blocked" => "source_address_blocked",
                _ => "source_fetch_failed",
            };
            writeln!(stream, "{}", json!({"ok":false,"code":code}))?;
        }
    }
    Ok(())
}
pub fn serve(path: &Path, listen: Option<&Path>) -> Result<()> {
    let cfg = WorkerConfig::load(path)?;
    if let Some(path) = listen {
        ensure!(cfg.development, "development listener only");
        let listener = UnixListener::bind(path)?;
        for stream in listener.incoming() {
            let _ = serve_one(&cfg, stream?);
        }
        Ok(())
    } else {
        // StandardInput=socket supplies the accepted descriptor. Never load the
        // daemon configuration or acquire access to its policy/SMTP credentials.
        let fd = unsafe { libc::dup(0) };
        ensure!(fd >= 0, "missing accepted socket");
        let stream = unsafe { UnixStream::from_raw_fd(fd) };
        serve_one(&cfg, stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tunnel_blocks_other_origins_before_connecting() {
        let target = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        target.set_nonblocking(true).unwrap();
        let proxy = Tunnel::start(
            "allowed.example:443".into(),
            vec![target.local_addr().unwrap()],
            2,
        )
        .unwrap();
        let mut client = TcpStream::connect(proxy.address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .write_all(b"CONNECT internal.example:443 HTTP/1.1\r\n\r\n")
            .unwrap();
        let mut byte = [0];
        assert_eq!(client.read(&mut byte).unwrap(), 0);
        assert!(
            target
                .accept()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
        );
    }
    #[test]
    fn rejects_special_addresses() {
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "100.100.100.200",
            "127.0.0.1",
            "169.254.169.254",
            "172.31.0.1",
            "192.168.1.1",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "2001:db8::1",
            "2002:7f00:1::",
            "fc00::1",
            "fe80::1",
            "ff00::1",
            "3fff::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
    }
    #[test]
    fn permits_public_addresses() {
        for ip in [
            "1.1.1.1",
            "8.8.8.8",
            "140.82.113.3",
            "2606:4700::1111",
            "2a00:1450:4001::1",
        ] {
            assert!(public_ip(ip.parse().unwrap()), "{ip}");
        }
    }
    #[test]
    fn rejects_unsafe_urls() {
        for url in [
            "http://github.com/a/b",
            "ssh://git@github.com/a/b",
            "https://user@github.com/a/b",
            "https://github.com/a/b?token=secret",
            "https://github.com/a/b#fragment",
            "https://github.com/",
            "https://github.com\\@localhost/a",
            " https://github.com/a/b\n",
        ] {
            assert!(source_url(url).is_err(), "{url}");
        }
    }
}
