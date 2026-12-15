use super::*;
use crate::config::Config;
use std::{os::unix::process::CommandExt, path::Path, process::Command};

fn command(cfg: &Config, path: &Path) -> Command {
    let mut cmd = git::command(cfg);
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
        .arg("--git-dir")
        .arg(path)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.quotePath=true",
            "-c",
            "core.fsync=reference",
            "-c",
            "core.pager=cat",
        ]);
    unsafe {
        cmd.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 512 << 20,
                rlim_max: 512 << 20,
            };
            if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd
}

pub struct Snapshot<'a> {
    pub cfg: &'a Config,
    pub path: &'a Path,
}

impl Snapshot<'_> {
    fn run(&self, args: &[&str], cap: usize) -> Result<String> {
        let mut cmd = command(self.cfg, self.path);
        cmd.args(args);
        let bytes = git::capture(cmd, None, 4, cap)?;
        Ok(String::from_utf8(bytes)?)
    }

    // One native read per authorized repository. A prefix match (e.g.
    // main/feature) is not the default branch. Never include author email.
    pub fn latest(&self, branch: &str) -> Result<Value> {
        let name = format!("refs/heads/{branch}");
        ensure!(git::valid_ref(&name), "invalid_input");
        let mut cmd = command(self.cfg, self.path);
        cmd.args([
            "for-each-ref",
            "--count=1",
            "--format=%(refname)%00%(objecttype)%00%(symref)%00%(committerdate:unix)%00%(authorname)%00%(subject)",
            &name,
        ]);
        let out = git::capture(cmd, None, 4, 32 << 10)?;
        let mut fields = out.split(|b| *b == 0);
        if fields.next() != Some(name.as_bytes()) {
            return Ok(Value::Null);
        }
        ensure!(
            fields.next() == Some(b"commit") && fields.next() == Some(b""),
            "unsafe branch"
        );
        let timestamp =
            std::str::from_utf8(fields.next().context("missing date")?)?.parse::<i64>()?;
        // Imported histories can have legacy encodings. Only the display
        // text may use replacement characters, never the branch or type.
        let author = String::from_utf8_lossy(fields.next().context("missing author")?)
            .chars()
            .take(160)
            .collect::<String>();
        let subject = String::from_utf8_lossy(fields.next().context("missing subject")?)
            .trim_end()
            .chars()
            .take(256)
            .collect::<String>();
        Ok(json!({"timestamp":timestamp,"author":author,"subject":subject}))
    }

    pub fn check_ref_count(&self) -> Result<()> {
        let refs = self.run(
            &["for-each-ref", "--format=x"],
            self.cfg.max_refs.saturating_mul(2),
        )?;
        ensure!(refs.lines().count() <= self.cfg.max_refs, "conflict");
        Ok(())
    }

    pub fn tip(&self, branch: &str) -> Result<Option<String>> {
        ensure!(
            branch.len() <= 200
                && !branch.starts_with('-')
                && !branch.chars().any(char::is_control)
                && branch != "HEAD"
                && git::valid_ref(&format!("refs/heads/{branch}")),
            "invalid_input"
        );
        let name = format!("refs/heads/{branch}");
        let output = self.run(
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(refname) %(objectname) %(objecttype) %(symref)",
                &name,
            ],
            2048,
        )?;
        let Some(suffix) = output.strip_prefix(&format!("{name} ")) else {
            return Ok(None);
        };
        let oid = suffix.strip_suffix(" commit \n").context("unsafe branch")?;
        ensure!(
            matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid object"
        );
        Ok(Some(oid.into()))
    }

    pub fn compare(&self, source: &str, target: &str, full: bool) -> Result<Value> {
        ensure!(source != target, "invalid_input");
        let h = self.tip(source)?;
        let t = self.tip(target)?;
        let mut result = json!({"source":source,"target":target,"head":h,"target_oid":t,"base":null,"status":"missing"});
        if let (Some(h), Some(t)) = (h, t) {
            let Ok(b) = self.run(&["merge-base", "--all", &t, &h], 1024) else {
                result["status"] = json!("base_unavailable");
                return Ok(result);
            };
            let b = b.trim();
            ensure!(
                b.bytes().all(|v| v.is_ascii_hexdigit()) && b.len() == h.len(),
                "conflict"
            );
            result["base"] = json!(b);
            result["status"] = json!(if b == h {
                "integrated"
            } else if b != t {
                "diverged"
            } else {
                "fast_forward"
            });
            if b != h {
                let tree = |oid: &str| {
                    self.run(&["rev-parse", "--verify", &format!("{oid}^{{tree}}")], 128)
                };
                if tree(b)? == tree(&h)? {
                    result["status"] = json!("empty");
                    return Ok(result);
                }
            }
            if full && b != h {
                self.details(&mut result, b, &h);
            }
        }
        Ok(result)
    }

    // Never treat a failed, oversized or non-UTF8 capture as an empty patch.
    pub fn details(&self, result: &mut Value, base: &str, head: &str) {
        let render = || -> Result<Value> {
            let diff = |mode| {
                self.run(
                    &[
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-color",
                        "--no-relative",
                        "--ignore-submodules=none",
                        "--submodule=short",
                        "--find-renames",
                        "-l200",
                        mode,
                        base,
                        head,
                        "--",
                    ],
                    128 << 10,
                )
            };
            let stats = diff("--numstat")?;
            let patch = diff("--patch")?;
            ensure!(!patch.is_empty() && !stats.is_empty(), "incomplete diff");
            let log = self.run(
                &[
                    "log",
                    "--no-show-signature",
                    "--format=%H %at %an %s",
                    "-51",
                    &format!("{base}..{head}"),
                    "--",
                ],
                32768,
            )?;
            let mut added = 0u64;
            let mut deleted = 0u64;
            for line in stats.lines() {
                let mut fields = line.split('\t');
                let a = fields.next().context("stat")?;
                let d = fields.next().context("stat")?;
                if a != "-" {
                    added += a.parse::<u64>()?;
                    deleted += d.parse::<u64>()?;
                }
            }
            Ok(
                json!({"patch":patch,"stats":stats,"additions":added,"deletions":deleted,"commits":log.lines().take(50).collect::<Vec<_>>(),"more_commits":log.lines().count()>50}),
            )
        };
        // Bound encoded bytes as well as native output. Leave room for a
        // conversation page, even after escape expansion in the JSON adapter.
        result["changes"] = render()
            .and_then(|changes| {
                ensure!(
                    serde_json::to_vec(&changes)?.len() <= 640 << 10,
                    "encoded patch too large"
                );
                Ok(changes)
            })
            .unwrap_or_else(|_| json!({"unavailable":true}));
    }

    pub fn update(
        &self,
        source: &str,
        target: &str,
        head: &str,
        old: &str,
        lock: &git::RepoLock,
    ) -> Result<()> {
        use std::os::fd::AsRawFd;
        let mut cmd = command(self.cfg, self.path);
        cmd.args(["update-ref", "--no-deref", "--stdin"]);
        // A daemon crash must not release the exclusive lock under the Git child.
        let fd = lock.0.as_raw_fd();
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let input = format!(
            "start\nverify refs/heads/{source} {head}\nupdate refs/heads/{target} {head} {old}\nprepare\ncommit\n"
        );
        git::capture(cmd, Some(input.as_bytes()), 3, 4096)?;
        Ok(())
    }
}
