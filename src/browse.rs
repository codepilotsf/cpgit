//! Bounded read-only native Git queries. The web process never opens repositories.
use crate::{
    api::Reply,
    config::Config,
    git,
    policy::{Core, Shared},
    store, web_auth,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const TEXT_LIMIT: u64 = 128 << 10;
const QUERY_CAP: usize = 2 << 20;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    repository: String,
    #[serde(default)]
    branch: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    after: String,
    #[serde(default)]
    branches_after: String,
    #[serde(default)]
    commit_page: u32,
}
fn authorize(core: &Core, request: &Request) -> Result<(store::Repository, String)> {
    let actor = web_auth::caller(&core.db, &request.session)?;
    let repo = core.caller_access(&actor, &request.repository, false)?;
    ensure!(
        ["active", "archived"].contains(&repo.state.as_str())
            && repo.barrier.as_deref() != Some("all")
            && !store::purge_fence(&core.db, &repo.id)?,
        "not_found"
    );
    ensure!(!core.shutting_down, "service unavailable");
    core.cfg.verify_volume()?;
    Ok((repo, actor.user_id))
}
pub fn dispatch(shared: &Shared, peer: u32, body: &Value) -> Result<Reply> {
    static SLOTS: crate::admission::Slots = crate::admission::Slots::new(2);
    let request: Request =
        serde_json::from_value(body.clone()).map_err(|_| anyhow::anyhow!("invalid_input"))?;
    ensure!(
        crate::valid_id(&request.repository)
            && request.path.len() <= 1024
            && !request.path.contains('\0')
            && (request.path.is_empty()
                || request
                    .path
                    .split('/')
                    .all(|p| !p.is_empty() && p != "." && p != ".."))
            && request.commit_page <= 50
            && request.after.len() <= 1024
            && request.branches_after.len() <= 1024,
        "invalid_input"
    );
    let actor = {
        let core = shared.lock().unwrap();
        ensure!(core.cfg.web_uid == Some(peer), "forbidden");
        authorize(&core, &request)?.1
    };
    let _slot = SLOTS.wait(&actor, &request.repository)?;
    let (mut cfg, repo, path, _lock) = {
        let core = shared
            .lock()
            .map_err(|_| anyhow::anyhow!("service unavailable"))?;
        ensure!(core.cfg.web_uid == Some(peer), "forbidden");
        let (repo, _) = authorize(&core, &request)?;
        let lock = git::lock(&core.cfg, &repo.id, false)?;
        let path = git::verify_identity(&core.cfg, &repo)?;
        (core.cfg.clone(), repo, path, lock)
    };
    // Never hold the policy mutex while traversing untrusted Git objects. This
    // allows revocation, SSH hooks and management to proceed during a query.
    cfg.job_deadline = Some(Instant::now() + Duration::from_secs(5));
    let result = query(&cfg, &path, &repo, &request);
    let core = shared
        .lock()
        .map_err(|_| anyhow::anyhow!("service unavailable"))?;
    authorize(&core, &request)?; // Discard results if access changed during native Git.
    Ok(Reply(200, result?))
}
fn run(cfg: &Config, path: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>> {
    let mut cmd = git::command(cfg);
    cmd.arg("--no-replace-objects")
        .arg("--git-dir")
        .arg(path)
        .args(args);
    git::capture(cmd, None, 5, cap)
}
fn string(cfg: &Config, path: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(run(cfg, path, args, 4096)?)?
        .trim()
        .into())
}
fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn blob(cfg: &Config, path: &Path, object: &str) -> Result<Value> {
    ensure!(oid(object), "not_found");
    let size = string(cfg, path, &["cat-file", "-s", object])?.parse::<u64>()?;
    if size > TEXT_LIMIT {
        return Ok(json!({"kind":"large","bytes":size,"limit":TEXT_LIMIT}));
    }
    let bytes = run(
        cfg,
        path,
        &["cat-file", "blob", object],
        TEXT_LIMIT as usize,
    )?;
    if bytes.contains(&0) {
        return Ok(json!({"kind":"binary","bytes":size}));
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(json!({"kind":"binary","bytes":size}));
    };
    Ok(json!({"kind":"text","bytes":size,"text":text}))
}
fn query(cfg: &Config, path: &Path, repo: &store::Repository, request: &Request) -> Result<Value> {
    let branches = run(
        cfg,
        path,
        &[
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname:strip=2)",
            "refs/heads/",
        ],
        QUERY_CAP,
    )?;
    let branches = String::from_utf8(branches)?
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let selected = if request.branch.is_empty() {
        if branches.contains(&repo.default_branch) {
            repo.default_branch.as_str()
        } else {
            branches
                .first()
                .map(String::as_str)
                .unwrap_or(&repo.default_branch)
        }
    } else {
        request.branch.as_str()
    };
    ensure!(
        git::valid_ref(&format!("refs/heads/{selected}")),
        "invalid_input"
    );
    let mut branch_page: Vec<_> = branches
        .iter()
        .filter(|name| name.as_str() > request.branches_after.as_str())
        .take(101)
        .cloned()
        .collect();
    let next_branch = if branch_page.len() > 100 {
        branch_page.get(99).cloned()
    } else {
        None
    };
    branch_page.truncate(100);
    let mut result = json!({"branch":selected,"default_branch":repo.default_branch,"branches":branch_page,"branches_next_after":next_branch,"path":request.path,"empty":branches.is_empty(),"entries":[],"commits":[]});
    if branches.is_empty() {
        return Ok(result);
    }
    ensure!(branches.iter().any(|b| b == selected), "not_found");
    let tip = string(
        cfg,
        path,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{selected}^{{commit}}"),
        ],
    )?;
    ensure!(oid(&tip), "not_found");
    result["commit"] = json!(tip);
    let target = if request.path.is_empty() {
        format!("{tip}^{{tree}}")
    } else {
        format!("{tip}:{}", request.path)
    };
    let object = string(cfg, path, &["rev-parse", "--verify", &target])
        .map_err(|_| anyhow::anyhow!("not_found"))?;
    ensure!(oid(&object), "not_found");
    match string(cfg, path, &["cat-file", "-t", &object])?.as_str() {
        "blob" => {
            result["file"] = blob(cfg, path, &object)?;
        }
        "tree" => {
            let entries = run(cfg, path, &["ls-tree", "-z", &object], QUERY_CAP);
            match entries {
                Err(error) if error.to_string() == "Git analysis limit exceeded" => {
                    result["directory_limited"] = json!(true);
                }
                Err(error) => return Err(error),
                Ok(entries) => {
                    let mut rows = Vec::new();
                    let mut readme = None;
                    for entry in entries.split(|&b| b == 0).filter(|b| !b.is_empty()) {
                        let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
                            anyhow::bail!("invalid Git tree");
                        };
                        let meta = std::str::from_utf8(&entry[..tab])?
                            .split(' ')
                            .collect::<Vec<_>>();
                        ensure!(meta.len() == 3 && oid(meta[2]), "invalid Git tree");
                        let Ok(name) = std::str::from_utf8(&entry[tab + 1..]) else {
                            result["non_utf8_names"] = json!(true);
                            continue;
                        };
                        let target = if request.path.is_empty() {
                            name.into()
                        } else {
                            format!("{}/{name}", request.path)
                        };
                        if meta[1] == "blob"
                            && ["readme.md", "readme.markdown", "readme"]
                                .contains(&name.to_ascii_lowercase().as_str())
                            && readme.is_none()
                        {
                            readme = Some((name.to_owned(), meta[2].to_owned()));
                        }
                        rows.push(json!({"name":name,"path":target,"kind":if meta[0]=="120000" {"symlink"} else if meta[0]=="160000" {"submodule"} else {meta[1]}}));
                    }
                    rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
                    let mut page = rows
                        .into_iter()
                        .filter(|r| r["name"].as_str().unwrap_or("") > request.after.as_str())
                        .take(101)
                        .collect::<Vec<_>>();
                    result["next_after"] = if page.len() > 100 {
                        page[99]["name"].clone()
                    } else {
                        Value::Null
                    };
                    page.truncate(100);
                    result["entries"] = json!(page);
                    if let Some((name, oid)) = readme {
                        result["readme"] = blob(cfg, path, &oid)?;
                        result["readme"]["name"] = json!(name);
                    }
                }
            }
        }
        _ => {
            result["file"] = json!({"kind":"submodule"});
        }
    }
    let commits = run(
        cfg,
        path,
        &[
            "log",
            "--no-show-signature",
            "--format=%H%x00%an%x00%at%x00%s%x00",
            "--max-count=21",
            &format!("--skip={}", request.commit_page * 20),
            &tip,
            "--",
        ],
        256 << 10,
    )?;
    let fields = String::from_utf8_lossy(&commits);
    let mut fields = fields.split('\0');
    let mut rows = Vec::new();
    while let Some(commit) = fields.next() {
        let commit = commit.trim_start_matches('\n');
        if commit.is_empty() {
            break;
        }
        let author = fields.next().context("invalid commit")?;
        let timestamp = fields.next().context("invalid commit")?.parse::<i64>()?;
        let subject = fields.next().context("invalid commit")?;
        ensure!(oid(commit), "invalid commit");
        rows.push(json!({"id":commit,"author":author,"timestamp":timestamp,"subject":subject}));
    }
    result["commits_next_page"] = if rows.len() > 20 && request.commit_page < 50 {
        json!(request.commit_page + 1)
    } else {
        Value::Null
    };
    rows.truncate(20);
    result["commits"] = json!(rows);
    Ok(result)
}

/// Repository HTML is never trusted. Strip active tags, IDs/classes/styles,
/// relative links and all images; do not fetch remote content or create DOM IDs.
pub fn markdown(text: &str) -> String {
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new(text));
    ammonia::Builder::default()
        .rm_tags(&["img"])
        .url_relative(ammonia::UrlRelative::Deny)
        .clean(&html)
        .to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn markdown_cannot_execute_or_clobber_the_interface() {
        let rendered = super::markdown(
            "# Heading\n\n<script>alert(1)</script><img src=x onerror=alert(2)><iframe srcdoc=x></iframe><form action=/actions><input name=csrf></form><a id=main href=\"javascript:alert(3)\">x</a>\n\n[bad](data:text/html,x)\n\n[relative](/logout)\n\n**Strong**",
        );
        assert!(
            rendered.contains("<h1>Heading</h1>") && rendered.contains("<strong>Strong</strong>")
        );
        for bad in [
            "<script",
            "<img",
            "<iframe",
            "<form",
            "<input",
            "javascript:",
            "data:",
            "id=",
            "href=\"/logout",
        ] {
            assert!(!rendered.contains(bad), "{rendered}");
        }
    }
}
