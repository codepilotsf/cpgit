use super::Browser;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;
type Params = BTreeMap<String, String>;
pub fn e(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn items(v: &Value) -> Vec<&Value> {
    v["items"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}
fn q(v: &str) -> String {
    serde_urlencoded::to_string([("v", v)])
        .unwrap_or_default()
        .trim_start_matches("v=")
        .into()
}
fn param<'a>(p: &'a Params, k: &str) -> &'a str {
    p.get(k).map(String::as_str).unwrap_or("")
}
fn uid(p: &Params, k: &str) -> Result<String> {
    let v = param(p, k);
    ensure!(crate::valid_id(v), "invalid_input");
    Ok(v.into())
}
fn short(v: &str) -> String {
    e(&v.chars().take(12).collect::<String>())
}
fn bytes(v: &Value) -> String {
    let n = v.as_u64().unwrap_or(0);
    if n >= 1 << 30 {
        format!("{:.1} GiB", n as f64 / (1_u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MiB", n as f64 / (1_u64 << 20) as f64)
    } else if n >= 1 << 10 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{n} bytes")
    }
}
fn timestamp(value: &Value) -> String {
    let Some(seconds) = value.as_i64() else {
        return e(&value.to_string());
    };
    let raw = seconds as libc::time_t;
    let mut utc = std::mem::MaybeUninit::<libc::tm>::uninit();
    // gmtime_r writes only to the supplied tm and has no shared mutable state.
    if unsafe { libc::gmtime_r(&raw, utc.as_mut_ptr()) }.is_null() {
        return seconds.to_string();
    }
    let utc = unsafe { utc.assume_init() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        utc.tm_year + 1900,
        utc.tm_mon + 1,
        utc.tm_mday,
        utc.tm_hour,
        utc.tm_min,
        utc.tm_sec
    )
}
fn badge(v: &str) -> String {
    let class = match v {
        "active" | "archived" | "deleted" | "purged" | "error" | "pending" | "running"
        | "completed" | "failed" => v,
        _ => "",
    };
    format!("<span class=\"badge {class}\">{}</span>", e(v))
}
fn link(path: &str, label: &str, class: &str) -> String {
    format!(
        "<a class=\"button {}\" href=\"{}\">{}</a>",
        e(class),
        e(path),
        e(label)
    )
}
fn hidden(k: &str, v: &str) -> String {
    format!(
        "<input type=\"hidden\" name=\"{}\" value=\"{}\">",
        e(k),
        e(v)
    )
}
fn form(b: &Browser, action: &str, version: Option<i64>, extra: &[(&str, &str)]) -> String {
    format!(
        "<form method=\"post\" action=\"/actions\" class=\"form{}\">{}{}{}{}{}",
        if matches!(action, "import_url" | "retry_url") {
            " url-import-form"
        } else {
            ""
        },
        hidden("csrf", &crate::web_auth::csrf(&b.session)),
        hidden("action", action),
        hidden("idempotency_key", &crate::id()),
        version
            .map(|v| hidden("version", &v.to_string()))
            .unwrap_or_default(),
        extra.iter().map(|(k, v)| hidden(k, v)).collect::<String>()
    )
}
fn input(label: &str, name: &str, value: &str, kind: &str, required: bool) -> String {
    format!(
        "<label>{}<input name=\"{}\" value=\"{}\" type=\"{}\" {} maxlength=\"254\"></label>",
        e(label),
        e(name),
        e(value),
        kind,
        if required { "required" } else { "" }
    )
}
fn submit(label: &str, danger: bool) -> String {
    format!(
        "<button type=\"submit\" class=\"{}\">{}</button></form>",
        if danger { "danger" } else { "primary" },
        e(label)
    )
}
fn heading(title: &str, description: &str, actions: &str) -> String {
    format!(
        "<div class=\"heading\"><div><h1>{}</h1><p>{}</p></div><div class=\"actions\">{actions}</div></div>",
        e(title),
        e(description)
    )
}
fn empty(title: &str, description: &str, actions: &str) -> String {
    format!(
        "<div class=\"empty\"><h2>{}</h2><p>{}</p>{actions}</div>",
        e(title),
        e(description)
    )
}
fn pagination(base: &str, data: &Value, description: &str) -> String {
    let next = data["next_after"]
        .as_str()
        .or_else(|| data["next_after"].as_i64().map(|_| ""));
    let button = if let Some(v) = next {
        let v = if v.is_empty() {
            data["next_after"].to_string()
        } else {
            v.into()
        };
        link(
            &format!(
                "{base}{}after={}",
                if base.contains('?') { "&" } else { "?" },
                q(&v)
            ),
            "Next page",
            "",
        )
    } else {
        String::new()
    };
    format!(
        "<div class=\"pagination\"><span>{}</span>{button}</div>",
        e(description)
    )
}
fn document(title: &str, body: &str) -> String {
    let scripts = if title == "Repositories" {
        "<script src=\"/assets/zjax-3.1.2.js\" defer></script>"
    } else {
        ""
    };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{} · cpgit</title><link rel=\"icon\" type=\"image/svg+xml\" href=\"/assets/cpgit.svg\"><link rel=\"stylesheet\" href=\"/assets/style.css\">{scripts}<script src=\"/assets/ui.js\" defer></script></head><body>{body}</body></html>",
        e(title)
    )
}
pub fn access(title: &str, body: &str) -> String {
    document(
        title,
        &format!(
            "<main class=\"access\"><a class=\"brand\" href=\"/login\">cpgit</a><h1>{}</h1>{body}</main>",
            e(title)
        ),
    )
}
pub fn invite(csrf: &str) -> String {
    access(
        "Accept invitation",
        &format!(
            r#"<p class="muted" id="invite-status" role="status"><noscript>Enable JavaScript to accept this invitation, or sign in with a code.</noscript></p>
            <form id="invite-form" class="form" method="post" action="/invite/accept" hidden>
                {}
                <button class="primary" type="submit" disabled>Continue</button>
            </form>
            <p class="help"><a href="/login" id="invite-fallback">Sign in with an email code</a></p>"#,
            hidden("csrf", csrf)
        ),
    )
}
pub fn login(csrf: &str, challenge: bool, invalid: bool) -> String {
    let body = if challenge {
        format!(
            "<p class=\"muted\">If this email belongs to an enabled account, a sign-in code will arrive shortly. Codes expire in 10 minutes.</p><form method=\"post\" action=\"/login/verify\" class=\"form\">{}<label>Sign-in code<input name=\"code\" inputmode=\"numeric\" autocomplete=\"one-time-code\" pattern=\"[0-9]{{8}}\" minlength=\"8\" maxlength=\"8\" required autofocus></label><button type=\"submit\" class=\"primary\">Sign in</button></form>",
            hidden("csrf", csrf)
        )
    } else {
        format!(
            "<p class=\"muted\">Use your registered email address. We’ll send a one-time sign-in code.</p>{}<p class=\"help\">You’ll stay signed in for up to 30 days. Sign out when you finish on a shared device.</p>",
            email_form(csrf)
        )
    };
    access(
        if challenge {
            "Check your email"
        } else {
            "Sign in to cpgit"
        },
        &format!(
            "{}{body}",
            if invalid {
                "<p class=\"notice danger-note\" role=\"alert\">The code could not be accepted. Check the code or request a new one. Codes expire after 10 minutes and five attempts.</p>"
            } else {
                ""
            }
        ),
    )
}
fn email_form(csrf: &str) -> String {
    format!(
        "<form method=\"post\" action=\"/login\" class=\"form\">{}<label>Email address<input type=\"email\" name=\"email\" autocomplete=\"email\" maxlength=\"254\" required></label><button class=\"primary\" type=\"submit\">Send sign-in code</button></form>",
        hidden("csrf", csrf)
    )
}
fn shell(b: &Browser, title: &str, current: &str, body: &str) -> String {
    let signout = format!(
        "<form method=\"post\" action=\"/logout\">{}<button type=\"submit\">Sign out</button></form>",
        hidden("csrf", &crate::web_auth::csrf(&b.session))
    );
    let account =
        format!("<div class=\"identity-actions\"><a href=\"/keys\">My SSH keys</a>{signout}</div>");
    let name = e(s(&b.info, "display_name"));
    if !b.admin() {
        return document(
            title,
            &format!(
                r##"<a class="skip" href="#main">Skip to content</a>
                <header class="member-header"><div class="topbar">
                    <a class="brand" href="/repositories" aria-label="cpgit, all repositories">cpgit</a>
                    <details class="account-menu"><summary><span>{name}</span></summary>{account}</details>
                </div></header><main id="main">{body}</main>"##
            ),
        );
    }
    let links = [
        ("/repositories", "Repositories"),
        ("/status", "Status"),
        ("/users", "Users"),
        ("/audit", "Audit log"),
        ("/storage", "Storage"),
        ("/settings", "Settings"),
    ];
    let nav = links
        .iter()
        .map(|(p, label)| {
            format!(
                "<a href=\"{p}\" {}>{label}</a>",
                if *p == current {
                    "aria-current=\"page\""
                } else {
                    ""
                }
            )
        })
        .collect::<String>();
    document(
        title,
        &format!(
            "<a class=\"skip\" href=\"#main\">Skip to content</a><div class=\"app\"><aside class=\"rail\"><a class=\"brand\" href=\"/repositories\">cpgit</a><nav aria-label=\"Main navigation\">{nav}</nav><div class=\"identity\">{}<span>{}</span>{account}</div></aside><div><details class=\"mobile-nav\"><summary>cpgit · Navigation</summary><nav aria-label=\"Mobile navigation\">{nav}</nav>{account}</details><header class=\"topbar\"><strong>{}</strong><small>Private Git hosting</small></header><main id=\"main\">{body}</main></div></div>",
            name,
            "Service admin",
            e(&b.cfg.authority().unwrap_or_default())
        ),
    )
}
pub fn render(b: &Browser, path: &str, p: &Params) -> Result<String> {
    match path {
        "/" | "/repositories" => repositories(b, p),
        "/repositories/new" => new_repository(b),
        "/repositories/import" => import_repository(b, p),
        "/repositories/import/bundle" => import_bundle(b, p),
        "/repository" => repository(b, p),
        "/browse" => browse(b, p),
        "/status" => status(b),
        "/keys" => keys(b, p),
        "/users" => users(b, p),
        "/users/new" => new_user(b),
        "/operations" => operations(b, p),
        "/operation" => operation(b, p),
        "/audit" => audit(b, p),
        "/storage" => storage(b),
        "/settings" => settings(b),
        "/confirm" => confirm(b, p),
        _ => bail!("not_found"),
    }
}
fn repositories(b: &Browser, p: &Params) -> Result<String> {
    let data = b.get(&format!(
        "/v1/repositories?include_deleted=true&after={}",
        q(param(p, "after"))
    ))?;
    let actions = if b.admin() {
        link("/repositories/new", "New repository", "primary")
    } else {
        String::new()
    };
    let mut body = if b.admin() {
        heading(
            "Repositories",
            "Manage repositories and the people who can access them.",
            &actions,
        )
    } else {
        "<h1 class=\"member-title\">Repositories</h1>".to_owned()
    };
    let search = param(p, "search");
    let needle = search.to_lowercase();
    let state = match param(p, "state") {
        "archived" => "archived",
        "deleted" => "deleted",
        _ => "active",
    };
    body += &format!(
        "<form id=\"repository-filters\" method=\"get\" action=\"/repositories\" class=\"repository-filters\" z-action=\"@submit.prevent repositoryFilters.apply\"><label for=\"repository-search\">Search this page<input id=\"repository-search\" name=\"search\" type=\"search\" placeholder=\"Search repositories\" value=\"{}\" autocomplete=\"off\" z-action=\"@input.debounce.200ms repositoryFilters.search\"></label><label for=\"repository-state\">State<select id=\"repository-state\" name=\"state\" z-action=\"@change repositoryFilters.apply\">{}</select></label>{}<noscript><button type=\"submit\">Apply filters</button></noscript></form><p id=\"repository-filter-status\" class=\"help\" role=\"status\">Filters apply to the current page.</p>",
        e(search),
        [
            ("active", "Active"),
            ("archived", "Archived"),
            ("deleted", "Deleted")
        ]
        .iter()
        .map(|(v, label)| format!(
            "<option value=\"{v}\" {}>{}</option>",
            if *v == state { "selected" } else { "" },
            label
        ))
        .collect::<String>(),
        hidden("after", param(p, "after"))
    );
    let filtered: Vec<_> = items(&data)
        .into_iter()
        .filter(|v| {
            (search.is_empty()
                || s(v, "name").to_lowercase().contains(&needle)
                || s(v, "clone_name").to_lowercase().contains(&needle))
                && s(v, "state") == state
        })
        .collect();
    let selected = filtered
        .iter()
        .copied()
        .find(|v| s(v, "id") == param(p, "selected"))
        .or_else(|| filtered.first().copied());
    body += &format!(
        "<div id=\"repository-results\" data-count=\"{}\">",
        filtered.len()
    );
    if filtered.is_empty() {
        body += &empty(
            if search.is_empty() && state == "active" {
                "No active repositories on this page"
            } else {
                "No matching repositories on this page"
            },
            if b.admin() {
                "Create a repository or import one from an HTTPS URL or bundle. Deleted repositories retain their data; purged repositories are excluded."
            } else {
                "Your administrator can grant you access to a repository."
            },
            &actions,
        )
    } else {
        body += if b.admin() {
            "<div class=\"split\"><div><div class=\"table-scroll\"><table><thead><tr><th>Repository</th><th>State</th><th>Your role</th><th>Storage</th></tr></thead><tbody>"
        } else {
            "<div class=\"table-scroll member-repos\"><table><thead><tr><th>Repository</th><th>Default branch</th><th>Your role</th></tr></thead><tbody>"
        };
        for repo in filtered {
            let id = s(repo, "id");
            let state = s(repo, "state");
            let direct = if ["active", "archived"].contains(&state) {
                format!("/browse?id={}", q(id))
            } else {
                format!("/repository?id={}", q(id))
            };
            if !b.admin() {
                body += &format!(
                    r#"<tr><td><a class="repo" href="{}">{}</a><small>{}.git</small></td><td class="code">{}</td><td>{}</td></tr>"#,
                    e(&direct),
                    e(s(repo, "name")),
                    e(s(repo, "clone_name")),
                    e(s(repo, "default_branch")),
                    e(s(repo, "role")),
                );
                continue;
            }
            body += &format!(
                "<tr class=\"{}\"><td><a class=\"repo\" href=\"{}\">{}</a><small>{}.git</small><a class=\"repo-details\" href=\"/repositories?selected={}&amp;after={}&amp;search={}&amp;state={}\">Details</a></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                if selected.is_some_and(|s| s["id"] == repo["id"]) {
                    "selected"
                } else {
                    ""
                },
                e(&direct),
                e(s(repo, "name")),
                e(s(repo, "clone_name")),
                q(id),
                q(param(p, "after")),
                q(search),
                q(state),
                badge(state),
                e(&s(repo, "role").replace('_', " ")),
                bytes(&repo["measured_bytes"])
            );
        }
        body += "</tbody></table></div>";
        if b.admin() || data["next_after"].is_string() {
            body += &pagination(
                &format!("/repositories?search={}&state={}", q(search), q(state)),
                &data,
                if b.admin() {
                    "Up to 100 repositories per page. Storage is the last measured allocation."
                } else {
                    "Up to 100 repositories per page."
                },
            );
        }
        if b.admin()
            && let Some(repo) = selected
        {
            body += "</div>";
            body += &summary(repo);
            body += "</div>";
        }
    }
    if selected.is_none() && data["next_after"].is_string() {
        body += &pagination(
            &format!("/repositories?search={}&state={}", q(search), q(state)),
            &data,
            "Continue to the next page even if this page has no accessible repositories.",
        );
    }
    body += "</div>";
    Ok(shell(b, "Repositories", "/repositories", &body))
}
fn repo_tab(href: &str, label: &str, current: bool) -> String {
    format!(
        "<a href=\"{}\" {}>{}</a>",
        e(href),
        if current { "aria-current=\"page\"" } else { "" },
        e(label)
    )
}
fn repo_tabs(repo: &Value, active: &str, branch: &str) -> String {
    let id = s(repo, "id");
    let state = s(repo, "state");
    let mut links = String::new();
    let branch_param = if branch.is_empty() {
        String::new()
    } else {
        format!("&branch={}", q(branch))
    };
    if ["active", "archived"].contains(&state) {
        links += &repo_tab(
            &format!("/browse?id={id}{branch_param}"),
            "Code",
            active == "code",
        );
        links += &repo_tab(
            &format!("/browse?id={id}&history=true{branch_param}"),
            "Commits",
            active == "commits",
        );
    }
    links += &repo_tab(
        &format!("/repository?id={id}{branch_param}"),
        if repo["can_manage"] == true {
            "Settings"
        } else {
            "Details"
        },
        active == "settings",
    );
    format!("<nav class=\"repo-tabs\" aria-label=\"Repository sections\">{links}</nav>")
}
fn repo_meta(repo: &Value) -> String {
    format!(
        "<span class=\"repo-meta\">{}<span>Your access: <strong>{}</strong></span></span>",
        badge(s(repo, "state")),
        e(&s(repo, "role").replace('_', " "))
    )
}
fn repo_heading(name: &str, repo: &Value, actions: &str) -> String {
    format!(
        "<div class=\"heading repo-heading\"><div class=\"repo-heading-main\"><h1>{}</h1>{}</div><div class=\"actions\">{actions}</div></div>",
        e(name),
        repo_meta(repo)
    )
}
fn repo_help(repo: &Value) -> &'static str {
    if repo["barrier"].is_string() {
        "An operation is restricting Git access. Check its progress before making another change."
    } else if s(repo, "state") == "archived" {
        "Archived repositories allow reads and block writes."
    } else if s(repo, "state") == "deleted" {
        "Deleted repositories block Git access and retain their data."
    } else {
        "Git access follows current keys and permissions."
    }
}
fn summary(repo: &Value) -> String {
    let id = s(repo, "id");
    let direct = if ["active", "archived"].contains(&s(repo, "state")) {
        format!("/browse?id={}", q(id))
    } else {
        format!("/repository?id={}", q(id))
    };
    format!(
        "<aside class=\"panel\" id=\"repository-summary\"><h2><a class=\"summary-name\" href=\"{}\">{}</a></h2>{}<dl class=\"details\"><dt>Your access</dt><dd>{}</dd><dt>Default branch</dt><dd>{}</dd><dt>Storage used</dt><dd>{}</dd><dt>Quota</dt><dd>{}</dd></dl><span class=\"help\">SSH clone URL</span><code class=\"clone\" id=\"clone-url\">{}</code><button data-copy type=\"button\">Copy URL</button>{}<p class=\"help\">{}</p></aside>",
        e(&direct),
        e(s(repo, "name")),
        badge(s(repo, "state")),
        e(&s(repo, "role").replace('_', " ")),
        e(s(repo, "default_branch")),
        bytes(&repo["measured_bytes"]),
        bytes(&repo["quota_bytes"]),
        e(s(repo, "ssh_url")),
        link(
            &format!("/repository?id={}", q(s(repo, "id"))),
            if repo["can_manage"] == true {
                "Manage repository"
            } else {
                "Repository details"
            },
            "",
        ),
        repo_help(repo)
    )
}
fn repository_details(repo: &Value) -> String {
    format!(
        "<aside class=\"panel\" id=\"repository-summary\"><dl class=\"details\"><dt>Default branch</dt><dd>{}</dd><dt>Storage used</dt><dd>{}</dd><dt>Quota</dt><dd>{}</dd></dl><p class=\"help\">{}</p></aside>",
        e(s(repo, "default_branch")),
        bytes(&repo["measured_bytes"]),
        bytes(&repo["quota_bytes"]),
        repo_help(repo)
    )
}
fn new_repository(b: &Browser) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let mut body = heading(
        "New repository",
        "Create a private repository with a stable clone address.",
        "",
    );
    body += &form(b, "create_repository", None, &[]);
    body += &input("Display name", "name", "", "text", true);
    body += &input("Clone name (optional)", "clone_name", "", "text", false);
    body += "<p class=\"help\">Use lowercase letters, digits and hyphens. Leave blank to derive the clone name from the display name.</p>";
    body += &input("Default branch", "default_branch", "main", "text", true);
    body += &submit("Create repository", false);
    body += &format!(
        "<section class=\"section\"><h2>Bringing an existing repository?</h2><p>Copy branches, tags and history from a public or private HTTPS Git host.</p>{}</section>",
        link("/repositories/import", "Import from URL", "")
    );
    Ok(shell(b, "New repository", "/repositories", &body))
}
fn import_repository(b: &Browser, p: &Params) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let retry = param(p, "retry");
    let mut body = heading(
        "Import from URL",
        "Bring an existing Git repository to cpgit.",
        "",
    );
    if retry.is_empty() {
        body += &form(b, "import_url", None, &[]);
        body += "<label>HTTPS clone URL<input name=\"source_url\" type=\"url\" required maxlength=\"2048\" placeholder=\"https://github.com/owner/repository.git\" spellcheck=\"false\" autocomplete=\"off\"></label>";
        body += "<p class=\"help\">Use the clone URL from any public HTTPS Git host. Redirects and private-network addresses are blocked.</p>";
        body += &input("Display name", "name", "", "text", true);
        body += &input("Clone name (optional)", "clone_name", "", "text", false);
        body += "<p class=\"help\">Leave blank to derive a clone name from the display name.</p>";
    } else {
        ensure!(crate::valid_id(retry), "invalid_input");
        let op = b.get(&format!("/v1/operations/{retry}"))?;
        ensure!(
            s(&op, "kind") == "url-import" && s(&op, "status") == "failed",
            "conflict"
        );
        let repo = b.get(&format!("/v1/repositories/{}", s(&op, "repository_id")))?;
        body += &format!(
            "<p>Retry the import for <strong>{}</strong> from <code class=\"wrap\">{}</code>. Completed fetches resume from retained data.</p>",
            e(s(&repo, "name")),
            e(s(&op, "source_url"))
        );
        body += &form(
            b,
            "retry_url",
            repo["version"].as_i64(),
            &[("operation", retry)],
        );
    }
    body += &format!(
        "<details class=\"import-credentials\" {}><summary>Private repository (optional)</summary><div class=\"credential-fields\"><p class=\"help\">Use a temporary token with read-only access to this repository. Revoke it after import. Credentials are held in memory for this attempt and are never saved with the repository.</p>",
        if retry.is_empty() { "" } else { "open" }
    );
    body += &input("Source username", "username", "", "text", false);
    body += "<label>Read-only access token<input name=\"token\" type=\"password\" autocomplete=\"new-password\" spellcheck=\"false\" maxlength=\"8192\"></label></div></details><p class=\"help\">Copies branches, tags and Git history. Issues, pull requests, CI settings and submodule contents stay at the source. LFS repositories need a separate data decision.</p>";
    body += &submit(
        if retry.is_empty() {
            "Import repository"
        } else {
            "Retry import"
        },
        false,
    );
    body += &format!(
        "<section class=\"section\"><h2>Restoring a cpgit export?</h2><p>Use the bundle and manifest from an earlier export.</p>{}</section>",
        link("/repositories/import/bundle", "Import a bundle", "")
    );
    Ok(shell(b, "Import from URL", "/repositories", &body))
}
fn import_bundle(b: &Browser, p: &Params) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let mut body = format!(
        "{}<p>Choose a self-contained Git bundle and its cpgit manifest. The service verifies the checksum, refs and native Git integrity before publishing a new repository.</p><p class=\"help\">Imports never overwrite an existing repository. Plain Git bundles need a matching manifest prepared with the CLI.</p><form method=\"post\" action=\"/actions\" class=\"form\" id=\"import-form\">{}{}{}{}<label>Git bundle<input id=\"bundle\" type=\"file\" required></label><label>Manifest JSON<input id=\"manifest\" type=\"file\" accept=\"application/json,.json\" required></label>{}<noscript><p>Browser imports require JavaScript. Use the CLI to stage and import a bundle without it.</p></noscript><p id=\"import-status\" role=\"status\"></p><button type=\"submit\" class=\"primary\">Upload and import</button></form>",
        heading(
            "Import a bundle",
            "Import into a new private repository.",
            ""
        ),
        hidden("csrf", &crate::web_auth::csrf(&b.session)),
        hidden("action", "import_repository"),
        hidden("idempotency_key", &crate::id()),
        hidden(
            "upload_id",
            if param(p, "upload").is_empty() {
                ""
            } else {
                ensure!(crate::valid_id(param(p, "upload")), "invalid_input");
                param(p, "upload")
            }
        ),
        input("Clone name (optional)", "clone_name", "", "text", false)
    );
    let uploads = b.get(&format!("/v1/web-uploads?after={}", q(param(p, "after"))))?;
    if !items(&uploads).is_empty() {
        body += "<section class=\"section\"><h2>Retained uploads</h2><p class=\"help\">Partial uploads retain their bytes. Resume with the same bundle and manifest; inactive uploads release their temporary admission reservation after five minutes.</p><div class=\"table-scroll\"><table><thead><tr><th>Repository</th><th>Received</th><th>Action</th></tr></thead><tbody>";
        for u in items(&uploads) {
            let id = s(u, "id");
            let controls = if u["finished"] == true {
                format!(
                    "{}{}",
                    form(b, "import_repository", None, &[("upload_id", id)]),
                    submit("Import uploaded bundle", false)
                )
            } else {
                link(
                    &format!("/repositories/import/bundle?upload={id}"),
                    "Resume upload",
                    "",
                )
            };
            body += &format!(
                "<tr><td>{}</td><td>{} of {}</td><td>{controls}</td></tr>",
                e(s(&u["manifest"], "name")),
                bytes(&u["received_bytes"]),
                bytes(&u["expected_bytes"])
            );
        }
        body += "</tbody></table></div></section>";
    }
    body += &pagination(
        "/repositories/import/bundle",
        &uploads,
        "Only your retained uploads are listed. Consumed uploads follow their import operation.",
    );
    Ok(shell(b, "Import a bundle", "/repositories", &body))
}
fn repository(b: &Browser, p: &Params) -> Result<String> {
    let id = uid(p, "id")?;
    let repo = b.get(&format!("/v1/repositories/{id}"))?;
    let manage = repo["can_manage"] == true;
    let mut body = repo_heading(
        s(&repo, "name"),
        &repo,
        &link("/repositories", "All repositories", ""),
    );
    body += &repo_tabs(&repo, "settings", param(p, "branch"));
    body += &repository_details(&repo);
    if !manage {
        return Ok(shell(b, s(&repo, "name"), "/repositories", &body));
    }
    let version = repo["version"].as_i64();
    if !["deleted", "purged"].contains(&s(&repo, "state")) {
        body += "<section class=\"section\"><h2>General</h2>";
        body += &form(b, "update_repository", version, &[("repository", &id)]);
        body += &input("Display name", "name", s(&repo, "name"), "text", true);
        body += &input(
            "Clone name",
            "clone_name",
            s(&repo, "clone_name"),
            "text",
            true,
        );
        body += "<p class=\"help\">Changing the clone name retires the old named address. UUID access remains unchanged.</p>";
        body += &input(
            "Default branch",
            "default_branch",
            s(&repo, "default_branch"),
            "text",
            true,
        );
        if b.admin() {
            body += &input(
                "Repository quota in bytes",
                "quota_bytes",
                &repo["quota_bytes"].to_string(),
                "number",
                true,
            )
        }
        body += &submit("Save repository", false);
        body += "</section>";
        let memberships = b.get(&format!("/v1/repositories/{id}/memberships"))?;
        let candidates = b.get(&format!(
            "/v1/repositories/{id}/member-candidates?after={}",
            q(param(p, "people_after"))
        ))?;
        body += "<section class=\"section\"><h2>People with access</h2><p class=\"help\">Reader can clone; writer can push; repository admin can manage settings and access. No membership means no access.</p><div class=\"table-scroll\"><table><thead><tr><th>Person</th><th>Role</th><th>Action</th></tr></thead><tbody>";
        for m in items(&memberships) {
            let user = s(m, "user_id");
            let label = s(m, "display_name");
            body += &format!(
                "<tr><td>{}</td><td>{}</td><td>{}<button type=\"submit\">Remove access</button></form></td></tr>",
                e(label),
                e(s(m, "role")),
                form(
                    b,
                    "remove_member",
                    version,
                    &[("repository", &id), ("user", user)]
                )
            );
        }
        body += "</tbody></table></div>";
        body += &form(b, "add_member", version, &[("repository", &id)]);
        body += "<label>Add person<select name=\"user\" required><option value=\"\">Choose a person</option>";
        for u in items(&candidates) {
            body += &format!(
                "<option value=\"{}\">{}</option>",
                e(s(u, "id")),
                e(s(u, "display_name"))
            )
        }
        body += "</select></label><label>Role<select name=\"role\"><option value=\"reader\">Reader</option><option value=\"writer\">Writer</option><option value=\"admin\">Repository admin</option></select></label>";
        body += &submit("Add or update access", false);
        if candidates["next_after"].is_string() {
            body += &link(
                &format!(
                    "/repository?id={id}&people_after={}",
                    q(s(&candidates, "next_after"))
                ),
                "More people",
                "",
            );
        }
        body += "</section>";
    }
    body += "<section class=\"section\"><h2>Import and export</h2><p>Exports are portable Git bundles and manifests. They do not include permissions or credentials.</p>";
    if ["active", "archived"].contains(&s(&repo, "state")) {
        body += &form(b, "export", version, &[("repository", &id)]);
        body += &submit("Create export", false)
    }
    body += "</section><section class=\"section\"><h2>Lifecycle</h2><p>Archive blocks writes. Delete blocks all Git access and retains the repository’s data. Restore returns a deleted repository to archived.</p><div class=\"actions\">";
    for (state, action, label) in [
        ("active", "archive", "Archive repository"),
        ("archived", "unarchive", "Unarchive repository"),
        ("active", "delete", "Delete repository"),
        ("archived", "delete", "Delete repository"),
        ("deleted", "restore", "Restore to archived"),
    ] {
        if s(&repo, "state") == state {
            body += &link(
                &format!("/confirm?action={action}&repository={id}"),
                label,
                if action == "delete" { "danger" } else { "" },
            )
        }
    }
    body += "</div></section>";
    if b.admin() && s(&repo, "state") != "purged" {
        body += "<section class=\"section\"><h2>Permanent purge</h2><p>Permanently removes this repository’s retained Git data and related artifacts. This cannot be undone.</p>";
        body += &link(
            &format!("/confirm?action=purge&repository={id}"),
            "Permanently purge repository",
            "danger",
        );
        body += "</section>";
    }
    body += &format!(
        "<section class=\"section\"><h2>History</h2><div class=\"actions\">{}{}</div></section>",
        link(
            &format!("/operations?repository={id}"),
            "View repository jobs",
            ""
        ),
        link(
            &format!("/audit?repository={id}"),
            "View repository audit log",
            ""
        )
    );
    Ok(shell(b, s(&repo, "name"), "/repositories", &body))
}
fn keys(b: &Browser, p: &Params) -> Result<String> {
    let selected = b.admin() && !param(p, "user").is_empty();
    let user = if selected {
        uid(p, "user")?
    } else {
        b.user().into()
    };
    let selected_user = if selected {
        Some(b.get(&format!("/v1/users/{user}"))?)
    } else {
        None
    };
    let data = b.get(&format!(
        "/v1/users/{user}/keys?after={}",
        q(param(p, "after"))
    ))?;
    let title = selected_user
        .as_ref()
        .map(|u| format!("SSH keys for {}", s(u, "display_name")))
        .unwrap_or_else(|| "SSH keys".into());
    let actions = if selected {
        link("/users", "Back to Users", "")
    } else {
        String::new()
    };
    let mut body = heading(
        &title,
        "Personal keys authorize native Git over SSH.",
        &actions,
    );
    if items(&data).is_empty() {
        body += &empty(
            "No SSH keys",
            "Add a personal public key to use Git repositories you can access.",
            "",
        )
    } else {
        body += "<div class=\"table-scroll\"><table><thead><tr><th>Label</th><th>Fingerprint</th><th>State</th><th>Action</th></tr></thead><tbody>";
        for k in items(&data) {
            let revoked = !k["revoked_at"].is_null();
            body += &format!(
                "<tr><td>{}</td><td class=\"code\">{}</td><td>{}</td><td>{}</td></tr>",
                e(s(k, "label")),
                e(s(k, "fingerprint")),
                badge(if revoked { "revoked" } else { "active" }),
                if revoked {
                    String::new()
                } else {
                    link(
                        &format!("/confirm?action=revoke_key&key={}&user={user}", s(k, "id")),
                        "Revoke",
                        "danger",
                    )
                }
            );
        }
        body += "</tbody></table></div>";
    }
    body += &pagination(
        &format!("/keys?user={user}"),
        &data,
        "Revoked fingerprints remain reserved permanently.",
    );
    if !param(p, "revoked_key").is_empty() {
        let key = uid(p, "revoked_key")?;
        let status = b.get(&format!("/v1/keys/{key}"))?;
        body += &format!(
            "<p class=\"notice\">New access is blocked. Outstanding affected Git sessions: {}. {}</p>",
            status["enforcement"]["outstanding_sessions"],
            if status["enforcement"]["all_affected_sessions_ended"] == true {
                "All affected sessions have ended."
            } else {
                "Refresh this page to check when they have ended."
            }
        );
    }
    body += "<section class=\"section\"><h2>Add SSH key</h2>";
    body += &form(b, "add_key", None, &[("user", &user)]);
    body += &input("Key label", "label", "", "text", true);
    body += "<label>Public key<textarea name=\"public_key\" required spellcheck=\"false\" placeholder=\"ssh-ed25519 …\"></textarea></label><p class=\"help\">Ed25519 or RSA with at least 3072 bits. Paste one public key; never a private key or authorized_keys options. Revoked fingerprints remain reserved.</p>";
    body += &submit("Add SSH key", false);
    body += "</section>";
    Ok(shell(
        b,
        &title,
        if selected { "/users" } else { "/keys" },
        &body,
    ))
}
fn users(b: &Browser, p: &Params) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let include_disabled = param(p, "include_disabled") == "true";
    let data = b.get(&format!(
        "/v1/users?{}after={}",
        if include_disabled {
            ""
        } else {
            "access=enabled&"
        },
        q(param(p, "after"))
    ))?;
    let state = if include_disabled {
        "include_disabled=true&amp;"
    } else {
        ""
    };
    let mut body = heading(
        "Users",
        "Manage accounts, email sign-in and access.",
        &link("/users/new", "New user", "primary"),
    );
    body += match param(p, "notice") {
        "created" => "<p class=\"notice\" role=\"status\">User created.</p>",
        "invitation_sent" => {
            "<p class=\"notice\" role=\"status\">User created. Invitation email accepted for delivery.</p>"
        }
        "invitation_failed" => {
            "<p class=\"notice warning\" role=\"alert\">User created, but the invitation email could not be sent. The account is ready. Ask the user to sign in directly.</p>"
        }
        "invitation_busy" => {
            "<p class=\"notice warning\" role=\"alert\">User created, but the invitation email was not sent because the mail queue is busy. Ask the user to sign in directly.</p>"
        }
        "invitation_unconfirmed" => {
            "<p class=\"notice warning\" role=\"alert\">User created. The mail server hasn’t confirmed the invitation yet. The user can sign in directly.</p>"
        }
        _ => "",
    };
    if items(&data).is_empty() {
        body += &empty(
            "No accounts on this page",
            "Continue to another page if available, or create a new user.",
            "",
        );
    } else {
        body += "<div class=\"table-scroll user-directory\"><table><thead><tr><th>User</th><th>Access</th><th>Service role</th><th>State</th><th>Actions</th></tr></thead><tbody>";
        for u in items(&data) {
            let id = s(u, "id");
            let mut credentials = Vec::new();
            if let Some(email) = u["email"].as_str() {
                credentials.push(e(email));
            }
            if u["has_ssh_key"] == true {
                credentials.push("SSH key".into());
            }
            if u["has_api_token"] == true {
                credentials.push("API token".into());
            }
            let access = if credentials.is_empty() {
                if u["enabled"] == true {
                    "No credentials"
                } else {
                    "Not enrolled"
                }
                .into()
            } else {
                credentials.join("<br>")
            };
            body += &format!(
                "<tr><td><a href=\"/users?{state}id={id}#edit-user\">{}</a>{}<small>{}</small></td><td>{}</td><td>{}</td><td>{}</td><td><a href=\"/keys?user={id}\">SSH keys</a></td></tr>",
                e(s(u, "display_name")),
                if id == b.user() {
                    " <span class=\"badge\">You</span>"
                } else {
                    ""
                },
                short(id),
                access,
                if u["service_admin"] == true {
                    "Service admin"
                } else {
                    "User"
                },
                badge(if u["enabled"] == true {
                    "enabled"
                } else {
                    "disabled"
                })
            );
        }
        body += "</tbody></table></div>";
    }
    if data["next_after"].is_string() {
        body += &pagination(
            if include_disabled {
                "/users?include_disabled=true"
            } else {
                "/users"
            },
            &data,
            "100 accounts per page",
        );
    }
    body += if include_disabled {
        "<p class=\"footer-note\"><a href=\"/users\">Hide disabled users</a></p>"
    } else {
        "<p class=\"footer-note\"><a href=\"/users?include_disabled=true\">Show disabled users</a></p>"
    };
    if !param(p, "id").is_empty() {
        let id = uid(p, "id")?;
        let user = b.get(&format!("/v1/users/{id}"))?;
        body += "<section class=\"section\" id=\"edit-user\"><h2>Edit user</h2>";
        let mut extra = vec![("user", id.as_str())];
        if include_disabled {
            extra.push(("include_disabled", "true"));
        }
        body += &form(b, "update_user", user["version"].as_i64(), &extra);
        body += &input(
            "Display name",
            "display_name",
            s(&user, "display_name"),
            "text",
            true,
        );
        body += &input(
            "Email for one-time sign-in codes",
            "email",
            s(&user, "email"),
            "email",
            user["email"].is_string(),
        );
        if !user["email"].is_string() {
            body += "<p class=\"help\">Leave blank to keep this user without email sign-in.</p>";
        }
        if id != b.user() {
            body += &format!(
                r#"<label class="checkbox"><input type="checkbox" name="enabled" {}>Account enabled</label>
                <div><label class="checkbox"><input type="checkbox" name="service_admin" {}>Service administrator</label>
                <p class="help">Service administrators can manage every user, including other administrators, and access every repository.</p></div>"#,
                if user["enabled"] == true {
                    "checked"
                } else {
                    ""
                },
                if user["service_admin"] == true {
                    "checked"
                } else {
                    ""
                },
            );
        }
        body += r#"<p class="help">Saving ends this user’s browser sessions and keeps their SSH keys and repository memberships.</p>"#;
        body += &submit("Save user", false);
        body += "</section>";
    }
    Ok(shell(b, "Users", "/users", &body))
}
fn new_user(b: &Browser) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let mut body = heading(
        "New user",
        "If this person already uses SSH, add their email to the existing user instead.",
        "",
    );
    body += &form(b, "create_user", None, &[]);
    body += &input("Display name", "display_name", "", "text", true);
    body += &input("Email address", "email", "", "email", true);
    body += r#"<div><label class="checkbox"><input type="checkbox" name="invite">Send invitation email</label>
        <p class="help">The user can confirm their email and sign in with a single-use link. It expires in one hour.</p></div>
        <div class="actions"><button type="submit" class="primary">Create user</button>"#;
    body += &link("/users", "Cancel", "");
    body += "</div></form>";
    Ok(shell(b, "New user", "/users", &body))
}
fn operations(b: &Browser, p: &Params) -> Result<String> {
    let status = param(p, "status");
    let mut base = "/operations?".to_owned();
    let mut scope = String::new();
    let mut actions = String::new();
    let (title, section) = if p.contains_key("repository") {
        let id = uid(p, "repository")?;
        let repo = b.get(&format!("/v1/repositories/{id}"))?;
        ensure!(repo["can_manage"] == true, "not_found");
        base += &format!("repository={id}&");
        scope = format!("repository_id={id}&");
        actions += &link(&format!("/repository?id={id}"), "Back to settings", "");
        (format!("Jobs for {}", s(&repo, "name")), "/repositories")
    } else {
        ("Jobs".to_owned(), "/status")
    };
    let current = format!("{base}status={}", q(status));
    actions += &link(&current, "Refresh", "");
    let data = b.get(&format!(
        "/v1/operations?{scope}status={}&after={}",
        q(status),
        q(param(p, "after"))
    ))?;
    let mut body = heading(
        &title,
        "Check progress and results for imports, exports and other repository changes.",
        &actions,
    );
    body += "<nav class=\"actions\" aria-label=\"Operation status\">";
    for value in ["", "pending", "running", "failed", "completed"] {
        body += &link(
            &format!("{base}status={value}"),
            if value.is_empty() { "All" } else { value },
            "",
        );
    }
    body += "</nav>";
    if items(&data).is_empty() {
        body += &empty(
            "No accessible operations on this page",
            "Creation, import, export and lifecycle actions appear here. Continue to another page if available.",
            "",
        )
    } else {
        body += if scope.is_empty() {
            "<div class=\"table-scroll\"><table><thead><tr><th>Operation</th><th>Repository</th><th>Phase</th><th>State</th></tr></thead><tbody>"
        } else {
            "<div class=\"table-scroll\"><table><thead><tr><th>Job</th><th>Phase</th><th>State</th></tr></thead><tbody>"
        };
        for op in items(&data) {
            let repository = if scope.is_empty() {
                format!(r#"<td class="code">{}</td>"#, short(s(op, "repository_id")))
            } else {
                String::new()
            };
            body += &format!(
                "<tr><td><a href=\"/operation?id={}\">{}</a><small>{}</small></td>{repository}<td>{}</td><td>{}</td></tr>",
                s(op, "id"),
                e(s(op, "kind")),
                short(s(op, "id")),
                e(s(op, "phase")),
                badge(s(op, "status"))
            );
        }
        body += "</tbody></table></div>";
    }
    body += &pagination(
        &current,
        &data,
        "An accepted request remains pending until its operation reports completed.",
    );
    Ok(shell(b, &title, section, &body))
}
fn operation(b: &Browser, p: &Params) -> Result<String> {
    let id = uid(p, "id")?;
    let op = b.get(&format!("/v1/operations/{id}"))?;
    let mut body = heading(
        "Operation details",
        "A request being accepted does not mean the work has completed.",
        &link(&format!("/operation?id={id}"), "Refresh", ""),
    );
    body += &format!(
        "<div class=\"panel\">{}<dl class=\"details\"><dt>Kind</dt><dd>{}</dd><dt>Phase</dt><dd>{}</dd><dt>Operation ID</dt><dd class=\"code\">{id}</dd></dl></div>",
        badge(s(&op, "status")),
        e(s(&op, "kind")),
        e(s(&op, "phase"))
    );
    if ["pending", "running"].contains(&s(&op, "status")) {
        body += "<p class=\"notice\" data-operation-pending>This operation is still in progress. This page refreshes every five seconds.</p>";
    }
    if s(&op, "status") == "failed" {
        let explanation = match s(&op, "error") {
            "source_credentials_required" => {
                "The fetch was interrupted or its credentials expired. Retry with a fresh read-only token for a private source."
            }
            "source_address_blocked" => {
                "The source resolves to a private or special-purpose address. Import requires a publicly reachable HTTPS Git host."
            }
            "source_authorization_changed" => {
                "The requesting administrator’s access changed during this import. A current service administrator can review and retry it."
            }
            "source_fetch_failed" => {
                "The source fetch could not finish. Check its canonical clone URL, read permissions, TLS certificate and import limits. Redirects are not followed."
            }
            "source_worker_unavailable" => {
                "The isolated fetch worker is unavailable. Ask the administrator to check its socket and service before retrying."
            }
            _ => "Inspect the operation error and storage status before retrying.",
        };
        if s(&op, "kind") == "url-import" {
            body += &format!("<p class=\"notice danger-note\">{explanation}</p>");
        }
        if s(&op, "kind") == "url-import" && b.admin() {
            body += &format!(
                "<section class=\"section\"><h2>Retry this import</h2><p>Check the source clone URL, read permissions and available storage. For a private source, enter a fresh read-only token. The existing repository name and retained fetch data are preserved.</p>{}</section>",
                link(
                    &format!("/repositories/import?retry={id}"),
                    "Retry import",
                    "primary"
                )
            );
        }
        body += &format!(
            "<p class=\"notice danger-note\">The operation failed: {}. Ask the administrator to inspect the cause. Do not treat a replayed request as a completed operation.</p>",
            e(s(&op, "error"))
        );
    }
    if s(&op, "kind") == "export" && s(&op, "status") == "completed" && !op["artifact"].is_null() {
        body += &format!(
            "<section class=\"section\"><h2>Download export</h2><p>Download both files. The manifest includes the bundle checksum and refs; access is checked again for each download chunk.</p><div class=\"actions\">{}{}</div></section>",
            link(
                &format!("/downloads/{id}/bundle"),
                "Download Git bundle",
                "primary"
            ),
            link(
                &format!("/downloads/{id}/manifest"),
                "Download manifest",
                ""
            )
        );
    }
    if let Some(repo) = op["repository_id"].as_str() {
        body += &link(&format!("/repository?id={repo}"), "View repository", "");
        body += &link(
            &format!("/audit?repository={repo}"),
            "Inspect repository audit",
            "",
        );
    }
    if s(&op, "status") == "failed" && s(&op, "kind") != "url-import" {
        body += "<p class=\"notice\">Check free space/inodes, the mounted volume and file ownership. After fixing the cause, the local operator can stop Git workers and run <code>gitsvc recover --workers-stopped retry OPERATION_UUID</code>. A failed purge keeps access blocked; retry resumes its existing irreversible intent. Do not clear its barrier or remove unknown files.</p>";
    }
    Ok(shell(b, "Operation details", "/status", &body))
}
fn audit(b: &Browser, p: &Params) -> Result<String> {
    let repo = param(p, "repository");
    if !repo.is_empty() {
        ensure!(crate::valid_id(repo), "invalid_input")
    } else {
        ensure!(b.admin(), "forbidden")
    };
    let after = param(p, "after");
    let after = if after.is_empty() { "0" } else { after };
    ensure!(after.parse::<u64>().is_ok(), "invalid_input");
    let data = b.get(&format!(
        "/v1/audit-events?after={after}{}",
        if repo.is_empty() {
            String::new()
        } else {
            format!("&repository_id={repo}")
        }
    ))?;
    let mut body = heading(
        "Audit log",
        "Recorded policy actions and observed Git outcomes.",
        "",
    );
    body += "<div class=\"table-scroll\"><table class=\"wide\"><thead><tr><th>Event</th><th>Time (UTC)</th><th>Actor</th><th>Target</th><th>Result</th></tr></thead><tbody>";
    for event in items(&data) {
        body += &format!(
            "<tr><td>{}<small>Event {}</small></td><td>{}</td><td class=\"code\">{}</td><td class=\"code\">{}</td><td>{}</td></tr>",
            e(s(event, "action")),
            event["id"],
            timestamp(&event["timestamp"]),
            short(s(event, "actor")),
            short(s(event, "target")),
            e(s(event, "result"))
        );
    }
    body += "</tbody></table></div>";
    body += &pagination(
        &format!("/audit?repository={repo}"),
        &data,
        "Audit records distinguish requested, confirmed and reconciled outcomes.",
    );
    Ok(shell(b, "Audit log", "/audit", &body))
}
fn storage(b: &Browser) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let data = b.get("/v1/storage")?;
    let mut body = heading(
        "Storage",
        "Inspect capacity and admission safeguards.",
        &link("/storage", "Refresh", ""),
    );
    if data["safe"] != true {
        body += "<p class=\"notice warning\">Storage admission is paused. Free bytes, inodes or reservations are below the configured safety boundary. The measurements below remain available for diagnosis.</p>";
    }
    body += "<div class=\"panel\"><dl class=\"details\">";
    for (key, label) in [
        ("total_bytes", "Volume capacity"),
        ("free_bytes", "Free space"),
        ("floor_bytes", "Required free-space floor"),
        ("reserved_bytes", "Reserved capacity"),
    ] {
        body += &format!("<dt>{label}</dt><dd>{}</dd>", bytes(&data[key]));
    }
    body += &format!(
        "<dt>Free inodes</dt><dd>{}</dd><dt>Hard boundary asserted</dt><dd>{}</dd></dl></div><p class=\"notice\">Application quotas are admission safeguards. The installer must verify the actual filesystem or project quota. Archive and delete retain bytes.</p>",
        data["free_inodes"],
        if data["hard_boundary_confirmed"] == true {
            "Yes"
        } else {
            "No"
        }
    );
    Ok(shell(b, "Storage", "/storage", &body))
}
fn settings(b: &Browser) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let ready = b.get("/v1/health/ready")?;
    let body = format!(
        "{}<div class=\"panel\"><dl class=\"details\"><dt>Public web origin</dt><dd>{}</dd><dt>Web mode</dt><dd>{}</dd><dt>Daemon ready</dt><dd>{}</dd><dt>Git sessions</dt><dd>{}</dd><dt>Policy revision</dt><dd>{}</dd></dl></div><section class=\"section\"><h2>Installation configuration</h2><p>Listener, HTTPS and private email delivery settings are managed by the server operator. Browser users cannot read SMTP credentials, certificate keys or operator tokens.</p><p class=\"help\">To recover email sign-in, the operator can enroll the correct email on the existing identity through the local authenticated CLI. Do not create a duplicate account to recover access.</p></section>",
        heading(
            "Settings",
            "Installation status and operator-managed configuration.",
            ""
        ),
        e(&b.cfg.public_origin),
        if b.cfg.automatic_https {
            "Automatic HTTPS"
        } else {
            "Local HTTP behind proxy"
        },
        if ready["ready"] == true { "Yes" } else { "No" },
        ready["sessions"],
        ready["policy_revision"]
    );
    Ok(shell(b, "Settings", "/settings", &body))
}
fn confirm(b: &Browser, p: &Params) -> Result<String> {
    let action = param(p, "action");
    if action == "revoke_key" {
        let id = uid(p, "key")?;
        let key = b.get(&format!("/v1/keys/{id}"))?;
        let user = s(&key, "user_id");
        let mut body = heading(
            "Revoke SSH key",
            "This fingerprint will remain reserved permanently.",
            "",
        );
        body += &format!(
            "<p>Revoke <strong>{}</strong>?</p><p class=\"code\">{}</p><p>New Git access is blocked when policy commits. Existing sessions may still need to end; completed transfers cannot be recalled.</p>",
            e(s(&key, "label")),
            e(s(&key, "fingerprint"))
        );
        body += &form(b, "revoke_key", None, &[("key", &id), ("user", user)]);
        body += &submit("Revoke key", true);
        body += &link(&format!("/keys?user={user}"), "Cancel", "");
        return Ok(shell(b, "Revoke key", "/keys", &body));
    }
    ensure!(
        ["archive", "unarchive", "delete", "restore", "purge"].contains(&action),
        "not_found"
    );
    if action == "purge" {
        ensure!(b.admin(), "forbidden")
    };
    let repo = uid(p, "repository")?;
    let data = b.get(&format!("/v1/repositories/{repo}"))?;
    ensure!(data["can_manage"] == true, "forbidden");
    let title = match action {
        "archive" => "Archive repository",
        "unarchive" => "Unarchive repository",
        "delete" => "Delete repository",
        "restore" => "Restore to archived",
        _ => "Permanently purge repository",
    };
    let mut body = heading(title, s(&data, "name"), "");
    body += match action {
        "purge" => {
            "<p class=\"notice danger-note\">This permanently removes the retained repository data and related artifacts. It cannot be restored. The repository ID and clone names remain reserved. This is not secure media erasure and cannot recall existing clones or exports.</p>"
        }
        "delete" => {
            "<p class=\"notice warning\">Git access will be blocked. The repository’s data and name remain retained; restore returns it to archived.</p>"
        }
        "archive" => {
            "<p>Writes will be blocked and active writers drained. Authorized reads remain available.</p>"
        }
        "unarchive" => {
            "<p>Writes will be enabled after the service rechecks current storage and policy.</p>"
        }
        _ => {
            "<p>The service will validate retained data and restore this repository to archived. Current keys and memberships apply; unarchive is a separate action.</p>"
        }
    };
    body += &form(
        b,
        action,
        data["version"].as_i64(),
        &[("repository", &repo)],
    );
    if action == "purge" {
        body += &input(
            &format!("Type the exact display name: {}", s(&data, "name")),
            "confirm_name",
            "",
            "text",
            true,
        )
    }
    body += &submit(title, action == "purge" || action == "delete");
    body += &link(&format!("/repository?id={repo}"), "Cancel", "");
    Ok(shell(b, title, "/repositories", &body))
}

