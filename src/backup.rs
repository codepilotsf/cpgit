//! Offline, streaming full-instance recovery archives. No scheduler or remote store.
use crate::{config::Config, git, store};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"CPGBACK1";
const MAX_MANIFEST: u64 = 64 << 20;
const SCHEMA: i64 = store::SCHEMA_VERSION;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub paths: Vec<Source>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    pub purpose: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub service_version: String,
    pub schema: i64,
    pub created_at: i64,
    pub data_root: PathBuf,
    pub configuration: PathBuf,
    pub sources: Vec<Source>,
    pub entries: Vec<Entry>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub directory: bool,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub bytes: u64,
    pub sha256: String,
}
fn input(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "expected a single-link regular file"
    );
    Ok(file)
}
fn absolute(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute()
            && path
                .components()
                .all(|c| matches!(c, Component::RootDir | Component::Normal(_))),
        "path must be absolute without traversal"
    );
    for ancestor in path.ancestors() {
        if let Ok(meta) = fs::symlink_metadata(ancestor) {
            ensure!(!meta.file_type().is_symlink(), "symlink ancestor refused");
        }
    }
    Ok(())
}
fn hash(reader: &mut impl Read, mut bytes: u64) -> Result<String> {
    let mut digest = Sha256::new();
    let mut buf = [0; 65536];
    while bytes > 0 {
        let limit = (bytes.min(buf.len() as u64)) as usize;
        reader.read_exact(&mut buf[..limit])?;
        digest.update(&buf[..limit]);
        bytes -= limit as u64;
    }
    Ok(hex::encode(digest.finalize()))
}
fn database(path: &Path) -> Result<Connection> {
    let _file = input(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(check == "ok", "database integrity check failed");
    let broken: i64 = db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
        r.get(0)
    })?;
    ensure!(broken == 0, "database foreign-key check failed");
    let version: i64 = db.query_row("SELECT max(version) FROM schema_migrations", [], |r| {
        r.get(0)
    })?;
    ensure!(
        version == SCHEMA,
        "backup requires current schema; upgrade separately first"
    );
    Ok(db)
}
fn collect(path: &Path, name: &str, files: &mut Vec<(Entry, PathBuf)>, data: bool) -> Result<()> {
    // SQLite is represented only by VACUUM INTO's coherent snapshot, never raw WAL files.
    if data
        && matches!(
            name,
            "data/control/service.sqlite3"
                | "data/control/service.sqlite3-wal"
                | "data/control/service.sqlite3-shm"
                | "data/control/owner.lock"
        )
    {
        return Ok(());
    }
    ensure!(files.len() < 1_000_000, "backup file-count limit exceeded");
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir() || (meta.is_file() && meta.nlink() == 1),
        "links and special files are unsupported; inspect backup inventory"
    );
    let directory = meta.is_dir();
    files.push((
        Entry {
            path: name.into(),
            directory,
            mode: meta.mode() & 0o7777,
            uid: meta.uid(),
            gid: meta.gid(),
            bytes: if directory { 0 } else { meta.len() },
            sha256: if directory {
                String::new()
            } else {
                hash(&mut input(path)?, meta.len())?
            },
        },
        path.into(),
    ));
    if directory {
        let mut children = fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
        children.sort_by_key(|e| e.file_name());
        for child in children {
            let filename = child
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("backup requires UTF-8 filesystem names"))?;
            collect(&child.path(), &format!("{name}/{filename}"), files, data)?;
        }
    }
    Ok(())
}
fn publish(from: &Path, to: &Path) -> Result<()> {
    use std::ffi::CString;
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to_c = CString::new(to.as_os_str().as_bytes())?;
    ensure!(
        unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to_c.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } == 0,
        "destination exists or atomic publication failed"
    );
    File::open(to.parent().context("destination needs a parent")?)?.sync_all()?;
    Ok(())
}
fn absent(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "destination must not exist (including empty directories and symlinks)"
    );
    Ok(())
}

