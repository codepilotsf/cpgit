use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub data_root: PathBuf,
    pub runtime_root: PathBuf,
    pub git: PathBuf,
    pub executable: PathBuf,
    pub hooks: PathBuf,
    pub daemon_uid: u32,
    pub git_uid: u32,
    pub lookup_uid: u32,
    pub git_gid: Option<u32>,
    pub lookup_gid: Option<u32>,
    pub web_uid: Option<u32>,
    pub web_gid: Option<u32>,
    pub web_mail_file: Option<PathBuf>,
    pub fetch_socket: Option<PathBuf>,
    pub public_ssh_host: String,
    pub public_ssh_port: u16,
    pub development: bool,
    pub storage_boundary_confirmed: bool,
    pub volume_id: Option<String>,
    pub default_repository_bytes: u64,
    pub max_blob_bytes: u64,
    pub max_receive_pack_bytes: u64,
    pub max_receives: usize,
    pub max_uploads: usize,
    pub git_pack_threads: usize,
    pub git_pack_window_memory_bytes: u64,
    pub git_delta_cache_bytes: u64,
    pub git_delta_base_cache_bytes: u64,
    pub git_big_file_threshold_bytes: u64,
    pub minimum_free_bytes: u64,
    pub minimum_free_percent: u64,
    pub minimum_free_inodes: u64,
    pub receive_timeout_seconds: u64,
    pub git_idle_seconds: u32,
    pub max_refs: usize,
    pub max_objects: usize,
    pub export_expiry_seconds: i64,
    #[serde(skip)]
    pub job_deadline: Option<std::time::Instant>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            data_root: "/var/lib/gitsvc".into(),
            runtime_root: "/run/gitsvc".into(),
            git: "/usr/bin/git".into(),
            executable: "/usr/local/bin/gitsvc".into(),
            hooks: "/usr/local/libexec/gitsvc/hooks".into(),
            daemon_uid: 0,
            git_uid: 0,
            lookup_uid: 0,
            git_gid: None,
            lookup_gid: None,
            web_uid: None,
            web_gid: None,
            web_mail_file: None,
            fetch_socket: None,
            public_ssh_host: "git.example.com".into(),
            public_ssh_port: 22,
            development: false,
            storage_boundary_confirmed: false,
            volume_id: None,
            default_repository_bytes: 5 << 30,
            max_blob_bytes: 100 << 20,
            max_receive_pack_bytes: 512 << 20,
            max_receives: 1,
            max_uploads: 4,
            git_pack_threads: 1,
            git_pack_window_memory_bytes: 32 << 20,
            git_delta_cache_bytes: 16 << 20,
            git_delta_base_cache_bytes: 16 << 20,
            git_big_file_threshold_bytes: 16 << 20,
            minimum_free_bytes: 5 << 30,
            minimum_free_percent: 15,
            minimum_free_inodes: 1024,
            receive_timeout_seconds: 900,
            git_idle_seconds: 45,
            max_refs: 10000,
            max_objects: 200000,
            export_expiry_seconds: 86400,
            job_deadline: None,
        }
    }
}
impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let value: Self = toml::from_str(&fs::read_to_string(path).context("read configuration")?)
            .map_err(|_| anyhow::anyhow!("invalid configuration; check TOML names and types"))?;
        value.validate()?;
        if !value.development {
            let meta = fs::symlink_metadata(path)?;
            ensure!(
                meta.is_file()
                    && !meta.file_type().is_symlink()
                    && meta.mode() & 0o022 == 0
                    && meta.uid() != value.git_uid
                    && meta.uid() != value.lookup_uid
                    && Some(meta.uid()) != value.web_uid,
                "unsafe configuration ownership"
            );
        }
        Ok(value)
    }
    pub fn validate(&self) -> Result<()> {
        if let Some(path) = &self.fetch_socket {
            ensure!(
                path.is_absolute()
                    && !path
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                "invalid fetch socket path"
            );
        }
        ensure!(
            self.web_uid.is_some() == self.web_gid.is_some(),
            "web UID and group must be configured together"
        );
        if let Some(uid) = self.web_uid {
            ensure!(
                self.development
                    || (uid != 0
                        && ![self.daemon_uid, self.git_uid, self.lookup_uid].contains(&uid)),
                "web identity must be distinct and unprivileged"
            );
            ensure!(
                self.development
                    || (self.web_gid != Some(0)
                        && self.web_gid != self.git_gid
                        && self.web_gid != self.lookup_gid),
                "web group must be separate from Git and lookup groups"
            );
            ensure!(
                self.web_mail_file.as_ref().is_some_and(|p| p.is_absolute()),
                "web login requires a private mail configuration"
            );
        }
        for path in [
            &self.data_root,
            &self.runtime_root,
            &self.git,
            &self.executable,
            &self.hooks,
        ] {
            ensure!(
                path.is_absolute()
                    && !path
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                "paths must be absolute without traversal"
            );
        }
        ensure!(
            self.git.is_file() && self.executable.is_file(),
            "missing Git or service executable"
        );
        ensure!(
            self.minimum_free_percent < 100
                && self.max_receives > 0
                && self.max_uploads > 0
                && self.git_pack_threads > 0
                && self.git_pack_threads <= 16
                && self.git_pack_window_memory_bytes > 0
                && self.git_delta_cache_bytes > 0
                && self.git_delta_base_cache_bytes > 0
                && self.git_big_file_threshold_bytes > 0
                && self.max_blob_bytes > 0
                && self.max_receive_pack_bytes > 0
                && self.receive_timeout_seconds > 0
                && self.git_idle_seconds > 0
                && self.default_repository_bytes > 0
                && self.max_refs > 0
                && self.max_refs <= 10000
                && self.max_objects > 0
                && self.max_objects <= 1000000
                && self.export_expiry_seconds > 0,
            "invalid limits"
        );
        ensure!(
            self.public_ssh_host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                && !self.public_ssh_host.is_empty()
                && self.public_ssh_port > 0,
            "invalid public SSH endpoint"
        );
        if !self.development {
            ensure!(
                self.volume_id.as_deref().is_some_and(crate::valid_id),
                "production requires a configured persistent-volume identity"
            );
            ensure!(
                self.daemon_uid != 0 && self.git_uid != 0 && self.lookup_uid != 0,
                "production processes must be unprivileged"
            );
            ensure!(
                self.git_uid != self.daemon_uid
                    && self.lookup_uid != self.git_uid
                    && self.lookup_uid != self.daemon_uid,
                "production requires separate daemon, Git, and lookup identities"
            );
            ensure!(
                self.git_gid.is_some()
                    && self.lookup_gid.is_some()
                    && self.git_gid != self.lookup_gid
                    && self.storage_boundary_confirmed,
                "production requires a Git group and confirmed hard storage boundary"
            );
            for path in [&self.git, &self.executable] {
                for ancestor in path.ancestors().take_while(|p| p.parent().is_some()) {
                    let meta = fs::symlink_metadata(ancestor)?;
                    ensure!(
                        !meta.file_type().is_symlink()
                            && meta.mode() & 0o022 == 0
                            && meta.uid() != self.git_uid
                            && meta.uid() != self.lookup_uid
                            && Some(meta.uid()) != self.web_uid,
                        "unsafe executable path ownership"
                    );
                }
            }
        }
        Ok(())
    }
    pub fn socket(&self, name: &str) -> PathBuf {
        self.runtime_root.join(format!("{name}.sock"))
    }
    pub fn repo(&self, id: &str) -> Result<PathBuf> {
        ensure!(crate::valid_id(id), "invalid repository ID");
        Ok(self
            .data_root
            .join("repos")
            .join(&id[..2])
            .join(format!("{id}.git")))
    }
    pub fn prepare(&self) -> Result<()> {
        ensure!(
            self.development || unsafe { libc::geteuid() } == self.daemon_uid,
            "run daemon and offline administration as the configured daemon identity"
        );
        self.verify_volume()?;
        secure_dir(&self.data_root, 0o750)?;
        secure_dir(&self.runtime_root, 0o711)?;
        fs::set_permissions(&self.data_root, fs::Permissions::from_mode(0o750))?;
        fs::set_permissions(&self.runtime_root, fs::Permissions::from_mode(0o711))?;
        for (dir, mode) in [
            ("control", 0o700),
            ("repos", 0o750),
            ("staging", 0o700),
            ("exports", 0o700),
            ("uploads", 0o700),
            ("locks", 0o750),
            ("empty-template", 0o700),
        ] {
            secure_dir(&self.data_root.join(dir), mode)?;
        }
        if let Some(gid) = self.git_gid {
            for path in [
                &self.data_root,
                &self.runtime_root,
                &self.data_root.join("repos"),
                &self.data_root.join("locks"),
            ] {
                group(path, gid)?;
            }
        }
        Ok(())
    }
    pub fn verify_volume(&self) -> Result<()> {
        if let Some(expected) = &self.volume_id {
            let path = self.data_root.join(".volume-id");
            let meta = fs::symlink_metadata(&path)?;
            ensure!(
                meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 37,
                "persistent-volume identity unavailable"
            );
            ensure!(
                fs::read_to_string(path)?.trim() == expected,
                "persistent-volume identity mismatch"
            );
        }
        Ok(())
    }
    pub fn ownership_lock(&self) -> Result<File> {
        let file = nofollow(&self.data_root.join("control/owner.lock"), false)?;
        fs2::FileExt::try_lock_exclusive(&file)
            .context("daemon or offline operator already owns the service")?;
        Ok(file)
    }
}
pub fn nofollow(path: &Path, exclusive: bool) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    if exclusive {
        opts.create_new(true);
    } else {
        opts.create(true);
    }
    let file = opts.open(path)?;
    ensure!(file.metadata()?.is_file(), "expected regular file");
    Ok(file)
}
pub fn secure_dir(path: &Path, mode: u32) -> Result<()> {
    if !path.exists() {
        fs::create_dir_all(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir()
            && !meta.file_type().is_symlink()
            && meta.uid() == unsafe { libc::geteuid() }
            && meta.mode() & 0o022 == 0,
        "unsafe directory ownership or mode: {}",
        path.display()
    );
    // Every ancestor must be a real directory. Symlinked mount aliases are not supported.
    for ancestor in path.ancestors() {
        ensure!(
            !fs::symlink_metadata(ancestor)?.file_type().is_symlink(),
            "symlink ancestor"
        );
    }
    Ok(())
}
pub fn group(path: &Path, gid: u32) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    ensure!(
        !fs::symlink_metadata(path)?.file_type().is_symlink(),
        "cannot change symlink group"
    );
    let path = CString::new(path.as_os_str().as_bytes())?;
    ensure!(
        unsafe { libc::lchown(path.as_ptr(), u32::MAX, gid) } == 0,
        "cannot set Git group"
    );
    Ok(())
}
