//! Public HTTP presentation process. Only the daemon can authenticate or mutate policy.
use crate::{api, web_auth};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, HeaderValue, Request, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;
#[path = "web_pages.rs"]
mod pages;
pub(crate) use pages::e as escape_html;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebConfig {
    pub listen: SocketAddr,
    pub public_origin: String,
    pub socket: PathBuf,
    pub daemon_uid: u32,
    #[serde(default)]
    pub development: bool,
    #[serde(default)]
    pub automatic_https: bool,
    pub acme_email: Option<String>,
    pub acme_cache: Option<PathBuf>,
    #[serde(default)]
    pub acme_production: bool,
}
impl WebConfig {
    pub fn validate(&self) -> Result<()> {
        let origin: self::axum_uri::Origin = self.public_origin.parse()?;
        ensure!(
            self.socket.is_absolute()
                && !self
                    .socket
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
            "invalid private web socket path"
        );
        ensure!(
            !self.public_origin.ends_with('/'),
            "public_origin must not end with a slash"
        );
        if self.automatic_https {
            ensure!(
                origin.scheme == "https"
                    && origin.port == 443
                    && self.listen.port() == 443
                    && self.acme_email.is_some()
                    && self.acme_cache.as_ref().is_some_and(|p| p.is_absolute()),
                "automatic HTTPS needs a domain, port 443, contact email and private cache"
            );
            ensure!(
                origin.host.parse::<std::net::IpAddr>().is_err() && origin.host.contains('.'),
                "automatic HTTPS needs a DNS name"
            );
            web_auth::normalize_email(self.acme_email.as_deref().unwrap_or(""))?;
        } else {
            ensure!(
                self.listen.ip().is_loopback(),
                "HTTP presentation must bind loopback behind a reverse proxy"
            );
            ensure!(
                origin.scheme == "https"
                    || (self.development
                        && origin.scheme == "http"
                        && origin
                            .host
                            .parse::<std::net::IpAddr>()
                            .is_ok_and(|ip| ip.is_loopback())),
                "browser sign-in requires HTTPS outside loopback development"
            );
        }
        ensure!(
            self.development
                || (unsafe { libc::geteuid() } != 0
                    && unsafe { libc::geteuid() } != self.daemon_uid),
            "run the web process as its separate unprivileged identity"
        );
        Ok(())
    }
    fn cookie(&self, kind: &str) -> String {
        if self.development {
            format!(
                "cpgit-{}-{kind}",
                &crate::digest(self.public_origin.as_bytes())[..10]
            )
        } else {
            format!("__Host-cpgit-{kind}")
        }
    }
    fn authority(&self) -> Result<String> {
        Ok(self
            .public_origin
            .parse::<axum::http::Uri>()?
            .authority()
            .context("invalid origin")?
            .to_string())
    }
}
// Keep origin parsing strict; request headers never choose a host or TLS policy.
mod axum_uri {
    use super::*;
    pub struct Origin {
        pub scheme: String,
        pub host: String,
        pub port: u16,
    }
    impl std::str::FromStr for Origin {
        type Err = anyhow::Error;
        fn from_str(v: &str) -> Result<Self> {
            let uri: v_uri::Uri = v.parse()?;
            let scheme = uri.scheme_str().context("missing origin scheme")?;
            let auth = uri.authority().context("missing origin host")?;
            ensure!(
                ["https", "http"].contains(&scheme)
                    && !auth.as_str().contains('@')
                    && uri.path_and_query().is_none_or(|p| p.as_str() == "/"),
                "invalid public origin"
            );
            let host = auth.host().trim_matches(['[', ']']).to_ascii_lowercase();
            ensure!(
                host.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".:-".contains(&b)),
                "invalid public host"
            );
            Ok(Self {
                scheme: scheme.into(),
                host,
                port: auth
                    .port_u16()
                    .unwrap_or(if scheme == "https" { 443 } else { 80 }),
            })
        }
    }
    mod v_uri {
        pub use axum::http::Uri;
    }
}
#[derive(Clone)]
struct App {
    cfg: Arc<WebConfig>,
    slots: Arc<Semaphore>,
}
#[derive(Clone)]
pub(super) struct Browser {
    cfg: Arc<WebConfig>,
    pub session: String,
    pub info: Value,
}
impl Browser {
    pub fn get(&self, path: &str) -> Result<Value> {
        self.request("GET", path, json!({}), None, None)
    }
    pub fn request(
        &self,
        method: &str,
        path: &str,
        body: Value,
        version: Option<i64>,
        idem: Option<&str>,
    ) -> Result<Value> {
        rpc(
            &self.cfg,
            "/request",
            &json!({"session":self.session,"csrf":web_auth::csrf(&self.session),"method":method,"path":path,"body":body,"version":version,"idempotency_key":idem}),
        )
    }
    pub fn browse(&self, mut body: Value) -> Result<Value> {
        body["session"] = json!(self.session);
        rpc(&self.cfg, "/browse", &body)
    }
    pub fn admin(&self) -> bool {
        self.info["admin"].as_bool() == Some(true)
    }
    pub fn user(&self) -> &str {
        self.info["user_id"].as_str().unwrap_or("")
    }
    pub fn upload(&self, path: &str, body: &Value) -> Result<Value> {
        let mut body = body.clone();
        body["session"] = json!(self.session);
        body["csrf"] = json!(web_auth::csrf(&self.session));
        rpc(&self.cfg, path, &body)
    }
    pub fn create_user(&self, display_name: &str, email: &str, invite: bool) -> Result<Value> {
        rpc(
            &self.cfg,
            "/admin/create_user",
            &json!({
                "session":self.session,
                "csrf":web_auth::csrf(&self.session),
                "display_name":display_name,
                "email":email,
                "invite":invite,
                "public_origin":self.cfg.public_origin.as_str(),
            }),
        )
    }
}
fn rpc(cfg: &WebConfig, path: &str, body: &Value) -> Result<Value> {
    let meta = fs::symlink_metadata(&cfg.socket)?;
    ensure!(
        meta.file_type().is_socket() && meta.uid() == cfg.daemon_uid,
        "private web socket unavailable"
    );
    let (status, data) = api::client(&cfg.socket, "POST", path, None, body, None, None)?;
    if status >= 400 {
        bail!(
            "service:{status}:{}",
            data["error"]["code"]
                .as_str()
                .unwrap_or("temporarily_unavailable")
        );
    }
    Ok(data)
}
fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut values = headers
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|v| v.trim().split_once('='))
        .filter(|(k, _)| *k == name);
    let (_, value) = values.next()?;
    if values.next().is_some() || value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(value.into())
}
fn set_cookie(res: &mut Response, cfg: &WebConfig, kind: &str, value: &str, seconds: i64) {
    let secure = if cfg.development && cfg.public_origin.starts_with("http:") {
        ""
    } else {
        "; Secure"
    };
    let v = format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={seconds}{secure}",
        cfg.cookie(kind)
    );
    res.headers_mut()
        .append("set-cookie", v.parse().expect("generated cookie"));
}
fn html(body: String) -> Response {
    ([("content-type", "text/html; charset=utf-8")], body).into_response()
}
fn redirect(path: &str) -> Response {
    (StatusCode::SEE_OTHER, [("location", path)]).into_response()
}
fn signed_in(cfg: &WebConfig, result: &Value) -> Result<Response> {
    let mut res = redirect("/repositories");
    set_cookie(
        &mut res,
        cfg,
        "session",
        result["session"].as_str().context("invalid session")?,
        web_auth::SESSION_SECONDS,
    );
    set_cookie(&mut res, cfg, "challenge", "", 0);
    set_cookie(&mut res, cfg, "login", "", 0);
    Ok(res)
}
fn headers(mut res: Response) -> Response {
    for (key, value) in [
        (
            "content-security-policy",
            "default-src 'none'; style-src 'self'; script-src 'self'; connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
    ] {
        res.headers_mut()
            .insert(key, HeaderValue::from_static(value));
    }
    res
}
fn failure(error: anyhow::Error) -> Response {
    let message = error.to_string();
    let (status, title, detail) = if message == "service:422:invalid_source_url" {
        (
            422,
            "Use an HTTPS clone URL",
            "Enter the repository’s canonical HTTPS clone URL without credentials, query parameters or a fragment. Enter a private-source token in its separate field.",
        )
    } else if message == "service:503:url_import_unavailable" {
        (
            503,
            "URL import is not enabled",
            "The administrator needs to configure the isolated fetch worker before importing from a URL. Bundle import remains available.",
        )
    } else if message.starts_with("service:401:") {
        (
            401,
            "Sign-in required",
            "Your session ended. Sign in again to continue.",
        )
    } else if message.starts_with("service:412:") {
        (
            412,
            "This form is out of date",
            "Another change was saved. Reload the repository or user before trying again.",
        )
    } else if message.starts_with("service:429:") {
        (
            429,
            "Please wait before trying again",
            "The request limit was reached. Try again later or contact the administrator.",
        )
    } else if message.starts_with("service:409:") {
        (
            409,
            "The change could not be applied",
            "The name, confirmation or operation conflicts with the current state. Review it before retrying.",
        )
    } else if message == "forbidden" || message.starts_with("service:403:") {
        (
            403,
            "Request not allowed",
            "Reload this page and try again. Your current permissions may have changed.",
        )
    } else if message == "not_found" || message.starts_with("service:404:") {
        (
            404,
            "Page not found",
            "This item does not exist or is not available to your account.",
        )
    } else if message == "invalid_input" || message.starts_with("service:422:") {
        (
            422,
            "Check the submitted values",
            "One or more values could not be accepted. Return to the form and review your entries.",
        )
    } else {
        (
            503,
            "The service is unavailable",
            "Try again shortly. If this continues, ask the administrator to check the service and storage status.",
        )
    };
    let import_link = if message.ends_with(":invalid_source_url")
        || message.ends_with(":url_import_unavailable")
    {
        "<p><a href=\"/repositories/import\">Return to URL import</a> · <a href=\"/repositories/import/bundle\">Import a bundle</a></p>"
    } else {
        ""
    };
    let mut response = html(pages::access(
        title,
        &format!(
            "<p>{detail}</p>{import_link}<p><a href=\"/repositories\">Return to repositories</a> · <a href=\"/login\">Sign in</a></p>"
        ),
    ));
    *response.status_mut() = StatusCode::from_u16(status).unwrap();
    response
}
fn parse_form(data: &[u8]) -> Result<BTreeMap<String, String>> {
    let entries: Vec<(String, String)> =
        serde_urlencoded::from_bytes(data).map_err(|_| anyhow::anyhow!("invalid_input"))?;
    let mut out = BTreeMap::new();
    for (k, v) in entries {
        ensure!(out.insert(k, v).is_none(), "invalid_input");
    }
    Ok(out)
}
async fn handle(State(app): State<App>, req: Request<Body>) -> Response {
    let Ok(_permit) = app.slots.clone().try_acquire_owned() else {
        return headers(
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "The web service is busy. Try again shortly.",
            )
                .into_response(),
        );
    };
    let cfg = app.cfg.clone();
    let method = req.method().to_string();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or("").to_owned();
    let head = req.headers().clone();
    let body = match tokio::time::timeout(
        Duration::from_secs(5),
        to_bytes(req.into_body(), 1 << 20),
    )
    .await
    {
        Ok(Ok(v)) => v,
        _ => return headers(StatusCode::PAYLOAD_TOO_LARGE.into_response()),
    };
    let result =
        tokio::task::spawn_blocking(move || route(cfg, &method, &path, &query, &head, &body)).await;
    let mut response = headers(match result {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => failure(e),
        Err(_) => failure(anyhow::anyhow!("request failed")),
    });
    if app.cfg.public_origin.starts_with("https://") {
        response.headers_mut().insert(
            "strict-transport-security",
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    response
}
fn route(
    cfg: Arc<WebConfig>,
    method: &str,
    path: &str,
    query: &str,
    head: &HeaderMap,
    body: &[u8],
) -> Result<Response> {
    ensure!(
        head.get_all("host").iter().count() == 1
            && head.get("host").and_then(|h| h.to_str().ok()) == Some(cfg.authority()?.as_str()),
        "forbidden"
    );
    ensure!(["GET", "POST", "HEAD"].contains(&method), "not_found");
    if method == "POST" {
        ensure!(
            head.get("origin").and_then(|v| v.to_str().ok()) == Some(cfg.public_origin.as_str()),
            "forbidden"
        );
    }
    if path == "/assets/cpgit.svg" && method != "POST" {
        return Ok((
            [("content-type", "image/svg+xml")],
            include_str!("../website/site/images/cpgit.svg"),
        )
            .into_response());
    }
    if path == "/assets/style.css" && method != "POST" {
        return Ok((
            [("content-type", "text/css; charset=utf-8")],
            include_str!("../web/style.css"),
        )
            .into_response());
    }
    if path == "/assets/ui.js" && method != "POST" {
        return Ok((
            [("content-type", "text/javascript; charset=utf-8")],
            include_str!("../web/ui.js"),
        )
            .into_response());
    }
    if path == "/assets/zjax-3.1.2.js" && method != "POST" {
        return Ok((
            [("content-type", "text/javascript; charset=utf-8")],
            include_str!("../web/vendor/zjax-3.1.2.js"),
        )
            .into_response());
    }
    let mut form = BTreeMap::new();
    if method == "POST" && !path.starts_with("/api/upload/") {
        ensure!(
            head.get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.split(';').next() == Some("application/x-www-form-urlencoded")),
            "invalid_input"
        );
        form = parse_form(body)?;
    }
    if matches!(
        path,
        "/login" | "/login/verify" | "/invite" | "/invite/preview" | "/invite/accept"
    ) {
        let nonce = cookie(head, &cfg.cookie("login")).unwrap_or(crate::secret()?);
        if method != "POST" {
            let mut res = html(match path {
                "/invite" => pages::invite(&nonce),
                "/login" | "/login/verify" => pages::login(
                    &nonce,
                    cookie(head, &cfg.cookie("challenge")).is_some(),
                    false,
                ),
                _ => bail!("not_found"),
            });
            set_cookie(&mut res, &cfg, "login", &nonce, 3600);
            return Ok(res);
        }
        let saved_nonce = cookie(head, &cfg.cookie("login")).context("forbidden")?;
        ensure!(
            Some(saved_nonce.as_str()) == form.get("csrf").map(String::as_str),
            "forbidden"
        );
        if path == "/invite" {
            bail!("not_found");
        }
        if path.starts_with("/invite/") {
            let token = form.get("token").context("invalid_input")?;
            ensure!(token.len() == 64, "invalid_input");
            let result = rpc(
                &cfg,
                path,
                &json!({
                    "token":token,
                    "previous_session":cookie(head,&cfg.cookie("session")),
                }),
            );
            if path == "/invite/preview" {
                return Ok(axum::Json(result?).into_response());
            }
            return match result {
                Ok(value) => signed_in(&cfg, &value),
                Err(e) if e.to_string().starts_with("service:401:") => Ok((
                    StatusCode::UNAUTHORIZED,
                    html(pages::access("Invitation unavailable",
                        r#"<p>This invitation has expired or was already used.</p><a href="/login">Sign in with an email code</a>"#)),
                ).into_response()),
                Err(e) if e.to_string().starts_with("service:409:") => Ok((
                    StatusCode::CONFLICT,
                    html(pages::access("Already signed in",
                        r#"<p>Sign out of your current account and reopen the invitation.</p><a href="/repositories">Back to repositories</a>"#)),
                ).into_response()),
                Err(e) => Err(e),
            };
        }
        if path == "/login" {
            let result = rpc(
                &cfg,
                "/login/request",
                &json!({"email":form.get("email").context("invalid_input")?}),
            )?;
            let mut res = redirect("/login");
            set_cookie(
                &mut res,
                &cfg,
                "challenge",
                result["challenge"].as_str().context("invalid challenge")?,
                600,
            );
            return Ok(res);
        } else {
            let result = match rpc(
                &cfg,
                "/login/verify",
                &json!({"challenge":cookie(head,&cfg.cookie("challenge")).context("forbidden")?,"code":form.get("code").context("invalid_input")?,"previous_session":cookie(head,&cfg.cookie("session"))}),
            ) {
                Ok(value) => value,
                Err(error) if error.to_string().starts_with("service:401:") => {
                    let mut response = html(pages::login(&saved_nonce, true, true));
                    *response.status_mut() = StatusCode::UNAUTHORIZED;
                    return Ok(response);
                }
                Err(error) => return Err(error),
            };
            return signed_in(&cfg, &result);
        }
    }
    let Some(session) = cookie(head, &cfg.cookie("session")) else {
        return Ok(redirect("/login"));
    };
    let info = match rpc(&cfg, "/session", &json!({"session":session})) {
        Ok(v) => v,
        Err(e) if e.to_string().starts_with("service:401:") => return Ok(redirect("/login")),
        Err(e) => return Err(e),
    };
    let browser = Browser {
        cfg: cfg.clone(),
        session,
        info,
    };
    if method == "POST" {
        if path.starts_with("/api/upload/") {
            ensure!(
                head.get("x-csrf-token").and_then(|v| v.to_str().ok())
                    == Some(web_auth::csrf(&browser.session).as_str()),
                "forbidden"
            );
            ensure!(
                head.get("content-type").and_then(|v| v.to_str().ok()) == Some("application/json"),
                "invalid_input"
            );
            let body: Value =
                serde_json::from_slice(body).map_err(|_| anyhow::anyhow!("invalid_input"))?;
            let part = path.strip_prefix("/api").unwrap();
            let data = browser.upload(part, &body)?;
            return Ok((
                if part == "/upload/start" {
                    StatusCode::CREATED
                } else {
                    StatusCode::OK
                },
                axum::Json(data),
            )
                .into_response());
        }
        ensure!(
            form.get("csrf").map(String::as_str) == Some(web_auth::csrf(&browser.session).as_str()),
            "forbidden"
        );
        if path == "/logout" {
            rpc(
                &cfg,
                "/logout",
                &json!({"session":browser.session,"csrf":web_auth::csrf(&browser.session)}),
            )?;
            let mut res = redirect("/login");
            set_cookie(&mut res, &cfg, "session", "", 0);
            return Ok(res);
        }
        ensure!(path == "/actions", "not_found");
        let target = pages::action(&browser, &form)?;
        return Ok(redirect(&target));
    }
    if path.starts_with("/downloads/") {
        return download(&browser, path);
    }
    let params = parse_form(query.as_bytes())?;
    Ok(html(pages::render(&browser, path, &params)?))
}
fn download(browser: &Browser, path: &str) -> Result<Response> {
    static DOWNLOAD_SLOTS: std::sync::LazyLock<Arc<Semaphore>> =
        std::sync::LazyLock::new(|| Arc::new(Semaphore::new(4)));
    let permit = DOWNLOAD_SLOTS
        .clone()
        .try_acquire_owned()
        .map_err(|_| anyhow::anyhow!("service:429:download_limit"))?;
    let parts: Vec<_> = path.split('/').collect();
    ensure!(parts.len() == 4 && crate::valid_id(parts[2]), "not_found");
    let op = parts[2];
    let chunk = browser.get(&format!("/v1/exports/{op}/content?offset=0"))?;
    if parts[3] == "manifest" {
        let mut res = axum::Json(chunk["manifest"].clone()).into_response();
        res.headers_mut().insert(
            "content-disposition",
            HeaderValue::from_static("attachment; filename=manifest.json"),
        );
        return Ok(res);
    }
    ensure!(parts[3] == "bundle", "not_found");
    let bytes = chunk["manifest"]["bundle_bytes"]
        .as_u64()
        .context("invalid artifact")?;
    let (sender, receiver) =
        tokio::sync::mpsc::channel::<std::result::Result<Vec<u8>, std::io::Error>>(1);
    let browser = browser.clone();
    let op = op.to_owned();
    // One bounded chunk is buffered; authorization is rechecked for every chunk.
    std::thread::spawn(move || {
        let _permit = permit;
        use base64::Engine;
        let work = (|| -> Result<()> {
            let mut chunk = chunk;
            loop {
                let data = base64::engine::general_purpose::STANDARD
                    .decode(chunk["data"].as_str().context("invalid artifact")?)?;
                if sender.blocking_send(Ok(data)).is_err() {
                    return Ok(());
                }
                if chunk["eof"] == true {
                    break;
                }
                let offset = chunk["next_offset"].as_u64().context("invalid artifact")?;
                chunk = browser.get(&format!("/v1/exports/{op}/content?offset={offset}"))?;
            }
            Ok(())
        })();
        if work.is_err() {
            let _ = sender.blocking_send(Err(std::io::Error::other("download interrupted")));
        }
    });
    let mut res =
        Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(receiver)).into_response();
    res.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("application/octet-stream"),
    );
    res.headers_mut().insert(
        "content-disposition",
        HeaderValue::from_static("attachment; filename=bundle.git"),
    );
    res.headers_mut()
        .insert("content-length", bytes.to_string().parse()?);
    Ok(res)
}
pub async fn serve(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && !meta.file_type().is_symlink() && meta.mode() & 0o022 == 0,
        "unsafe web configuration"
    );
    let cfg: WebConfig = toml::from_str(&fs::read_to_string(path)?)
        .map_err(|_| anyhow::anyhow!("invalid web configuration"))?;
    cfg.validate()?;
    let app = Router::new().fallback(handle).with_state(App {
        cfg: Arc::new(cfg.clone()),
        slots: Arc::new(Semaphore::new(32)),
    });
    if cfg.automatic_https {
        use tokio_stream::StreamExt;
        let origin: axum_uri::Origin = cfg.public_origin.parse()?;
        let listener = std::net::TcpListener::bind(cfg.listen)?;
        listener.set_nonblocking(true)?;
        let redirect_listener =
            tokio::net::TcpListener::bind(SocketAddr::new(cfg.listen.ip(), 80)).await?;
        let cache = cfg.acme_cache.clone().unwrap();
        crate::config::secure_dir(&cache, 0o700)?;
        let mut state = rustls_acme::AcmeConfig::new([origin.host])
            .contact([format!("mailto:{}", cfg.acme_email.as_deref().unwrap())])
            .cache(rustls_acme::caches::DirCache::new(cache))
            .directory_lets_encrypt(cfg.acme_production)
            .state();
        let acceptor = state.axum_acceptor(state.default_rustls_config());
        let certificate_task = tokio::spawn(async move {
            while let Some(result) = state.next().await {
                if result.is_err() {
                    eprintln!(
                        "gitsvc-web: certificate acquisition or renewal failed; HTTPS remains fail-closed"
                    );
                }
            }
        });
        let public_origin = cfg.public_origin.clone();
        let redirects = Router::new().fallback(move |req: Request<Body>| {
            let origin = public_origin.clone();
            async move {
                if !["GET", "HEAD"].contains(&req.method().as_str()) {
                    return StatusCode::BAD_REQUEST.into_response();
                }
                let target = format!("{origin}{}", req.uri());
                (StatusCode::PERMANENT_REDIRECT, [("location", target)]).into_response()
            }
        });
        let redirect_task =
            tokio::spawn(async move { axum::serve(redirect_listener, redirects).await });
        let handle = axum_server::Handle::new();
        let stop = handle.clone();
        tokio::spawn(async move {
            shutdown().await;
            stop.graceful_shutdown(Some(Duration::from_secs(10)));
        });
        let result = axum_server::from_tcp(listener)?
            .acceptor(acceptor)
            .handle(handle)
            .serve(app.into_make_service())
            .await;
        redirect_task.abort();
        certificate_task.abort();
        result?;
    } else {
        let listener = tokio::net::TcpListener::bind(cfg.listen).await?;
        eprintln!(
            "gitsvc-web: ready on {}; public origin {}",
            listener.local_addr()?,
            cfg.public_origin
        );
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown())
            .await?;
    }
    Ok(())
}
async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("signal handler");
    tokio::select! {_=tokio::signal::ctrl_c()=>{},_=term.recv()=>{}}
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> WebConfig {
        WebConfig {
            listen: "127.0.0.1:8080".parse().unwrap(),
            public_origin: "http://127.0.0.1:8080".into(),
            socket: "/tmp/test-web.sock".into(),
            daemon_uid: 0,
            development: true,
            automatic_https: false,
            acme_email: None,
            acme_cache: None,
            acme_production: false,
        }
    }
    #[test]
    fn origin_and_cookie_guards_do_not_trust_proxy_headers() {
        let cfg = Arc::new(config());
        let mut headers = HeaderMap::new();
        headers.insert("host", "127.0.0.1:8080".parse().unwrap());
        let res = route(cfg.clone(), "GET", "/login", "", &headers, b"").unwrap();
        assert_eq!(res.status(), 200);
        assert!(
            res.headers()["set-cookie"]
                .to_str()
                .unwrap()
                .contains("HttpOnly; SameSite=Lax")
        );
        headers.insert("origin", "http://127.0.0.1:8080".parse().unwrap());
        headers.insert(
            "content-type",
            "application/x-www-form-urlencoded".parse().unwrap(),
        );
        assert!(
            route(
                cfg.clone(),
                "POST",
                "/login",
                "",
                &headers,
                b"email=owner%40example.com"
            )
            .is_err()
        );
        headers.insert("host", "attacker.example".parse().unwrap());
        headers.insert("x-forwarded-host", "127.0.0.1:8080".parse().unwrap());
        assert!(route(cfg, "GET", "/login", "", &headers, b"").is_err());
        let mut headers = HeaderMap::new();
        headers.append("cookie", format!("a={}", "a".repeat(64)).parse().unwrap());
        headers.append("cookie", format!("a={}", "b".repeat(64)).parse().unwrap());
        assert!(cookie(&headers, "a").is_none());
        assert!(parse_form(b"csrf=a&csrf=b").is_err());
    }
    #[test]
    fn production_cookies_are_host_scoped_secure_and_expiring() {
        let mut cfg = config();
        cfg.development = false;
        cfg.public_origin = "https://git.example.com".into();
        let mut response = redirect("/repositories");
        set_cookie(
            &mut response,
            &cfg,
            "session",
            &"a".repeat(64),
            web_auth::SESSION_SECONDS,
        );
        let cookie = response.headers()["set-cookie"].to_str().unwrap();
        assert!(cookie.starts_with("__Host-cpgit-session="));
        for required in [
            "Secure",
            "HttpOnly",
            "SameSite=Lax",
            "Path=/",
            "Max-Age=2592000",
        ] {
            assert!(cookie.contains(required));
        }
        assert!(!cookie.contains("Domain="));
    }
    #[test]
    fn production_http_and_invalid_origins_are_refused() {
        let mut cfg = config();
        cfg.development = false;
        assert!(cfg.validate().is_err());
        cfg.development = true;
        cfg.listen = "0.0.0.0:8080".parse().unwrap();
        assert!(cfg.validate().is_err());
        cfg.listen = "127.0.0.1:8080".parse().unwrap();
        for value in [
            "https://user:secret@example.com",
            "https://example.com/path",
            "https://example.com?host=other",
            "https://example.com/",
        ] {
            cfg.public_origin = value.into();
            assert!(cfg.validate().is_err(), "{value}");
        }
    }
    #[test]
    fn html_escapes_policy_values_and_uses_no_remote_assets() {
        assert_eq!(pages::e("<script>\"'&"), "&lt;script&gt;&quot;&#39;&amp;");
        let html = pages::login("a-token", false, false);
        assert!(!html.contains("https://"));
        assert!(!html.contains("style="));
        assert!(!html.contains("<script>"));
    }
}