pub fn create(
    cfg: &Config,
    configuration: &Path,
    inventory: &Path,
    output: &Path,
) -> Result<Value> {
    absolute(output)?;
    absolute(configuration)?;
    absolute(&cfg.data_root)?;
    absent(output)?;
    ensure!(
        !output.starts_with(&cfg.data_root),
        "write backups outside the data tree"
    );
    // Root may read host keys and preserve multiple owners; ordinary operators
    // must have read access to every declared source. Neither changes identities.
    let _owner = cfg.ownership_lock()?;
    cfg.verify_volume()?;
    let db = database(&cfg.data_root.join("control/service.sqlite3"))?;
    let merging: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pull_receipts WHERE response IS NULL)",
        [],
        |r| r.get(0),
    )?;
    ensure!(!merging, "reconcile unfinished pull merges before backup");
    let pending: i64 = db.query_row(
        "SELECT count(*) FROM operations WHERE status IN('pending','running')",
        [],
        |r| r.get(0),
    )?;
    let sessions: i64 = db.query_row(
        "SELECT count(*) FROM sessions WHERE ended_at IS NULL",
        [],
        |r| r.get(0),
    )?;
    ensure!(
        pending == 0 && sessions == 0,
        "drain operations and reconcile interrupted sessions before backup"
    );
    let failed_purge: i64 = db.query_row(
        "SELECT count(*) FROM operations WHERE kind='purge' AND status='failed'",
        [],
        |r| r.get(0),
    )?;
    ensure!(
        failed_purge == 0,
        "resolve failed purge intents before backup; partially removed repositories cannot pass recovery validation"
    );
    let mut inventory: Inventory = serde_json::from_reader(input(inventory)?)?;
    ensure!(
        inventory.paths.iter().any(|s| s.purpose == "ssh-host-key"),
        "inventory must explicitly identify SSH host keys"
    );
    inventory.paths.push(Source {
        path: configuration.into(),
        purpose: "service-configuration".into(),
    });
    if let Some(mail) = &cfg.web_mail_file {
        inventory.paths.push(Source {
            path: mail.clone(),
            purpose: "smtp-secret".into(),
        });
    }
    let mut roots = BTreeSet::new();
    for source in &inventory.paths {
        absolute(&source.path)?;
        ensure!(
            source.path != Path::new("/") && !output.starts_with(&source.path),
            "inventory must not contain the output or filesystem root"
        );
        if !source.path.starts_with(&cfg.data_root) {
            roots.insert(source.path.clone());
        }
        if source.purpose == "ssh-host-key" {
            let key = fs::read_to_string(&source.path)
                .context("host-key entry must name a private key file")?;
            ensure!(
                key.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----")
                    && fs::metadata(&source.path)?.mode() & 0o077 == 0,
                "host key must be a private mode-0600 OpenSSH key"
            );
        }
    }
    let roots: Vec<_> = roots
        .iter()
        .filter(|p| !roots.iter().any(|q| *p != q && p.starts_with(q)))
        .cloned()
        .collect();
    let parent = output.parent().context("missing output directory")?;
    absolute(parent)?;
    let snapshot = parent.join(format!(".cpgit-snapshot-{}", crate::id()));
    // SQLite's VACUUM INTO includes committed WAL transactions and produces one
    // consistent database. The ownership lock + stopped workers freezes Git too.
    db.execute(
        "VACUUM INTO ?",
        [snapshot.to_str().context("non-UTF-8 output")?],
    )?;
    fs::set_permissions(&snapshot, fs::Permissions::from_mode(0o600))?;
    let result = (|| -> Result<Value> {
        let mut files = Vec::new();
        collect(&cfg.data_root, "data", &mut files, true)?;
        for root in roots {
            let name = format!(
                "system/{}",
                root.strip_prefix("/")?
                    .to_str()
                    .context("non-UTF-8 source")?
            );
            collect(&root, &name, &mut files, false)?;
        }
        collect(&snapshot, "data/control/service.sqlite3", &mut files, false)?;
        // VACUUM's temporary snapshot belongs to the invoking operator, but the
        // recovered policy database must belong to the original daemon.
        let original = fs::metadata(cfg.data_root.join("control/service.sqlite3"))?;
        let last = &mut files.last_mut().unwrap().0;
        last.uid = original.uid();
        last.gid = original.gid();
        files.sort_by(|a, b| a.0.path.cmp(&b.0.path));
        let manifest = Manifest {
            version: 1,
            service_version: env!("CARGO_PKG_VERSION").into(),
            schema: SCHEMA,
            created_at: crate::now(),
            data_root: cfg.data_root.clone(),
            configuration: configuration.into(),
            sources: inventory.paths,
            entries: files.iter().map(|(e, _)| e.clone()).collect(),
        };
        let encoded = serde_json::to_vec(&manifest)?;
        ensure!(encoded.len() as u64 <= MAX_MANIFEST, "manifest too large");
        let partial = parent.join(format!(".cpgit-backup-{}.partial", crate::id()));
        let mut archive = crate::config::nofollow(&partial, true)?;
        archive.write_all(MAGIC)?;
        archive.write_all(&(encoded.len() as u64).to_be_bytes())?;
        archive.write_all(&Sha256::digest(&encoded))?;
        archive.write_all(&encoded)?;
        for (entry, source) in &files {
            if !entry.directory {
                let copied = std::io::copy(&mut input(source)?, &mut archive)?;
                ensure!(
                    copied == entry.bytes,
                    "source changed during maintenance window"
                );
            }
        }
        archive.sync_all()?;
        verify(&partial)?;
        publish(&partial, output)?;
        Ok(
            json!({"status":"completed","archive":output,"created_at":manifest.created_at,"entries":manifest.entries.len(),"sha256":crate::jobs::hash_file(output)?.0}),
        )
    })();
    // Only the uniquely named temporary SQLite snapshot is removed; incomplete
    // archives are retained privately for diagnosis and never reported complete.
    fs::remove_file(&snapshot)?;
    result
}
fn inspect(file: &mut File) -> Result<(Manifest, u64)> {
    file.seek(SeekFrom::Start(0))?;
    let mut magic = [0; 8];
    file.read_exact(&mut magic)?;
    ensure!(&magic == MAGIC, "unsupported backup format");
    let mut length = [0; 8];
    file.read_exact(&mut length)?;
    let length = u64::from_be_bytes(length);
    ensure!(
        length > 0 && length <= MAX_MANIFEST,
        "invalid manifest length"
    );
    let mut checksum = [0; 32];
    file.read_exact(&mut checksum)?;
    let mut encoded = vec![0; length as usize];
    file.read_exact(&mut encoded)?;
    ensure!(
        Sha256::digest(&encoded)[..] == checksum,
        "manifest checksum mismatch"
    );
    let manifest: Manifest = serde_json::from_slice(&encoded)?;
    ensure!(
        manifest.version == 1
            && manifest.schema == SCHEMA
            && manifest.service_version == env!("CARGO_PKG_VERSION"),
        "incompatible backup/service/schema version"
    );
    let start = file.stream_position()?;
    let mut seen = BTreeSet::new();
    let mut files = BTreeSet::new();
    for entry in &manifest.entries {
        let path = Path::new(&entry.path);
        ensure!(
            matches!(path.components().next(), Some(Component::Normal(s)) if s == "data" || s == "system")
                && path.components().all(|c| matches!(c, Component::Normal(_)))
                && entry
                    .path
                    .split('/')
                    .all(|s| !s.is_empty() && s != "." && s != "..")
                && seen.insert(entry.path.clone()),
            "unsafe or duplicate archive path"
        );
        ensure!(
            entry.mode & !0o7777 == 0 && entry.mode & 0o7000 == 0
                || (entry.directory && entry.mode & !0o2777 == 0),
            "unsafe archive mode"
        );
        if !entry.directory {
            files.insert(path.to_owned());
        }
        if entry.directory {
            ensure!(
                entry.bytes == 0 && entry.sha256.is_empty(),
                "invalid directory entry"
            );
        } else {
            ensure!(
                entry.sha256 == hash(file, entry.bytes)?,
                "file checksum mismatch: {}",
                entry.path
            );
        }
    }
    for path in &seen {
        ensure!(
            !Path::new(path)
                .ancestors()
                .skip(1)
                .any(|p| files.contains(p)),
            "file used as archive directory"
        );
    }
    ensure!(
        seen.contains("data/control/service.sqlite3") && seen.contains("data"),
        "incomplete recovery archive"
    );
    ensure!(
        file.stream_position()? == file.metadata()?.len(),
        "unexpected trailing archive data"
    );
    Ok((manifest, start))
}
pub fn verify(archive: &Path) -> Result<Manifest> {
    let mut file = input(archive)?;
    ensure!(
        file.metadata()?.mode() & 0o077 == 0,
        "backup archive must be private (mode 0600)"
    );
    Ok(inspect(&mut file)?.0)
}

