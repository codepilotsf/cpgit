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
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

const TEXT_LIMIT: u64 = 128 << 10;
const QUERY_CAP: usize = 2 << 20;
const COMMIT_CAP: usize = 256 << 10;
const DIFF_CAP: usize = 256 << 10;
const MARKDOWN_DESTINATION_MAX: usize = 2 << 10;
const MARKDOWN_PATH_MAX: usize = 1024;
const MARKDOWN_TITLE_MAX: usize = 512;
const MARKDOWN_LINK_BUDGET: usize = 64 << 10;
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
    #[serde(default)]
    revision: String,
    #[serde(default)]
    history: bool,
}
fn authorize(core: &Core, request: &Request) -> Result<store::Repository> {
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
    Ok(repo)
}
pub fn dispatch(shared: &Shared, peer: u32, body: &Value) -> Result<Reply> {
    static SLOTS: LazyLock<Arc<tokio::sync::Semaphore>> =
        LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(2)));
    let _slot = SLOTS
        .clone()
        .try_acquire_owned()
        .map_err(|_| anyhow::anyhow!("rate_limited"))?;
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
            && request.branches_after.len() <= 1024
            && (request.revision.is_empty() || oid(&request.revision)),
        "invalid_input"
    );
    let (mut cfg, repo, path, _lock) = {
        let core = shared
            .lock()
            .map_err(|_| anyhow::anyhow!("service unavailable"))?;
        ensure!(core.cfg.web_uid == Some(peer), "forbidden");
        let repo = authorize(&core, &request)?;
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
fn run_input(
    cfg: &Config,
    path: &Path,
    args: &[&str],
    input: Option<&[u8]>,
    cap: usize,
) -> Result<Vec<u8>> {
    let mut cmd = git::command(cfg);
    git::limit_analysis_memory(&mut cmd);
    cmd.arg("--no-replace-objects")
        .arg("--git-dir")
        .arg(path)
        .args(args);
    git::capture(cmd, input, 5, cap)
}
fn run(cfg: &Config, path: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>> {
    run_input(cfg, path, args, None, cap)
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
        ensure!(request.revision.is_empty(), "not_found");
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
    if !request.revision.is_empty() {
        let revision = reachable(cfg, path, &tip, &request.revision)?;
        result["detail"] = commit_detail(cfg, path, &revision)?;
        return Ok(result);
    }
    if !request.history {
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
                            let kind = if meta[0] == "120000" {
                                "symlink"
                            } else if meta[0] == "160000" {
                                "submodule"
                            } else {
                                meta[1]
                            };
                            let rank = if kind == "tree" { 0u8 } else { 1u8 };
                            rows.push((
                                rank,
                                name.to_owned(),
                                json!({"name":name,"path":target,"kind":kind}),
                            ));
                        }
                        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                        let after = request.after.as_str();
                        let cursor = after
                            .strip_prefix("d:")
                            .map(|name| (0u8, name))
                            .or_else(|| after.strip_prefix("f:").map(|name| (1u8, name)));
                        let legacy = if after.is_empty() || cursor.is_some() {
                            None
                        } else {
                            Some(after)
                        };
                        let mut page: Vec<_> = rows
                            .into_iter()
                            .filter(|(rank, name, _)| {
                                if let Some((cursor_rank, cursor_name)) = cursor {
                                    (*rank, name.as_str()) > (cursor_rank, cursor_name)
                                } else if let Some(legacy) = legacy {
                                    name.as_str() > legacy
                                } else {
                                    true
                                }
                            })
                            .take(101)
                            .collect();
                        result["next_after"] = if page.len() > 100 {
                            let (rank, name, _) = &page[99];
                            json!(format!("{}:{name}", if *rank == 0 { "d" } else { "f" }))
                        } else {
                            Value::Null
                        };
                        page.truncate(100);
                        result["entries"] = json!(
                            page.into_iter()
                                .map(|(_, _, value)| value)
                                .collect::<Vec<_>>()
                        );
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
    }
    if result["file"].is_object() && request.commit_page == 0 {
        return Ok(result);
    }
    // The default code page only needs the latest commit summary. History pages
    // and legacy commit_page requests use the bounded twenty-row pagination.
    let full_history = request.history || request.commit_page > 0;
    let max_count = if full_history { 21 } else { 1 };
    let skip = if full_history {
        request.commit_page * 20
    } else {
        0
    };
    let commits = run(
        cfg,
        path,
        &[
            "log",
            "--no-show-signature",
            "--format=%H%x00%an%x00%at%x00%s%x00",
            &format!("--max-count={max_count}"),
            &format!("--skip={skip}"),
            &tip,
            "--",
        ],
        COMMIT_CAP,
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
    result["commits_next_page"] = if full_history && rows.len() > 20 && request.commit_page < 50 {
        json!(request.commit_page + 1)
    } else {
        Value::Null
    };
    if full_history {
        rows.truncate(20);
    }
    result["commits"] = json!(rows);
    Ok(result)
}
fn reachable(cfg: &Config, path: &Path, tip: &str, revision: &str) -> Result<String> {
    ensure!(oid(revision), "invalid_input");
    let revision = revision.to_ascii_lowercase();
    let base = run(cfg, path, &["merge-base", &revision, tip], 128)
        .map_err(|_| anyhow::anyhow!("not_found"))?;
    let base = String::from_utf8(base).map_err(|_| anyhow::anyhow!("not_found"))?;
    ensure!(base.trim().eq_ignore_ascii_case(&revision), "not_found");
    Ok(revision)
}
fn empty_tree(cfg: &Config, path: &Path) -> Result<String> {
    let output = run_input(
        cfg,
        path,
        &["hash-object", "-t", "tree", "--stdin"],
        Some(b""),
        128,
    )?;
    let tree = String::from_utf8(output)?.trim().to_owned();
    ensure!(oid(&tree), "invalid Git tree");
    Ok(tree)
}
fn commit_detail(cfg: &Config, path: &Path, revision: &str) -> Result<Value> {
    let meta = run(
        cfg,
        path,
        &[
            "show",
            "-s",
            "--no-show-signature",
            "--format=%H%x00%an%x00%at%x00%P%x00%B%x00",
            revision,
            "--",
        ],
        COMMIT_CAP,
    )?;
    let mut parts = meta.splitn(5, |&b| b == 0);
    let id = std::str::from_utf8(parts.next().context("invalid commit")?)?;
    ensure!(
        oid(id) && id.eq_ignore_ascii_case(revision),
        "invalid commit"
    );
    let id = id.to_owned();
    let author = String::from_utf8_lossy(parts.next().context("invalid commit")?).into_owned();
    let timestamp = std::str::from_utf8(parts.next().context("invalid commit")?)?
        .trim()
        .parse::<i64>()?;
    let parents = String::from_utf8_lossy(parts.next().context("invalid commit")?).into_owned();
    let raw_message = parts.next().context("invalid commit")?;
    let raw_message = raw_message
        .strip_suffix(&[0, b'\n'])
        .or_else(|| raw_message.strip_suffix(&[0]))
        .unwrap_or(raw_message);
    let message = String::from_utf8_lossy(raw_message)
        .trim_end_matches('\n')
        .to_owned();
    // Merges compare against their first parent; roots compare against the
    // object-format-specific empty tree.
    let base = match parents.split_whitespace().next() {
        Some(parent) => {
            ensure!(oid(parent), "invalid commit");
            parent.to_owned()
        }
        None => empty_tree(cfg, path)?,
    };
    let collect = || -> Result<Vec<Value>> {
        let stats = run(
            cfg,
            path,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-relative",
                "--no-renames",
                "--ignore-submodules=none",
                "--submodule=short",
                "--numstat",
                "-z",
                base.as_str(),
                id.as_str(),
                "--",
            ],
            DIFF_CAP,
        )?;
        let patch = run(
            cfg,
            path,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-relative",
                "--no-renames",
                "--ignore-submodules=none",
                "--submodule=short",
                "--patch",
                base.as_str(),
                id.as_str(),
                "--",
            ],
            DIFF_CAP,
        )?;
        parse_diff(&stats, &patch)
    };
    let (files, unavailable) = match collect() {
        Ok(files) => (files, false),
        Err(_) => (Vec::new(), true),
    };
    Ok(json!({
        "id": id,
        "author": author,
        "timestamp": timestamp,
        "message": message,
        "files": files,
        "unavailable": unavailable,
    }))
}
fn parse_diff(stats: &[u8], patch: &[u8]) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for record in stats.split(|&b| b == 0) {
        if record.is_empty() {
            continue;
        }
        let first = record
            .iter()
            .position(|&b| b == b'\t')
            .context("invalid diff stats")?;
        let rest = &record[first + 1..];
        let second = rest
            .iter()
            .position(|&b| b == b'\t')
            .context("invalid diff stats")?;
        let additions = &record[..first];
        let deletions = &rest[..second];
        let name = &rest[second + 1..];
        ensure!(!name.is_empty(), "invalid diff stats");
        let (additions, deletions, binary) = if additions == &b"-"[..] || deletions == &b"-"[..] {
            ensure!(
                additions == &b"-"[..] && deletions == &b"-"[..],
                "invalid diff stats"
            );
            (0u64, 0u64, true)
        } else {
            (
                std::str::from_utf8(additions)?.parse::<u64>()?,
                std::str::from_utf8(deletions)?.parse::<u64>()?,
                false,
            )
        };
        rows.push((
            String::from_utf8_lossy(name).into_owned(),
            additions,
            deletions,
            binary,
        ));
    }
    let sections = split_patch(patch)?;
    ensure!(sections.len() == rows.len(), "unparseable diff");
    Ok(rows
        .into_iter()
        .zip(sections)
        .map(|((name, additions, deletions, binary), section)| {
            json!({
                "name": name,
                "additions": additions,
                "deletions": deletions,
                "patch": String::from_utf8_lossy(section).into_owned(),
                "binary": binary,
            })
        })
        .collect())
}
fn split_patch(patch: &[u8]) -> Result<Vec<&[u8]>> {
    const START: &[u8] = b"diff --git ";
    const NEXT: &[u8] = b"\ndiff --git ";
    if patch.is_empty() {
        return Ok(Vec::new());
    }
    ensure!(patch.starts_with(START), "unparseable diff");
    let mut starts = vec![0usize];
    let mut index = 0usize;
    while index + NEXT.len() <= patch.len() {
        if &patch[index..index + NEXT.len()] == NEXT {
            starts.push(index + 1);
            index += NEXT.len();
        } else {
            index += 1;
        }
    }
    Ok(starts
        .iter()
        .enumerate()
        .map(|(position, &start)| {
            let end = starts.get(position + 1).copied().unwrap_or(patch.len());
            &patch[start..end]
        })
        .collect())
}
fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_digit(*bytes.get(index + 1)?)?;
            let low = hex_digit(*bytes.get(index + 2)?)?;
            out.push((high << 4) | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}