pub fn action(b: &Browser, p: &Params) -> Result<String> {
    let action = param(p, "action");
    let idem = param(p, "idempotency_key");
    let version = p
        .get("version")
        .map(|v| v.parse::<i64>())
        .transpose()
        .map_err(|_| anyhow::anyhow!("invalid_input"))?;
    let mut method = "POST";
    let path: String;
    let mut body = json!({});
    let mut destination = "/repositories".to_owned();
    match action {
        "create_repository" => {
            ensure!(b.admin(), "forbidden");
            path = "/v1/repositories".into();
            body = json!({"name":param(p,"name"),"default_branch":param(p,"default_branch")});
            if !param(p, "clone_name").is_empty() {
                body["clone_name"] = json!(param(p, "clone_name"));
            }
        }
        "update_repository" => {
            let repo = uid(p, "repository")?;
            path = format!("/v1/repositories/{repo}");
            method = "PATCH";
            body = json!({"name":param(p,"name"),"clone_name":param(p,"clone_name"),"default_branch":param(p,"default_branch")});
            if b.admin() && !param(p, "quota_bytes").is_empty() {
                body["quota_bytes"] = json!(
                    param(p, "quota_bytes")
                        .parse::<u64>()
                        .map_err(|_| anyhow::anyhow!("invalid_input"))?
                )
            }
            destination = format!("/repository?id={repo}");
        }
        "archive" | "unarchive" | "delete" | "restore" | "purge" | "export" => {
            let repo = uid(p, "repository")?;
            path = format!(
                "/v1/repositories/{repo}/{}",
                if action == "export" {
                    "exports"
                } else {
                    action
                }
            );
            if action == "purge" {
                ensure!(b.admin(), "forbidden");
                body = json!({"confirm_name":param(p,"confirm_name")})
            }
            destination = format!("/repository?id={repo}");
        }
        "create_user" => {
            ensure!(b.admin(), "forbidden");
            let result = b.create_user(
                param(p, "display_name"),
                param(p, "email"),
                p.contains_key("invite"),
            )?;
            let notice = match result["invitation"].as_str() {
                Some("accepted") => "invitation_sent",
                Some("failed") => "invitation_failed",
                Some("busy") => "invitation_busy",
                Some("unconfirmed") => "invitation_unconfirmed",
                _ => "created",
            };
            return Ok(format!("/users?notice={notice}"));
        }
        "update_user" => {
            ensure!(b.admin(), "forbidden");
            let user = uid(p, "user")?;
            path = format!("/v1/users/{user}");
            method = "PATCH";
            body = json!({"display_name":param(p,"display_name")});
            if !param(p, "email").is_empty() {
                body["email"] = json!(param(p, "email"));
            }
            if user != b.user() {
                body["enabled"] = json!(p.contains_key("enabled"));
                body["service_admin"] = json!(p.contains_key("service_admin"));
            }
            destination = if param(p, "include_disabled") == "true" {
                "/users?include_disabled=true".into()
            } else {
                "/users".into()
            };
        }
        "add_key" => {
            let user = uid(p, "user")?;
            path = format!("/v1/users/{user}/keys");
            body = json!({"label":param(p,"label"),"public_key":param(p,"public_key")});
            destination = format!("/keys?user={user}");
        }
        "revoke_key" => {
            let key = uid(p, "key")?;
            let user = uid(p, "user")?;
            path = format!("/v1/keys/{key}/revoke");
            destination = format!("/keys?user={user}&revoked_key={key}");
        }
        "add_member" | "remove_member" => {
            let repo = uid(p, "repository")?;
            let user = uid(p, "user")?;
            let data = b.get(&format!("/v1/repositories/{repo}/memberships"))?;
            let mut members: Vec<_> = items(&data)
                .into_iter()
                .filter(|v| s(v, "user_id") != user)
                .map(|v| json!({"user_id":v["user_id"],"role":v["role"]}))
                .collect();
            if action == "add_member" {
                ensure!(
                    ["reader", "writer", "admin"].contains(&param(p, "role")),
                    "invalid_input"
                );
                members.push(json!({"user_id":user,"role":param(p,"role")}));
            }
            path = format!("/v1/repositories/{repo}/memberships");
            method = "PUT";
            body = json!({"memberships":members});
            destination = format!("/repository?id={repo}");
        }
        "import_url" | "retry_url" => {
            ensure!(b.admin(), "forbidden");
            path = if action == "retry_url" {
                format!("/v1/url-imports/{}/retry", uid(p, "operation")?)
            } else {
                "/v1/url-imports".into()
            };
            body = json!({"username":param(p,"username"),"token":param(p,"token")});
            if action == "import_url" {
                body["source_url"] = json!(param(p, "source_url"));
                body["name"] = json!(param(p, "name"));
                if !param(p, "clone_name").is_empty() {
                    body["clone_name"] = json!(param(p, "clone_name"));
                }
            }
        }
        "import_repository" => {
            ensure!(b.admin(), "forbidden");
            let upload = uid(p, "upload_id")?;
            path = "/v1/imports".into();
            body = json!({"upload_id":upload});
            if !param(p, "clone_name").is_empty() {
                body["clone_name"] = json!(param(p, "clone_name"));
            }
        }
        _ => bail!("not_found"),
    }
    let result = b.request(
        method,
        &path,
        body,
        version,
        if [
            "create_repository",
            "archive",
            "unarchive",
            "delete",
            "restore",
            "purge",
            "export",
            "import_repository",
            "import_url",
            "retry_url",
        ]
        .contains(&action)
        {
            Some(idem)
        } else {
            None
        },
    )?;
    if let Some(op) = result["operation_id"].as_str() {
        return Ok(format!("/operation?id={op}"));
    }
    Ok(destination)
}