pub fn restore(archive: &Path, destination: &Path) -> Result<Value> {
    absolute(destination)?;
    absent(destination)?;
    let mut file = input(archive)?;
    ensure!(
        file.metadata()?.mode() & 0o077 == 0,
        "backup archive must be private (mode 0600)"
    );
    // Complete integrity/compatibility/path validation before writing anything.
    let (manifest, start) = inspect(&mut file)?;
    let root = unsafe { libc::geteuid() } == 0;
    ensure!(
        root || manifest
            .entries
            .iter()
            .all(|e| e.uid == unsafe { libc::geteuid() } && e.gid == unsafe { libc::getegid() }),
        "restore as root to preserve the recorded OS identities"
    );
    let parent = destination.parent().context("missing destination parent")?;
    ensure!(parent.is_dir(), "destination parent must exist");
    let stage = parent.join(format!(".cpgit-restore-{}", crate::id()));
    fs::create_dir(&stage)?;
    fs::set_permissions(&stage, fs::Permissions::from_mode(0o700))?;
    file.seek(SeekFrom::Start(start))?;
    for entry in &manifest.entries {
        let path = stage.join(&entry.path);
        fs::create_dir_all(path.parent().unwrap())?;
        if entry.directory {
            fs::create_dir_all(&path)?;
        } else {
            let mut out = crate::config::nofollow(&path, true)?;
            let copied = std::io::copy(&mut (&mut file).take(entry.bytes), &mut out)?;
            ensure!(copied == entry.bytes, "truncated restore input");
            out.sync_all()?;
            ensure!(
                crate::jobs::hash_file(&path)?.0 == entry.sha256,
                "archive changed during restore"
            );
        }
    }
    let data = stage.join("data");
    let db_path = data.join("control/service.sqlite3");
    drop(database(&db_path)?);
    let db = Connection::open(&db_path)?;
    db.execute_batch("PRAGMA journal_mode=DELETE; BEGIN IMMEDIATE; UPDATE web_sessions SET revoked_at=COALESCE(revoked_at,unixepoch()); UPDATE web_challenges SET attempts=5;")?;
    store::audit(
        &db,
        "offline-operator",
        "instance.restore",
        "service",
        "completed",
        &crate::id(),
        json!({"backup_created_at":manifest.created_at,"browser_sessions_revoked":true}),
    )?;
    db.execute_batch("COMMIT; PRAGMA wal_checkpoint(TRUNCATE);")?;
    drop(db);
    let mut cfg = Config {
        data_root: data.clone(),
        development: true,
        minimum_free_bytes: 0,
        minimum_free_percent: 0,
        minimum_free_inodes: 0,
        ..Config::default()
    };
    // Recovery validates native objects before publication, without executing any
    // backed-up hook or installing system files. Only the operator starts access.
    cfg.hooks = stage.join("disabled-hooks");
    let db = database(&db_path)?;
    let mut stmt =
        db.prepare("SELECT id FROM repositories WHERE state IN('active','archived','deleted')")?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for id in ids {
        let repo = store::repository(&db, &id)?.context("missing restored repository")?;
        let path = git::verify_identity(&cfg, &repo)?;
        git::run(&cfg, &path, &["fsck", "--full", "--strict"])?;
    }
    // Modes and numeric ownership are applied only after staging is complete.
    for entry in manifest.entries.iter().rev() {
        let path = stage.join(&entry.path);
        if root {
            let c = std::ffi::CString::new(path.as_os_str().as_bytes())?;
            ensure!(
                unsafe { libc::lchown(c.as_ptr(), entry.uid, entry.gid) } == 0,
                "cannot restore ownership"
            );
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(entry.mode))?;
        File::open(&path)?.sync_all()?;
    }
    let mut receipt = crate::config::nofollow(&stage.join("recovery-manifest.json"), true)?;
    receipt.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
    receipt.sync_all()?;
    File::open(&stage)?.sync_all()?;
    publish(&stage, destination)?;
    Ok(
        json!({"status":"completed","destination":destination,"data_root":destination.join("data"),"system_files":destination.join("system"),"access":"stopped; review and install recovered configuration before starting"}),
    )
}