fn markdown_url(
    destination: &str,
    repository: &str,
    branch: &str,
    directory: &str,
) -> Option<String> {
    let destination = destination.trim();
    if destination.is_empty()
        || destination.len() > MARKDOWN_DESTINATION_MAX
        || destination.starts_with('/')
        || destination.starts_with('\\')
        || destination.contains('\0')
        || url::Url::parse(destination).is_ok()
    {
        return None;
    }
    let path = destination.split(['#', '?']).next().unwrap_or("");
    if path.is_empty() || path.contains('\\') {
        return None;
    }
    let decoded = percent_decode(path)?;
    if decoded.len() > MARKDOWN_PATH_MAX || decoded.contains('\0') || decoded.contains('\\') {
        return None;
    }
    let mut parts: Vec<String> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part.to_owned()),
        }
    }
    let path = parts.join("/");
    if path.len() > MARKDOWN_PATH_MAX {
        return None;
    }
    let mut url = format!(
        "/browse?id={}&branch={}",
        percent_encode(repository),
        percent_encode(branch)
    );
    if !path.is_empty() {
        url.push_str(&format!("&path={}", percent_encode(&path)));
    }
    Some(url)
}
fn markdown_http_url(destination: &str) -> bool {
    let length = if destination
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
    {
        8
    } else if destination
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"))
    {
        7
    } else {
        return false;
    };
    destination.len() > length
        && !destination.bytes().any(|byte| byte <= b' ' || byte == 0x7f)
        && !destination.contains('\\')
}
fn markdown_link_destination(
    destination: &str,
    repository: &str,
    branch: &str,
    directory: &str,
) -> Option<String> {
    let destination = destination.trim();
    if destination.is_empty() || destination.len() > MARKDOWN_DESTINATION_MAX {
        return None;
    }
    if let Some(url) = markdown_url(destination, repository, branch, directory) {
        return Some(url);
    }
    if markdown_http_url(destination) {
        return Some(destination.to_owned());
    }
    None
}
/// Repository HTML is never trusted. Omit raw HTML and images; rewrite safe
/// same-repository/branch relative links into browse URLs, retain safe HTTP(S)
/// links for the sanitizer, and bound repeated link/title expansion.
fn allowed_markdown_url(url: &str) -> Option<std::borrow::Cow<'_, str>> {
    if url == "/browse" || url.starts_with("/browse?") {
        Some(std::borrow::Cow::Borrowed(url))
    } else {
        None
    }
}
pub fn markdown(text: &str, repository: &str, branch: &str, directory: &str) -> String {
    use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};
    let mut events = Vec::new();
    let mut links = Vec::new();
    let mut budget = MARKDOWN_LINK_BUDGET;
    for event in Parser::new_ext(text, Options::empty()) {
        match event {
            Event::Html(_) | Event::InlineHtml(_) => {}
            Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {}
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                if budget == 0 {
                    links.push(false);
                    continue;
                }
                let title = if title.len() <= MARKDOWN_TITLE_MAX {
                    title
                } else {
                    CowStr::from("")
                };
                let Some(url) = markdown_link_destination(&dest_url, repository, branch, directory)
                else {
                    links.push(false);
                    continue;
                };
                let cost = url.len().saturating_add(title.len()).saturating_add(16);
                if cost > budget {
                    budget = 0;
                    links.push(false);
                    continue;
                }
                budget -= cost;
                events.push(Event::Start(Tag::Link {
                    link_type,
                    dest_url: CowStr::from(url),
                    title,
                    id,
                }));
                links.push(true);
            }
            Event::End(TagEnd::Link) => {
                if links.pop() == Some(true) {
                    events.push(Event::End(TagEnd::Link));
                }
            }
            event => events.push(event),
        }
    }
    let mut html = String::new();
    html::push_html(&mut html, events.into_iter());
    ammonia::Builder::default()
        .rm_tags(&["img"])
        .url_schemes(std::collections::HashSet::from(["http", "https"]))
        .url_relative(ammonia::UrlRelative::Custom(Box::new(allowed_markdown_url)))
        .clean(&html)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Repository;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        process::Command,
    };

    fn git(repo: &Path, args: &[&str]) -> Vec<u8> {
        let output = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", repo)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn git_string(repo: &Path, args: &[&str]) -> String {
        String::from_utf8(git(repo, args))
            .unwrap()
            .trim()
            .to_owned()
    }
    fn init_repo(repo: &Path) {
        fs::create_dir_all(repo).unwrap();
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["config", "user.name", "Fixture"]);
        git(repo, &["config", "user.email", "fixture@example.com"]);
    }
    fn commit(repo: &Path, message: &str) -> String {
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-q", "-m", message]);
        git_string(repo, &["rev-parse", "HEAD"])
    }
    fn test_config(root: &Path) -> Config {
        let data_root = root.join("data");
        fs::create_dir_all(data_root.join("empty-template")).unwrap();
        Config {
            data_root,
            runtime_root: root.join("run"),
            git: PathBuf::from("/usr/bin/git"),
            executable: PathBuf::from("/bin/true"),
            hooks: root.join("hooks"),
            development: true,
            minimum_free_bytes: 0,
            minimum_free_percent: 0,
            minimum_free_inodes: 0,
            ..Config::default()
        }
    }
    fn test_repo() -> Repository {
        Repository {
            id: crate::id(),
            name: "Fixture".into(),
            state: "active".into(),
            barrier: None,
            default_branch: "main".into(),
            object_format: "sha1".into(),
            quota_bytes: 1 << 20,
            measured_bytes: 0,
            version: 1,
            purged_at: None,
        }
    }
    fn request() -> Request {
        Request {
            session: String::new(),
            repository: String::new(),
            branch: String::new(),
            path: String::new(),
            after: String::new(),
            branches_after: String::new(),
            commit_page: 0,
            revision: String::new(),
            history: false,
        }
    }
    fn file<'a>(detail: &'a Value, name: &str) -> &'a Value {
        detail["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["name"] == name)
            .unwrap_or_else(|| panic!("missing file {name} in {}", detail["files"]))
    }

    #[test]
    fn commit_detail_handles_root_first_parent_merge_binary_and_unusual_paths() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = test_config(temp.path());
        let work = temp.path().join("work");
        init_repo(&work);
        fs::create_dir_all(work.join("dír")).unwrap();
        fs::create_dir_all(work.join("dir")).unwrap();
        fs::write(work.join("dir/a.txt"), "a\nb\n").unwrap();
        fs::write(work.join("sp ace.txt"), "space\n").unwrap();
        fs::write(work.join("quo\"te.txt"), "quote\n").unwrap();
        fs::write(work.join("dír/日本 & %?#.txt"), "unicode\n").unwrap();
        fs::write(work.join("tab\tname.txt"), "tab\n").unwrap();
        fs::write(work.join("new\nline.txt"), "newline\n").unwrap();
        fs::write(work.join("bin.dat"), [0, 1, 2]).unwrap();
        let root = commit(&work, "root subject\n\nroot body");
        let gitdir = work.join(".git");
        let detail = commit_detail(&cfg, &gitdir, &root).unwrap();
        assert_eq!(detail["id"], root);
        assert_eq!(detail["author"], "Fixture");
        assert!(detail["timestamp"].as_i64().unwrap() > 0);
        assert_eq!(detail["message"], "root subject\n\nroot body");
        assert_eq!(detail["unavailable"], false);
        for name in [
            "dir/a.txt",
            "sp ace.txt",
            "quo\"te.txt",
            "dír/日本 & %?#.txt",
            "tab\tname.txt",
            "new\nline.txt",
            "bin.dat",
        ] {
            let entry = file(&detail, name);
            assert!(entry["patch"].as_str().unwrap().contains("diff --git "));
        }
        let text = file(&detail, "dir/a.txt");
        assert_eq!(text["additions"], 2);
        assert_eq!(text["deletions"], 0);
        assert_eq!(text["binary"], false);
        assert!(text["patch"].as_str().unwrap().contains("+b"));
        let binary = file(&detail, "bin.dat");
        assert_eq!(binary["additions"], 0);
        assert_eq!(binary["deletions"], 0);
        assert_eq!(binary["binary"], true);
        assert!(binary["patch"].as_str().unwrap().contains("Binary files"));

        // Local external diff and textconv drivers must never run.
        let marker = temp.path().join("external-diff-ran");
        let script = temp.path().join("evil-diff.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf ran > '{}'\nprintf 'EXTERNAL\\n'\n",
                marker.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let script = script.to_string_lossy().into_owned();
        git(&work, &["config", "diff.external", &script]);
        git(&work, &["config", "diff.evil.textconv", &script]);
        fs::write(work.join(".gitattributes"), "*.txt diff=evil\n").unwrap();
        fs::write(work.join("dir/a.txt"), "a\nb\nc\n").unwrap();
        let main_change = commit(&work, "main change");
        let changed = commit_detail(&cfg, &gitdir, &main_change).unwrap();
        assert_eq!(changed["unavailable"], false);
        assert!(!marker.exists(), "external diff or textconv was invoked");

        // A merge is compared against its first parent, not the second parent.
        git(&work, &["branch", "side", &root]);
        git(&work, &["checkout", "-q", "side"]);
        fs::write(work.join("side.txt"), "side\n").unwrap();
        let side = commit(&work, "side change");
        git(&work, &["checkout", "-q", "main"]);
        git(
            &work,
            &["merge", "--no-ff", "-q", "-m", "merge side", "side"],
        );
        let merge = git_string(&work, &["rev-parse", "HEAD"]);
        let detail = commit_detail(&cfg, &gitdir, &merge).unwrap();
        assert_eq!(detail["unavailable"], false);
        assert_eq!(detail["message"], "merge side");
        assert!(
            detail["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == "side.txt")
        );
        assert!(
            detail["files"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["name"] != "dir/a.txt")
        );
        assert_ne!(side, merge);
    }

    #[test]
    fn commit_detail_reports_unavailable_for_oversized_or_unparseable_diff() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = test_config(temp.path());
        let work = temp.path().join("work");
        init_repo(&work);
        fs::write(work.join("huge.txt"), format!("{}\n", "x".repeat(300_000))).unwrap();
        let huge = commit(&work, "huge change");
        let detail = commit_detail(&cfg, &work.join(".git"), &huge).unwrap();
        assert_eq!(detail["id"], huge);
        assert_eq!(detail["author"], "Fixture");
        assert_eq!(detail["message"], "huge change");
        assert_eq!(detail["unavailable"], true);
        assert_eq!(detail["files"], json!([]));

        assert!(parse_diff(b"", b"not a diff\n").is_err());
        assert!(parse_diff(b"bad", b"").is_err());
        assert!(
            parse_diff(
                b"1\t2\ta\x00",
                b"diff --git a/a b/a\n\ndiff --git a/b b/b\n"
            )
            .is_err()
        );
    }

    #[test]
    fn history_revision_reachability_and_folder_first_pagination() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = test_config(temp.path());
        let work = temp.path().join("work");
        init_repo(&work);
        for index in 0..55 {
            fs::create_dir_all(work.join(format!("z-dir-{index:03}"))).unwrap();
            fs::write(
                work.join(format!("z-dir-{index:03}/inside")),
                format!("dir {index}\n"),
            )
            .unwrap();
            fs::write(
                work.join(format!("a-file-{index:03}.txt")),
                format!("file {index}\n"),
            )
            .unwrap();
        }
        let root = commit(&work, "initial tree");
        for index in 1..25 {
            git(
                &work,
                &[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    &format!("commit {index}"),
                ],
            );
        }
        let tip = git_string(&work, &["rev-parse", "HEAD"]);
        let gitdir = work.join(".git");
        let repo = test_repo();

        let first = query(&cfg, &gitdir, &repo, &request()).unwrap();
        assert_eq!(first["commit"], tip);
        assert_eq!(first["entries"].as_array().unwrap().len(), 100);
        assert_eq!(first["commits"].as_array().unwrap().len(), 1);
        assert_eq!(first["commits"][0]["id"], tip);
        assert!(first["commits_next_page"].is_null());
        let entries = first["entries"].as_array().unwrap();
        for entry in &entries[..55] {
            assert_eq!(entry["kind"], "tree");
            assert!(entry["name"].as_str().unwrap().starts_with("z-dir-"));
        }
        assert_eq!(entries[55]["name"], "a-file-000.txt");
        assert_eq!(entries[55]["kind"], "blob");
        let cursor = first["next_after"].as_str().unwrap();
        assert!(cursor.starts_with("f:a-file-"));
        let mut second_request = request();
        second_request.after = cursor.to_owned();
        let second = query(&cfg, &gitdir, &repo, &second_request).unwrap();
        let rest = second["entries"].as_array().unwrap();
        assert_eq!(rest.len(), 10);
        assert_eq!(rest[0]["name"], "a-file-045.txt");
        assert_eq!(rest[9]["name"], "a-file-054.txt");
        assert!(second["next_after"].is_null());
        let mut names = entries
            .iter()
            .chain(rest)
            .map(|entry| entry["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 110);

        let mut history = request();
        history.history = true;
        let page = query(&cfg, &gitdir, &repo, &history).unwrap();
        assert_eq!(page["entries"], json!([]));
        assert!(page.get("readme").is_none());
        assert_eq!(page["commits"].as_array().unwrap().len(), 20);
        assert_eq!(page["commits"][0]["id"], tip);
        assert_eq!(page["commits_next_page"], 1);
        history.commit_page = 1;
        let older = query(&cfg, &gitdir, &repo, &history).unwrap();
        assert_eq!(older["commits"].as_array().unwrap().len(), 5);
        assert!(older["commits_next_page"].is_null());

        // A revision must be a full hex commit reachable from the selected tip.
        let mut revision = request();
        revision.revision = root.clone();
        let detail = query(&cfg, &gitdir, &repo, &revision).unwrap();
        assert_eq!(detail["detail"]["id"], root);
        assert_eq!(detail["detail"]["unavailable"], false);
        // Same request on another branch still requires reachability from that tip.
        git(&work, &["branch", "side", &root]);
        git(&work, &["checkout", "-q", "side"]);
        fs::write(work.join("side-only.txt"), "side\n").unwrap();
        let side = commit(&work, "side only");
        git(&work, &["checkout", "-q", "main"]);
        revision.revision = side.clone();
        let error = query(&cfg, &gitdir, &repo, &revision).unwrap_err();
        assert_eq!(error.to_string(), "not_found");
        let mut side_revision = request();
        side_revision.branch = "side".into();
        side_revision.revision = side.clone();
        let side_detail = query(&cfg, &gitdir, &repo, &side_revision).unwrap();
        assert_eq!(side_detail["detail"]["id"], side);
        let tree = git_string(&work, &["rev-parse", &format!("{tip}^{{tree}}")]);
        revision.revision = tree;
        assert_eq!(
            query(&cfg, &gitdir, &repo, &revision)
                .unwrap_err()
                .to_string(),
            "not_found"
        );
        revision.revision = "HEAD".into();
        assert_eq!(
            query(&cfg, &gitdir, &repo, &revision)
                .unwrap_err()
                .to_string(),
            "invalid_input"
        );
    }

    #[test]
    fn markdown_cannot_execute_or_clobber_the_interface() {
        let rendered = super::markdown(
            "# Heading\n\n<script>alert(1)</script><img src=x onerror=alert(2)><iframe srcdoc=x></iframe><form action=/actions><input name=csrf></form><a id=main href=\"javascript:alert(3)\">x</a>\n\n[bad](data:text/html,x)\n\n[relative](/logout)\n\n**Strong**",
            "repo-id",
            "main",
            "",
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
            " id=",
            "href=\"/logout",
        ] {
            assert!(!rendered.contains(bad), "{rendered}");
        }
    }

    #[test]
    fn markdown_resolves_safe_relative_links_and_rejects_escapes() {
        let rendered = super::markdown(
            "[guide](guide%20notes.md) [up](../README.md) [space](<my file.txt>) [home](.) [root](/logout) [secure](https://example.com/docs \"External\") [plain](http://example.com/plain) [ftp](ftp://example.com/x) [protocol](//example.com/x) [js](javascript:alert(1)) [data](data:text/html,x) [escape](../../../etc/passwd) [encoded](%2e%2e/%2e%2e/%2e%2e/etc/passwd) ![pic](diagram.png)\n\n<script>alert(1)</script>\n\n**Strong**",
            "repo-id",
            "topic/日本語",
            "docs/sub",
        );
        assert!(rendered.contains("<strong>Strong</strong>"), "{rendered}");
        let prefix = "href=\"/browse?id=repo-id&amp;branch=topic%2F%E6%97%A5%E6%9C%AC%E8%AA%9E";
        for path in [
            "docs%2Fsub%2Fguide%20notes.md",
            "docs%2FREADME.md",
            "docs%2Fsub%2Fmy%20file.txt",
            "docs%2Fsub",
        ] {
            assert!(
                rendered.contains(&format!("{prefix}&amp;path={path}\"")),
                "missing {path}: {rendered}"
            );
        }
        assert!(
            rendered.contains("href=\"https://example.com/docs\""),
            "missing https link: {rendered}"
        );
        assert!(
            rendered.contains("href=\"http://example.com/plain\""),
            "missing http link: {rendered}"
        );
        for bad in [
            "<script",
            "<img",
            "javascript:",
            "data:",
            "ftp://example.com",
            "mailto:",
            "href=\"//example.com",
            "href=\"/logout",
            "etc%2Fpasswd",
            "path=..",
            "diagram.png",
        ] {
            assert!(!rendered.contains(bad), "{bad}: {rendered}");
        }
    }

    #[test]
    fn markdown_bounds_repeated_links_titles_and_long_paths() {
        let long_path = "a".repeat(MARKDOWN_PATH_MAX + 1);
        let rendered = super::markdown(&format!("[long]({long_path})"), "repo-id", "main", "");
        assert!(!rendered.contains("/browse?"), "{rendered}");

        let relative = format!("docs/{}.md", "a".repeat(700));
        let huge_title = "t".repeat(4000);
        let repeated = format!(
            "{}\n\n[ref]: {relative} \"{huge_title}\"\n",
            "[link][ref] ".repeat(1500)
        );
        assert!(repeated.len() < 128 << 10);
        let rendered = super::markdown(&repeated, "repo-id", "main", "");
        assert!(
            rendered.contains("href=\"/browse?id=repo-id&amp;branch=main&amp;path=docs%2F"),
            "missing rewritten link: {}",
            &rendered[..rendered.len().min(300)]
        );
        assert!(!rendered.contains("tttttttt"), "oversized title retained");
        assert!(
            rendered.len() < 128 << 10,
            "output was {} bytes",
            rendered.len()
        );
        let links = rendered.matches("href=\"/browse").count();
        assert!(links > 0 && links < 100, "unexpected link count {links}");

        let repeated_http = format!(
            "{}\n\n[http]: https://example.com/docs \"{}\"\n",
            "[link][http] ".repeat(1500),
            "u".repeat(4000)
        );
        let rendered = super::markdown(&repeated_http, "repo-id", "main", "");
        assert!(rendered.contains("href=\"https://example.com/docs\""));
        assert!(!rendered.contains("uuuuuuuu"), "oversized title retained");
        assert!(
            rendered.len() < 128 << 10,
            "output was {} bytes",
            rendered.len()
        );
    }
}