const KEYWORDS: &[&str] = &[
    "Self",
    "as",
    "async",
    "await",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "chan",
    "char",
    "class",
    "const",
    "continue",
    "crate",
    "defer",
    "def",
    "default",
    "do",
    "done",
    "double",
    "elif",
    "else",
    "enum",
    "esac",
    "except",
    "export",
    "extern",
    "false",
    "fi",
    "final",
    "finally",
    "float",
    "fn",
    "for",
    "from",
    "func",
    "function",
    "go",
    "if",
    "impl",
    "import",
    "in",
    "include",
    "int",
    "interface",
    "is",
    "lambda",
    "let",
    "local",
    "long",
    "loop",
    "map",
    "match",
    "mod",
    "move",
    "mut",
    "namespace",
    "new",
    "none",
    "not",
    "null",
    "nullptr",
    "or",
    "override",
    "package",
    "pass",
    "private",
    "protected",
    "pub",
    "public",
    "raise",
    "range",
    "readonly",
    "ref",
    "return",
    "select",
    "self",
    "set",
    "short",
    "signed",
    "sizeof",
    "static",
    "string",
    "struct",
    "super",
    "switch",
    "template",
    "then",
    "this",
    "throw",
    "trait",
    "true",
    "try",
    "type",
    "typename",
    "undefined",
    "union",
    "unset",
    "unsigned",
    "use",
    "using",
    "var",
    "virtual",
    "void",
    "volatile",
    "where",
    "while",
    "with",
    "yield",
    "False",
    "None",
    "True",
];
#[derive(Clone, Copy, PartialEq, Eq)]
enum CommentStyle {
    Slash,
    Hash,
    Plain,
}
#[derive(Default)]
struct HighlightState {
    in_block_comment: bool,
}
fn comment_style(path: &str) -> CommentStyle {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let extension = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    if matches!(
        extension,
        "rs" | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "js"
            | "mjs"
            | "cjs"
            | "jsx"
            | "ts"
            | "tsx"
            | "css"
            | "scss"
            | "less"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "php"
            | "cs"
            | "scala"
            | "dart"
            | "json"
    ) {
        CommentStyle::Slash
    } else if matches!(
        extension,
        "py" | "pyi"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "toml"
            | "yaml"
            | "yml"
            | "rb"
            | "pl"
            | "pm"
            | "conf"
            | "cfg"
            | "ini"
            | "tf"
            | "hcl"
            | "nix"
            | "r"
            | "jl"
            | "awk"
            | "sed"
            | "service"
            | "socket"
            | "timer"
            | "desktop"
            | "env"
            | "gitignore"
    ) || matches!(name.as_str(), "dockerfile" | "makefile")
    {
        CommentStyle::Hash
    } else {
        CommentStyle::Plain
    }
}
fn push_escaped(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        _ => out.push(c),
    }
}
fn highlight_line(line: &str, style: CommentStyle, state: &mut HighlightState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let length = chars.len();
    let mut out = String::new();
    let mut i = 0;
    while i < length {
        if state.in_block_comment {
            let start = i;
            while i < length {
                if i + 1 < length && chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    state.in_block_comment = false;
                    break;
                }
                i += 1;
            }
            let segment: String = chars[start..i].iter().collect();
            out.push_str("<span class=\"tok-com\">");
            out.push_str(&e(&segment));
            out.push_str("</span>");
            continue;
        }
        if style == CommentStyle::Slash && chars[i] == '/' && i + 1 < length && chars[i + 1] == '/'
        {
            let segment: String = chars[i..].iter().collect();
            out.push_str("<span class=\"tok-com\">");
            out.push_str(&e(&segment));
            out.push_str("</span>");
            break;
        }
        if style == CommentStyle::Slash && chars[i] == '/' && i + 1 < length && chars[i + 1] == '*'
        {
            let start = i;
            i += 2;
            state.in_block_comment = true;
            while i < length {
                if i + 1 < length && chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    state.in_block_comment = false;
                    break;
                }
                i += 1;
            }
            let segment: String = chars[start..i].iter().collect();
            out.push_str("<span class=\"tok-com\">");
            out.push_str(&e(&segment));
            out.push_str("</span>");
            continue;
        }
        if style == CommentStyle::Hash && chars[i] == '#' {
            let segment: String = chars[i..].iter().collect();
            out.push_str("<span class=\"tok-com\">");
            out.push_str(&e(&segment));
            out.push_str("</span>");
            break;
        }
        let c = chars[i];
        if c == '"' || c == '\'' || c == '`' {
            let quote = c;
            let start = i;
            i += 1;
            while i < length {
                if chars[i] == '\\' && i + 1 < length {
                    i += 2;
                    continue;
                }
                let next = chars[i];
                i += 1;
                if next == quote {
                    break;
                }
            }
            let segment: String = chars[start..i].iter().collect();
            out.push_str("<span class=\"tok-str\">");
            out.push_str(&e(&segment));
            out.push_str("</span>");
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < length && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '.' | '_'))
            {
                i += 1;
            }
            let segment: String = chars[start..i].iter().collect();
            out.push_str("<span class=\"tok-num\">");
            out.push_str(&e(&segment));
            out.push_str("</span>");
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < length && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if KEYWORDS.contains(&word.as_str()) {
                out.push_str("<span class=\"tok-kw\">");
                out.push_str(&e(&word));
                out.push_str("</span>");
            } else {
                out.push_str(&e(&word));
            }
            continue;
        }
        push_escaped(&mut out, c);
        i += 1;
    }
    out
}
fn highlighted_source(text: &str, path: &str) -> String {
    let style = comment_style(path);
    let mut state = HighlightState::default();
    let mut lines = text.split('\n');
    let count = if text.ends_with('\n') {
        text.matches('\n').count().max(1)
    } else {
        text.matches('\n').count() + 1
    };
    let mut html = String::from("<pre class=\"source\" aria-label=\"File source\"><code>");
    for _ in 0..count {
        let line = lines.next().unwrap_or("");
        html.push_str("<span class=\"line\">");
        if line.is_empty() {
            html.push_str("&nbsp;");
        } else {
            html.push_str(&highlight_line(line, style, &mut state));
        }
        html.push_str("</span>");
    }
    html.push_str("</code></pre>");
    html
}
fn file_icon(kind: &str) -> String {
    let (label, paths) = match kind {
        "tree" => (
            "Folder",
            r#"<path d="M1.75 3.5h4l1.5 1.75h7v7.25a1 1 0 0 1-1 1H2.75a1 1 0 0 1-1-1V3.5Z"/>"#,
        ),
        "symlink" => (
            "Symbolic link",
            r#"<path d="M4 1.75h5l3 3v9.5H4v-12.5Z"/><path d="M9 1.75v3h3"/><path d="M5.75 10.5h4.5M8.5 8.75 10.25 10.5 8.5 12.25"/>"#,
        ),
        "submodule" => (
            "Submodule",
            r#"<path d="M1.75 3.5h4l1.5 1.75h7v7.25a1 1 0 0 1-1 1H2.75a1 1 0 0 1-1-1V3.5Z"/><circle cx="8" cy="9.5" r="1.25"/>"#,
        ),
        _ => (
            "File",
            r#"<path d="M4 1.75h5l3 3v9.5H4v-12.5Z"/><path d="M9 1.75v3h3"/>"#,
        ),
    };
    format!(
        "<svg class=\"file-icon\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\" role=\"img\" aria-label=\"{label}\">{paths}</svg>"
    )
}
fn is_markdown(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown")
}
fn diff_patch(patch: &str) -> String {
    let mut html = String::from("<pre class=\"diff\"><code>");
    let mut in_hunk = false;
    for line in patch.split_terminator('\n') {
        // File headers and changed lines can both start with +++ or ---.
        let class = if line.starts_with("@@") {
            in_hunk = true;
            "hunk"
        } else if !in_hunk || line.starts_with('\\') {
            "meta"
        } else if line.starts_with('+') {
            "add"
        } else if line.starts_with('-') {
            "del"
        } else {
            "ctx"
        };
        html.push_str(&format!(
            "<span class=\"diff-line {class}\">{}</span>",
            e(line)
        ));
    }
    html.push_str("</code></pre>");
    html
}
fn clone_url_group(repo: &Value) -> String {
    format!(
        r#"<div class="clone-control">
            <code class="clone" id="clone-url">{}</code>
            <button type="button" data-copy aria-label="Copy clone URL" title="Copy clone URL">
                <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" aria-hidden="true">
                    <rect x="5.5" y="5.5" width="9" height="9" rx="1.5"/>
                    <path d="M10.5 3.5V3A1.5 1.5 0 0 0 9 1.5H3A1.5 1.5 0 0 0 1.5 3v6A1.5 1.5 0 0 0 3 10.5h.5"/>
                </svg>
            </button>
            <span role="status"></span>
        </div>"#,
        e(s(repo, "ssh_url"))
    )
}
fn browse_toolbar(
    id: &str,
    repo: &Value,
    data: &Value,
    branch: &str,
    history: bool,
    show_clone: bool,
) -> String {
    let branches = data["branches"].as_array().cloned().unwrap_or_default();
    let mut options = String::new();
    if !branches.iter().any(|v| v.as_str() == Some(branch)) {
        options += &format!(
            "<option value=\"{}\" selected>{}</option>",
            e(branch),
            e(branch)
        );
    }
    for name in &branches {
        let name = name.as_str().unwrap_or("");
        options += &format!(
            "<option value=\"{}\" {}>{}</option>",
            e(name),
            if name == branch { "selected" } else { "" },
            e(name)
        );
    }
    let more = data["branches_next_after"].as_str().map(|next| {
        link(
            &format!(
                "/browse?id={id}&branch={}{}&branches_after={}",
                q(branch),
                if history { "&history=true" } else { "" },
                q(next)
            ),
            "More branches",
            "",
        )
    });
    format!(
        "<div class=\"repo-toolbar\"><div class=\"branch-picker\"><form method=\"get\" action=\"/browse\" class=\"branch-form\">{}{}<label for=\"branch-select\">Branch</label><select id=\"branch-select\" name=\"branch\" autocomplete=\"off\">{options}</select><noscript><button type=\"submit\">Switch</button></noscript></form>{}</div>{}</div>",
        hidden("id", id),
        if history {
            hidden("history", "true")
        } else {
            String::new()
        },
        more.unwrap_or_default(),
        if show_clone {
            clone_url_group(repo)
        } else {
            String::new()
        }
    )
}
fn crumbs(id: &str, branch: &str, path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let base = format!("/browse?id={id}&branch={}", q(branch));
    let mut out = format!(
        "<nav class=\"breadcrumbs\" aria-label=\"Breadcrumb\"><a href=\"{}\">Repository root</a>",
        e(&base)
    );
    let mut prefix = String::new();
    for component in path.split('/').filter(|component| !component.is_empty()) {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(component);
        out += &format!(
            "<span class=\"crumb-sep\" aria-hidden=\"true\">/</span><a href=\"{}\">{}</a>",
            e(&format!("{base}&path={}", q(&prefix))),
            e(component)
        );
    }
    out.push_str("</nav>");
    out
}
fn latest_commit(data: &Value, id: &str, branch: &str) -> String {
    let Some(commit) = data["commits"].as_array().and_then(|list| list.first()) else {
        return String::new();
    };
    let commit_id = s(commit, "id");
    let href = format!(
        "/browse?id={id}&branch={}&revision={}",
        q(branch),
        q(commit_id)
    );
    format!(
        "<div class=\"commit-bar\"><span class=\"latest-label\">Latest commit</span><a class=\"commit-subject\" href=\"{}\">{}</a><span class=\"commit-meta\">{} · {} · <a class=\"code\" href=\"{}\">{}</a></span></div>",
        e(&href),
        e(s(commit, "subject")),
        e(s(commit, "author")),
        timestamp(&commit["timestamp"]),
        e(&href),
        short(commit_id)
    )
}
fn history_view(data: &Value, id: &str, branch: &str, p: &Params) -> String {
    let base = format!("/browse?id={id}&branch={}", q(branch));
    let history_base = format!("{base}&history=true");
    let page = param(p, "commit_page").parse::<u32>().unwrap_or(0);
    let mut body = String::new();
    let commits = data["commits"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if commits.is_empty() {
        body += &empty(
            "No commits on this page",
            "Choose another branch or return to the newest commits.",
            &link(&history_base, "Newest commits", ""),
        );
    } else {
        body += "<div class=\"table-scroll\"><table><thead><tr><th>Commit</th><th>Author</th><th>Date (UTC)</th></tr></thead><tbody>";
        for commit in commits {
            let commit_id = s(commit, "id");
            let href = format!("{base}&revision={}", q(commit_id));
            body += &format!(
                "<tr><td><a class=\"commit-subject\" href=\"{}\">{}</a><small class=\"code\"><a href=\"{}\">{}</a></small></td><td>{}</td><td>{}</td></tr>",
                e(&href),
                e(s(commit, "subject")),
                e(&href),
                short(commit_id),
                e(s(commit, "author")),
                timestamp(&commit["timestamp"])
            );
        }
        body += "</tbody></table></div>";
    }
    let mut actions = String::new();
    if page > 0 {
        let href = if page == 1 {
            history_base.clone()
        } else {
            format!("{history_base}&commit_page={}", page - 1)
        };
        actions += &link(&href, "Newer commits", "");
    }
    if let Some(next) = data["commits_next_page"].as_u64() {
        actions += &link(
            &format!("{history_base}&commit_page={next}"),
            "Older commits",
            "",
        );
    }
    if !actions.is_empty() {
        body += &format!(
            "<nav class=\"pagination\" aria-label=\"Commit pages\"><div class=\"actions\">{actions}</div></nav>"
        );
    }
    body
}
fn commit_detail_view(detail: &Value, id: &str, branch: &str) -> String {
    let history_base = format!("/browse?id={id}&branch={}&history=true", q(branch));
    let files = detail["files"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let additions: u64 = files
        .iter()
        .map(|file| file["additions"].as_u64().unwrap_or(0))
        .sum();
    let deletions: u64 = files
        .iter()
        .map(|file| file["deletions"].as_u64().unwrap_or(0))
        .sum();
    let binary_count = files.iter().filter(|file| file["binary"] == true).count();
    let mut body = format!(
        "<nav class=\"breadcrumbs\" aria-label=\"Breadcrumb\"><a href=\"{}\">Commits</a><span class=\"crumb-sep\" aria-hidden=\"true\">/</span><span>Commit</span></nav><section class=\"section commit-detail\"><pre class=\"commit-message\">{}</pre><div class=\"commit-meta-row\"><span>{}</span><span>{}</span><span class=\"code\">{}</span></div>",
        e(&history_base),
        e(s(detail, "message")),
        e(s(detail, "author")),
        timestamp(&detail["timestamp"]),
        e(s(detail, "id"))
    );
    if detail["unavailable"] == true {
        body += "<p class=\"notice warning\">Diff unavailable. This change exceeded the browser’s 256 KiB diff limit or could not be parsed. Use an SSH clone to inspect this commit.</p>";
    } else if files.is_empty() {
        body += "<div class=\"empty\"><h2>No file changes</h2><p>This commit does not change any files.</p></div>";
    } else {
        body += &format!(
            "<p class=\"commit-totals\">{} file{} changed · <span class=\"diff-add\">+{additions}</span> <span class=\"diff-del\">-{deletions}</span>{}</p>",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            if binary_count > 0 {
                format!(" · {binary_count} binary")
            } else {
                String::new()
            }
        );
        for (index, file) in files.iter().enumerate() {
            let binary = file["binary"] == true;
            let patch = s(file, "patch");
            let mut stats = format!(
                "<span class=\"diff-add\">+{}</span> <span class=\"diff-del\">-{}</span>",
                file["additions"].as_u64().unwrap_or(0),
                file["deletions"].as_u64().unwrap_or(0)
            );
            if binary {
                stats += " <span class=\"badge\">Binary</span>";
            }
            body += &format!(
                "<details class=\"diff-file\"{}><summary><span class=\"diff-file-head\"><span class=\"diff-name code\">{}</span><span class=\"diff-stats\">{stats}</span></span></summary><div class=\"diff-body\">",
                if index == 0 { " open" } else { "" },
                e(s(file, "name"))
            );
            if binary {
                body += "<p class=\"help\">Binary file. Text diff is not shown.</p>";
            }
            if patch.is_empty() {
                if !binary {
                    body += "<p class=\"help\">No text diff available for this file.</p>";
                }
            } else {
                body += &diff_patch(patch);
            }
            body += "</div></details>";
        }
    }
    body += "</section>";
    body
}
fn browse(b: &Browser, p: &Params) -> Result<String> {
    let id = uid(p, "id")?;
    let repo = b.get(&format!("/v1/repositories/{id}"))?;
    let commit_page = param(p, "commit_page").parse::<u32>().unwrap_or(0);
    let revision = param(p, "revision");
    let raw = matches!(param(p, "raw"), "1" | "true");
    let history = matches!(param(p, "history"), "1" | "true") || commit_page > 0;
    let data = b.browse(json!({
        "repository": id,
        "branch": param(p, "branch"),
        "path": param(p, "path"),
        "after": param(p, "after"),
        "branches_after": param(p, "branches_after"),
        "commit_page": commit_page,
        "revision": revision,
        "history": history
    }))?;
    let branch = s(&data, "branch");
    let path = s(&data, "path");
    let detail = !revision.is_empty();
    let active = if detail || history { "commits" } else { "code" };
    let mut body = repo_heading(s(&repo, "name"), &repo, "");
    body += &repo_tabs(&repo, active, branch);
    if data["empty"] == true {
        body += &format!(
            "<div class=\"repo-toolbar\">{}</div>",
            clone_url_group(&repo)
        );
        body += &empty(
            "No commits yet",
            "Push a branch over SSH to see its files and history here.",
            "",
        );
        return Ok(shell(b, s(&repo, "name"), "/repositories", &body));
    }
    let root = !detail && !history && path.is_empty();
    body += &browse_toolbar(&id, &repo, &data, branch, history || detail, root);
    if detail {
        body += &commit_detail_view(&data["detail"], &id, branch);
    } else if history {
        body += &history_view(&data, &id, branch, p);
    } else {
        let base = format!("/browse?id={id}&branch={}", q(branch));
        if !path.is_empty() {
            body += &crumbs(&id, branch, path);
        }
        if data["file"].is_object() {
            let directory = path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
            body += &file_view(&data["file"], path, &id, branch, directory, raw, None);
        } else {
            body += "<div class=\"file-browser\">";
            body += &latest_commit(&data, &id, branch);
            if data["directory_limited"] == true {
                body += "<p class=\"notice warning\">This directory exceeds the browser’s bounded query limit. Clone over SSH to inspect it.</p>";
            } else {
                body += "<div class=\"file-list\"><table><tbody>";
                for entry in data["entries"].as_array().into_iter().flatten() {
                    let kind = s(entry, "kind");
                    let name = e(s(entry, "name"));
                    let value = if kind == "submodule" {
                        format!("{name}<span class=\"file-kind\">submodule</span>")
                    } else {
                        format!(
                            "<a href=\"{}\">{name}</a>",
                            e(&format!("{base}&path={}", q(s(entry, "path"))))
                        )
                    };
                    body += &format!(
                        "<tr><td><span class=\"file-name\">{}<span>{}</span></span></td></tr>",
                        file_icon(kind),
                        value
                    );
                }
                body += "</tbody></table></div>";
                if !data["next_after"].is_null() {
                    body += &pagination(
                        &format!("{base}&path={}", q(path)),
                        &data,
                        "Up to 100 entries per page. Folders appear first. Symbolic links open as text; submodules require a clone.",
                    );
                }
                if data["non_utf8_names"] == true {
                    body += "<p class=\"notice warning\">Some filenames are not UTF-8. Use an SSH clone to inspect them.</p>";
                }
            }
            body += "</div>";
            if data["readme"].is_object() {
                let readme = &data["readme"];
                let readme_name = s(readme, "name");
                let readme_path = if path.is_empty() {
                    readme_name.to_owned()
                } else {
                    format!("{path}/{readme_name}")
                };
                body += &format!(
                    "<section class=\"section readme\">{}</section>",
                    file_view(
                        readme,
                        &readme_path,
                        &id,
                        branch,
                        path,
                        false,
                        Some(readme_name)
                    )
                );
            }
        }
    }
    Ok(shell(b, s(&repo, "name"), "/repositories", &body))
}
fn file_view(
    file: &Value,
    path: &str,
    id: &str,
    branch: &str,
    directory: &str,
    raw: bool,
    title: Option<&str>,
) -> String {
    match s(file, "kind") {
        "text" => {
            let text = s(file, "text");
            let markdown = is_markdown(path);
            let base = format!(
                "/browse?id={}&branch={}&path={}",
                q(id),
                q(branch),
                q(path)
            );
            let mode = if markdown {
                if raw {
                    link(&base, "Rendered", "")
                } else {
                    link(&format!("{base}&raw=1"), "Raw", "")
                }
            } else if raw {
                link(&base, "Source", "")
            } else {
                link(&format!("{base}&raw=1"), "Raw", "")
            };
            let controls = format!(
                "{mode}<button type=\"button\" data-copy data-copy-target=\"#file-contents\">Copy contents</button>"
            );
            let header = if let Some(title) = title {
                format!(
                    "<div class=\"file-header\"><h2>{}</h2><div class=\"file-actions\">{controls}</div></div>",
                    e(title)
                )
            } else {
                format!("<div class=\"file-header\"><div class=\"file-actions\">{controls}</div></div>")
            };
            let mut html = format!("<div class=\"file-view\">{header}");
            if raw {
                html += &format!(
                    "<pre class=\"pre raw-source\"><code>{}</code></pre>",
                    e(text)
                );
            } else if markdown {
                html += &format!(
                    "<article class=\"markdown\">{}</article>",
                    crate::browse::markdown(text, id, branch, directory)
                );
            } else {
                html += &highlighted_source(text, path);
            }
            html += &format!(
                "<pre class=\"copy-source\" hidden><code id=\"file-contents\">{}</code></pre></div>",
                e(text).replace('\r', "&#13;")
            );
            html
        }
        "large" => format!("<p class=\"notice\">This file is {}. Text previews are limited to 128 KiB; clone over SSH to inspect it.</p>",bytes(&file["bytes"])),
        "binary" => "<p class=\"notice\">This is a binary or non-UTF-8 file. Clone over SSH to inspect it.</p>".into(),
        _ => "<p class=\"notice\">Submodules are not expanded. Clone over SSH to inspect their contents.</p>".into(),
    }
}
fn status(b: &Browser) -> Result<String> {
    ensure!(b.admin(), "forbidden");
    let ready = b.get("/v1/health/ready").unwrap_or(json!({"ready":false}));
    let storage = b.get("/v1/storage")?;
    let sessions = b.get("/v1/sessions")?;
    let mut body = heading(
        "Service status",
        "Inspect readiness, capacity and work needing attention.",
        &link("/status", "Refresh", ""),
    );
    if ready["ready"] != true {
        body += "<p class=\"notice warning\">The service is not ready for normal work. Check storage below, the mounted volume and control/audit storage before resuming access.</p>";
    }
    body += &format!(
        "<dl class=\"details status-details\"><dt>Ready</dt><dd>{}</dd><dt>Git sessions</dt><dd>{}</dd><dt>Free space</dt><dd>{}</dd><dt>Free inodes</dt><dd>{}</dd><dt>Reserved capacity</dt><dd>{}</dd></dl>",
        if ready["ready"] == true { "Yes" } else { "No" },
        sessions["outstanding_sessions"],
        bytes(&storage["free_bytes"]),
        storage["free_inodes"],
        bytes(&storage["reserved_bytes"])
    );
    if storage["safe"] != true {
        body += "<p class=\"notice warning\">Storage admission is paused. Restore free bytes/inodes or resolve reservations on the correct volume. Archive and recoverable deletion retain bytes. Never purge a repository or prune objects as an automatic space remedy.</p>";
    }
    body += &link("/storage", "Inspect storage limits", "");
    body += "<section class=\"section\"><h2>Work needing attention</h2><nav class=\"actions\" aria-label=\"Operation state\">";
    let mut rows = Vec::new();
    for (state, label) in [
        ("failed", "Failed operations"),
        ("pending", "Pending operations"),
        ("running", "Running operations"),
    ] {
        let data = b.get(&format!("/v1/operations?status={state}"))?;
        body += &link(&format!("/operations?status={state}"), label, "");
        rows.extend(items(&data).into_iter().take(20).cloned());
    }
    body += &link("/operations", "View all jobs", "");
    body += "</nav>";
    if rows.is_empty() {
        body += "<p>No pending, running or failed operations.</p>";
    } else {
        body += "<div class=\"table-scroll\"><table><thead><tr><th>Operation / repository</th><th>Phase</th><th>State / error</th><th>History</th></tr></thead><tbody>";
        for op in &rows {
            body += &format!(
                "<tr><td>{}<small class=\"code\">{}</small></td><td>{}</td><td>{} {}</td><td>{}</td></tr>",
                link(
                    &format!("/operation?id={}", q(s(op, "id"))),
                    s(op, "kind"),
                    ""
                ),
                short(s(op, "repository_id")),
                e(s(op, "phase")),
                badge(s(op, "status")),
                e(s(op, "error")),
                link(
                    &format!("/audit?repository={}", q(s(op, "repository_id"))),
                    "Audit",
                    ""
                )
            );
        }
        body += "</tbody></table></div>";
    }
    body += "<p class=\"help\">Up to 20 operations per state, failures first. Open an operation for its cause and recovery steps. Accepted work is pending until it completes.</p></section><section class=\"section\"><h2>Active Git sessions</h2>";
    if items(&sessions).is_empty() {
        body += "<p>No active Git sessions.</p>";
    } else {
        body += "<div class=\"table-scroll\"><table><thead><tr><th>Repository</th><th>Operation</th><th>Current policy</th></tr></thead><tbody>";
        for session in items(&sessions) {
            body += &format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                link(
                    &format!("/repository?id={}", q(s(session, "repository_id"))),
                    s(session, "repository_id"),
                    ""
                ),
                e(s(session, "operation")),
                if session["policy_allows"] == true {
                    "Allowed"
                } else {
                    "Revoked; waiting for termination"
                }
            );
        }
        body += "</tbody></table></div>";
    }
    body += "</section><section class=\"section\"><h2>Recovery and backups</h2><p>Archive preserves reads; recoverable deletion retains bytes but blocks Git access; restore returns to archived. Permanent purge is irreversible and requires a service administrator.</p><p>Check the external backup job’s exit status, remote checksum and last successful restore rehearsal. Repository exports are not full-instance backups. This view does not claim a backup exists.</p></section>";
    Ok(shell(b, "Service status", "/status", &body))
}
