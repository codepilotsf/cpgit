//! Daemon-owned browser authentication. The web UID has no management credential.
use crate::{
    api::Reply,
    digest, id, now,
    policy::Shared,
    store::{self, Caller},
};
use anyhow::{Context, Result, bail, ensure};
use axum::http::HeaderMap;
use lettre::{
    Message, SmtpTransport, Transport, message::MultiPart,
    transport::smtp::authentication::Credentials,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::sync::{Semaphore, SemaphorePermit};

pub const SESSION_SECONDS: i64 = 30 * 24 * 3600;
const OTP_SECONDS: i64 = 600;
const INVITATION_SECONDS: i64 = 3600;
const MAIL_WORKERS: usize = 4;
static MAIL_SLOTS: Semaphore = Semaphore::const_new(MAIL_WORKERS);
static INVITATION_SLOTS: Semaphore = Semaphore::const_new(MAIL_WORKERS - 1);

fn validate_public_origin(value: &str, development: bool) -> Result<String> {
    // Only a bare origin may be included in the invitation, with no userinfo,
    // path, query or fragment. Use the URL parser to check the host and port.
    let (_, authority) = value.split_once("://").context("invalid_input")?;
    ensure!(
        value.len() <= 270
            && !authority.ends_with(':')
            && authority
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b)),
        "invalid_input"
    );
    let url = url::Url::parse(value).map_err(|_| anyhow::anyhow!("invalid_input"))?;
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    ensure!(
        url.port() != Some(0)
            && (url.scheme() == "https" || (development && local && url.scheme() == "http")),
        "invalid_input"
    );
    Ok(url.origin().ascii_serialization())
}

fn invitation_bodies(origin: &str, token: &str) -> (String, String) {
    let link = format!("{origin}/invite#{token}");
    let escaped = crate::web::escape_html(&link);
    let host = crate::web::escape_html(origin.split_once("://").map_or(origin, |(_, host)| host));
    let instructions = "Confirm your email address to open your repositories. This private link works once and expires in one hour.";
    let note = "Please don't forward this link. If you weren't expecting this invitation, ignore this email.";
    let text = format!(
        "You're invited to cpgit.\n\n{instructions}\n\nAccept invitation: {link}\n\n{note}\n"
    );
    let html = format!(
        r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>You're invited to cpgit</title></head>
<body style="margin:0;background:#f6f8fa;color:#1f2937;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="background:#f6f8fa">
<tr><td align="center" style="padding:32px 16px">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:520px;background:#fff;border:1px solid #dce2e9;border-radius:8px">
<tr><td style="padding:28px;text-align:left">
<p style="margin:0 0 20px;font-size:15px;font-weight:600;color:#556274;overflow-wrap:anywhere">{host}</p>
<h1 style="margin:0 0 12px;font-size:23px;line-height:1.3">You're invited to cpgit</h1>
<p style="margin:0 0 20px;font-size:15px;line-height:1.5">{instructions}</p>
<a href="{escaped}" style="display:inline-block;background-color:#245bd6;color:#fff;text-decoration:none;font-size:15px;font-weight:600;line-height:1.4;padding:11px 20px;border-radius:6px">Accept invitation</a>
<p style="margin:24px 0 0;font-size:13px;line-height:1.5;color:#556274">{note}</p>
</td></tr></table>
</td></tr></table>
</body></html>"##
    );
    (text, html)
}
fn invitation_message(from: &str, address: &str, origin: &str, token: &str) -> Result<Message> {
    let (text, html) = invitation_bodies(origin, token);
    Ok(Message::builder()
        .from(from.parse()?)
        .to(address.parse()?)
        .subject("You're invited to cpgit")
        .multipart(MultiPart::alternative_plain_html(text, html))?)
}

pub fn normalize_email(value: &str) -> Result<String> {
    let value = value.trim().to_ascii_lowercase();
    ensure!(
        value.len() <= 254
            && value.is_ascii()
            && !value.contains(['\r', '\n', ' ', '<', '>', '\t']),
        "invalid_input"
    );
    let address: lettre::Address = value
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid_input"))?;
    ensure!(address.to_string() == value, "invalid_input");
    Ok(value)
}
pub fn enroll(db: &Connection, user: &str, email: &str) -> Result<()> {
    let email = normalize_email(email)?;
    let taken: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM web_accounts WHERE email=? AND user_id<>?)",
        params![email, user],
        |r| r.get(0),
    )?;
    ensure!(!taken, "conflict");
    db.execute("INSERT INTO web_accounts(user_id,email) VALUES(?,?) ON CONFLICT(user_id) DO UPDATE SET email=excluded.email",params![user,email])?;
    db.execute(
        "UPDATE web_sessions SET revoked_at=? WHERE user_id=? AND revoked_at IS NULL",
        params![now(), user],
    )?;
    db.execute(
        "UPDATE web_challenges SET attempts=5 WHERE user_id=?",
        [user],
    )?;
    Ok(())
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailConfig {
    pub server: String,
    pub port: u16,
    pub from: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tls: String,
}
impl MailConfig {
    pub fn load(path: &Path, development: bool) -> Result<Self> {
        let m = fs::symlink_metadata(path)?;
        ensure!(
            m.is_file()
                && !m.file_type().is_symlink()
                && m.nlink() == 1
                && m.mode() & 0o077 == 0
                && [0, unsafe { libc::geteuid() }].contains(&m.uid()),
            "unsafe private mail configuration"
        );
        let value: Self = toml::from_str(&fs::read_to_string(path)?)
            .map_err(|_| anyhow::anyhow!("invalid mail configuration"))?;
        normalize_email(&value.from)?;
        ensure!(
            value.port > 0
                && !value.server.is_empty()
                && value.server.len() <= 253
                && !value.server.chars().any(char::is_control),
            "invalid mail server"
        );
        ensure!(
            value.username.is_some() == value.password.is_some(),
            "SMTP username and password must be supplied together"
        );
        ensure!(
            matches!(value.tls.as_str(), "implicit" | "starttls")
                || (development
                    && value.tls == "development"
                    && value
                        .server
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())),
            "SMTP requires verified TLS"
        );
        Ok(value)
    }
    fn transport(&self) -> Result<SmtpTransport> {
        let mut builder = match self.tls.as_str() {
            "implicit" => SmtpTransport::relay(&self.server)?,
            "starttls" => SmtpTransport::starttls_relay(&self.server)?,
            "development" => SmtpTransport::builder_dangerous(&self.server),
            _ => bail!("invalid mail transport"),
        }
        .port(self.port)
        .timeout(Some(Duration::from_secs(8)));
        if let (Some(user), Some(password)) = (&self.username, &self.password) {
            builder = builder.credentials(Credentials::new(user.clone(), password.clone()));
        }
        Ok(builder.build())
    }
    fn send(&self, message: Message) -> Result<()> {
        self.transport()?.send(&message)?;
        Ok(())
    }
    fn deliver(&self, address: &str, code: &str) -> Result<()> {
        let message=Message::builder().from(self.from.parse()?).to(address.parse()?).subject("Your cpgit sign-in code").body(format!("Your cpgit sign-in code is {code}.\n\nIt expires in 10 minutes and works once. If you did not request this code, ignore this email.\n"))?;
        self.send(message)
    }
    fn deliver_invitation(&self, address: &str, origin: &str, token: &str) -> Result<()> {
        self.send(invitation_message(&self.from, address, origin, token)?)
    }
}
struct Challenge {
    secret: String,
    delivery: Option<(String, String)>,
}
fn limit(db: &Connection, bucket: &str, max: i64) -> Result<()> {
    let window = now() / 3600;
    db.execute("INSERT INTO web_login_limits(bucket,window,attempts) VALUES(?,?,1) ON CONFLICT(bucket) DO UPDATE SET attempts=CASE WHEN window=excluded.window THEN attempts+1 ELSE 1 END,window=excluded.window",params![bucket,window])?;
    let count: i64 = db.query_row(
        "SELECT attempts FROM web_login_limits WHERE bucket=?",
        [bucket],
        |r| r.get(0),
    )?;
    ensure!(count <= max, "rate_limited");
    Ok(())
}
fn prepare(db: &Connection, email: &str) -> Result<Challenge> {
    let email = normalize_email(email)?;
    limit(db, "all-login-requests", 300)?;
    let secret = crate::secret()?;
    let user:Option<(String,i64)>=db.query_row("SELECT u.id,u.version FROM web_accounts a JOIN users u ON u.id=a.user_id WHERE a.email=? AND u.enabled=1",[&email],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let Some((user, version)) = user else {
        return Ok(Challenge {
            secret,
            delivery: None,
        });
    };
    // Limits apply before issuing a replacement; requesting another code cannot
    // reset the hourly guess budget or turn a disabled account into an oracle.
    if limit(db, &format!("request:{user}"), 6).is_err() {
        return Ok(Challenge {
            secret,
            delivery: None,
        });
    }
    if store::denied(db, "user", &user)? {
        return Ok(Challenge {
            secret,
            delivery: None,
        });
    }
    let code = loop {
        let entropy = crate::secret()?;
        let n = u32::from_str_radix(&entropy[..8], 16)?;
        if n < 4_200_000_000 {
            break format!("{:08}", n % 100_000_000);
        }
    };
    // Requesting a code does not prove mailbox access. Only a successful
    // sign-in (or a policy change) should retire an outstanding invitation.
    db.execute(
        "UPDATE web_challenges SET attempts=5 WHERE user_id=? AND code_hash!='invite'",
        [&user],
    )?;
    db.execute(
        "DELETE FROM web_challenges WHERE expires_at<?",
        [now() - 86400],
    )?;
    db.execute("INSERT INTO web_challenges(id_hash,user_id,user_version,code_hash,expires_at,created_at) VALUES(?,?,?,?,?,?)",params![digest(secret.as_bytes()),user,version,digest(format!("{secret}:{code}").as_bytes()),now()+OTP_SECONDS,now()])?;
    Ok(Challenge {
        secret,
        delivery: Some((email, code)),
    })
}
fn verify(db: &mut Connection, secret: &str, code: &str, previous: Option<&str>) -> Result<String> {
    ensure!(
        secret.len() == 64 && code.len() == 8 && code.bytes().all(|b| b.is_ascii_digit()),
        "unauthorized"
    );
    let tx = db.transaction()?;
    let row:Option<(String,i64,String,i64,i64,bool)>=tx.query_row("SELECT user_id,user_version,code_hash,expires_at,attempts,delivered FROM web_challenges WHERE id_hash=?",[digest(secret.as_bytes())],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?;
    let Some((user, version, hash, expiry, attempts, delivered)) = row else {
        bail!("unauthorized")
    };
    // Commit a failed attempt before reporting it, so a transaction rollback
    // cannot restore guesses. Audit failure still prevents a successful login.
    tx.execute(
        "UPDATE web_challenges SET attempts=attempts+1 WHERE id_hash=?",
        [digest(secret.as_bytes())],
    )?;
    let limited = limit(&tx, &format!("verify:{user}"), 30).is_err();
    let current: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND enabled=1 AND version=?)",
        params![user, version],
        |r| r.get(0),
    )?;
    let equal = bool::from(
        digest(format!("{secret}:{code}").as_bytes())
            .as_bytes()
            .ct_eq(hash.as_bytes()),
    );
    if !current
        || expiry <= now()
        || attempts >= 5
        || !delivered
        || limited
        || !equal
        || store::denied(&tx, "user", &user)?
    {
        tx.commit()?;
        bail!("unauthorized")
    }
    issue_session(tx, &user, version, previous)
}

fn issue_session(
    tx: rusqlite::Transaction<'_>,
    user: &str,
    version: i64,
    previous: Option<&str>,
) -> Result<String> {
    let session = crate::secret()?;
    if let Some(previous) = previous {
        tx.execute(
            "UPDATE web_sessions SET revoked_at=COALESCE(revoked_at,?) WHERE id_hash=?",
            params![now(), digest(previous.as_bytes())],
        )?;
    }
    tx.execute(
        "UPDATE web_challenges SET attempts=5 WHERE user_id=?",
        [user],
    )?;
    tx.execute(
        "DELETE FROM web_sessions WHERE expires_at<?",
        [now() - 86400],
    )?;
    let created_at = now();
    tx.execute(
        "INSERT INTO web_sessions(id_hash,user_id,user_version,expires_at,created_at) VALUES(?,?,?,?,?)",
        params![digest(session.as_bytes()),user,version,created_at + SESSION_SECONDS,created_at],
    )?;
    store::audit(
        &tx,
        user,
        "web.sign_in",
        user,
        "completed",
        &id(),
        json!({}),
    )?;
    tx.commit()?;
    Ok(session)
}

// The invitation is a separate kind of challenge. Its lookup key cannot
// collide with an OTP handle for the same secret. Account edits, sign-in and
// offline recovery invalidate both via the existing attempts=5 fence.
fn invitation_hash(token: &str) -> Result<String> {
    ensure!(
        token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "unauthorized"
    );
    Ok(digest(format!("invite:{token}").as_bytes()))
}

fn prepare_invitation(db: &Connection, user: &str) -> Result<String> {
    let token = crate::secret()?;
    db.execute(
        "DELETE FROM web_challenges WHERE expires_at<?",
        [now() - 86400],
    )?;
    let issued_at = now();
    let inserted = db.execute(
        "INSERT INTO web_challenges(id_hash,user_id,user_version,code_hash,expires_at,created_at)
         SELECT ?,id,version,'invite',?,? FROM users WHERE id=? AND enabled=1",
        params![
            invitation_hash(&token)?,
            issued_at + INVITATION_SECONDS,
            issued_at,
            user
        ],
    )?;
    ensure!(inserted == 1, "unauthorized");
    Ok(token)
}

fn invitation(
    db: &mut Connection,
    token: &str,
    previous: Option<&str>,
    accept: bool,
) -> Result<Reply> {
    let key = invitation_hash(token)?;
    let tx = db.transaction()?;
    let (user, version, email): (String, i64, String) = tx
        .query_row(
            "SELECT u.id,u.version,a.email FROM web_challenges c
         JOIN users u ON u.id=c.user_id JOIN web_accounts a ON a.user_id=u.id
         WHERE c.id_hash=? AND c.code_hash='invite' AND c.attempts=0 AND c.delivered=1
         AND c.expires_at>? AND u.enabled=1 AND u.version=c.user_version",
            params![key, now()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .context("unauthorized")?;
    ensure!(!store::denied(&tx, "user", &user)?, "unauthorized");
    if let Some(session) = previous {
        match caller(&tx, session) {
            Ok(active) => ensure!(active.user_id == user, "conflict"),
            Err(e) if e.to_string() == "unauthorized" => (),
            Err(e) => return Err(e),
        }
    }
    if !accept {
        return Ok(Reply(200, json!({"email":email})));
    }
    // Validate and consume inside the same transaction as session creation
    // and the sign-in audit. No session is issued on an audit failure.
    let session = issue_session(tx, &user, version, previous)?;
    Ok(Reply(200, json!({"session":session})))
}
pub fn csrf(session: &str) -> String {
    digest(format!("web-csrf:{session}").as_bytes())
}
pub fn caller(db: &Connection, session: &str) -> Result<Caller> {
    ensure!(
        session.len() == 64 && session.bytes().all(|b| b.is_ascii_hexdigit()),
        "unauthorized"
    );
    let row:Option<(String,bool)>=db.query_row("SELECT u.id,u.service_admin FROM web_sessions s JOIN users u ON u.id=s.user_id JOIN web_accounts a ON a.user_id=u.id WHERE s.id_hash=? AND s.revoked_at IS NULL AND s.expires_at>? AND s.user_version=u.version AND u.enabled=1",params![digest(session.as_bytes()),now()],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let (user, admin) = row.context("unauthorized")?;
    ensure!(!store::denied(db, "user", &user)?, "unauthorized");
    Ok(Caller {
        token_id: format!("web:{}", digest(session.as_bytes())),
        user_id: user,
        admin,
        scopes: vec!["read".into(), "manage".into(), "keys".into()],
        repositories: vec![],
    })
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.get(key).and_then(Value::as_str).context("invalid_input")
}
fn check_csrf(body: &Value, session: &str) -> Result<()> {
    ensure!(
        bool::from(
            field(body, "csrf")?
                .as_bytes()
                .ct_eq(csrf(session).as_bytes())
        ),
        "forbidden"
    );
    Ok(())
}
/// This transport is reachable only by the configured web UID. Its session
/// credential is never accepted by the existing operator management socket.
pub fn dispatch(shared: &Shared, path: &str, body: &Value, peer_uid: u32) -> Result<Reply> {
    {
        let core = shared
            .lock()
            .map_err(|_| anyhow::anyhow!("service unavailable"))?;
        ensure!(core.cfg.web_uid == Some(peer_uid), "forbidden");
        core.cfg.verify_volume()?;
    }
    if path == "/browse" {
        return crate::browse::dispatch(shared, peer_uid, body);
    }
    if path == "/login/request" {
        let (challenge, mail) = {
            let core = shared.lock().unwrap();
            let mail = MailConfig::load(
                core.cfg
                    .web_mail_file
                    .as_deref()
                    .context("mail unavailable")?,
                core.cfg.development,
            )?;
            (prepare(&core.db, field(body, "email")?)?, mail)
        };
        if let Some((email, code)) = challenge.delivery
            && let Ok(permit) = MAIL_SLOTS.try_acquire()
        {
            let shared = shared.clone();
            let key = digest(challenge.secret.as_bytes());
            std::thread::spawn(move || {
                let _permit = permit;
                // Return immediately for both known and unknown emails.
                // Neither SMTP latency nor delivery failure is an account oracle.
                if mail.deliver(&email, &code).is_ok() {
                    if let Ok(core) = shared.lock() {
                        let _ = core.db.execute(
                            "UPDATE web_challenges SET delivered=1 WHERE id_hash=?",
                            [key],
                        );
                    }
                } else {
                    eprintln!(
                        "gitsvc: sign-in email delivery failed; check the private mail configuration"
                    );
                }
            });
        }
        return Ok(Reply(200, json!({"challenge":challenge.secret})));
    }
    if path == "/admin/create_user" {
        return create_user(shared, body);
    }
    let mut core = shared.lock().unwrap();
    if matches!(path, "/invite/preview" | "/invite/accept") {
        return invitation(
            &mut core.db,
            field(body, "token")?,
            body["previous_session"].as_str(),
            path == "/invite/accept",
        );
    }
    if path == "/login/verify" {
        return Ok(Reply(
            200,
            json!({"session":verify(&mut core.db,field(body,"challenge")?,field(body,"code")?,body["previous_session"].as_str())?}),
        ));
    }
    let session = field(body, "session")?;
    let actor = caller(&core.db, session)?;
    if path == "/session" {
        return Ok(Reply(
            200,
            json!({"user_id":actor.user_id,"admin":actor.admin,"csrf":csrf(session),"display_name":core.db.query_row("SELECT display_name FROM users WHERE id=?",[&actor.user_id],|r|r.get::<_,String>(0))?}),
        ));
    }
    if path == "/logout" {
        check_csrf(body, session)?;
        let tx = core.db.transaction()?;
        tx.execute(
            "UPDATE web_sessions SET revoked_at=? WHERE id_hash=?",
            params![now(), digest(session.as_bytes())],
        )?;
        store::audit(
            &tx,
            &actor.user_id,
            "web.sign_out",
            &actor.user_id,
            "completed",
            &id(),
            json!({}),
        )?;
        tx.commit()?;
        return Ok(Reply(200, json!({})));
    }
    if path.starts_with("/upload/") {
        check_csrf(body, session)?;
        return upload(&mut core, &actor, path, body);
    }
    ensure!(path == "/request", "not_found");
    let method = field(body, "method")?;
    let target = field(body, "path")?;
    ensure!(
        target.len() <= 2048
            && target.starts_with("/v1/")
            && !target.contains(['\r', '\n', '%', '\\', '#'])
            && !target.contains(".."),
        "invalid_input"
    );
    let (target, query) = target.split_once('?').unwrap_or((target, ""));
    // Operator-token creation and bridge impersonation are deliberately absent.
    ensure!(
        !target.starts_with("/v1/tokens")
            && target != "/v1/uploads"
            && !body["body"]
                .as_object()
                .is_some_and(|o| o.contains_key("acting_user_id")),
        "forbidden"
    );
    let mut headers = HeaderMap::new();
    if method != "GET" {
        check_csrf(body, session)?;
    }
    if let Some(v) = body["version"].as_i64() {
        headers.insert("if-match", format!("\"{v}\"").parse()?);
    }
    if let Some(v) = body["idempotency_key"].as_str() {
        headers.insert("idempotency-key", v.parse()?);
    }
    crate::api::manage_as(
        &mut core,
        &actor,
        method,
        target,
        query,
        &headers,
        body.get("body").cloned().unwrap_or(json!({})),
        &id(),
    )
}
fn create_user(shared: &Shared, body: &Value) -> Result<Reply> {
    let session = field(body, "session")?;
    let mut core = shared
        .lock()
        .map_err(|_| anyhow::anyhow!("service unavailable"))?;
    let actor = caller(&core.db, session)?;
    ensure!(actor.admin, "forbidden");
    check_csrf(body, session)?;
    let display_name = field(body, "display_name")?;
    let recipient = normalize_email(field(body, "email")?)?;
    let invite = body["invite"].as_bool().context("invalid_input")?;
    let origin = if invite {
        Some(validate_public_origin(
            field(body, "public_origin")?,
            core.cfg.development,
        )?)
    } else {
        None
    };
    // The invitation can only accompany a fresh, audited creation. The same
    // normalized address is committed and used for the SMTP envelope.
    let mut reply = crate::api::manage_as(
        &mut core,
        &actor,
        "POST",
        "/v1/users",
        "",
        &HeaderMap::new(),
        json!({"display_name":display_name,"email":recipient}),
        &id(),
    )?;
    if let Some(origin) = origin {
        let Ok(token) = field(&reply.1, "id").and_then(|user| prepare_invitation(&core.db, user))
        else {
            reply.1["invitation"] = json!("failed");
            return Ok(reply);
        };
        let mail_path = core.cfg.web_mail_file.clone();
        let development = core.cfg.development;
        drop(core);
        reply.1["invitation"] = json!(send_invitation(
            shared.clone(),
            mail_path.as_deref(),
            development,
            recipient,
            origin,
            token
        ));
    }
    Ok(reply)
}

// Invitations share the delivery limit but cannot occupy the last sign-in slot.
fn invitation_permits() -> Option<(SemaphorePermit<'static>, SemaphorePermit<'static>)> {
    let invitation = INVITATION_SLOTS.try_acquire().ok()?;
    Some((invitation, MAIL_SLOTS.try_acquire().ok()?))
}

fn send_invitation(
    shared: Shared,
    path: Option<&Path>,
    development: bool,
    recipient: String,
    origin: String,
    token: String,
) -> &'static str {
    let Some(permits) = invitation_permits() else {
        return "busy";
    };
    let Some(mail) = path.and_then(|path| MailConfig::load(path, development).ok()) else {
        eprintln!("gitsvc: invitation email unavailable, check the private mail configuration");
        return "failed";
    };
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let worker = std::thread::Builder::new().spawn(move || {
        let _permits = permits;
        // This worker can finish after the browser times out. Never revive an
        // invitation superseded by a sign-in or enrollment change in flight.
        let sent = mail.deliver_invitation(&recipient, &origin, &token).and_then(|()| {
            let core = shared.lock().map_err(|_| anyhow::anyhow!("service unavailable"))?;
            let changed = core.db.execute(
                "UPDATE web_challenges SET delivered=1 WHERE id_hash=? AND attempts=0 AND expires_at>?",
                params![invitation_hash(&token)?, now()],
            )?;
            ensure!(changed == 1, "invitation no longer valid");
            Ok(())
        }).is_ok();
        if !sent {
            eprintln!(
                "gitsvc: invitation email delivery failed, check the private mail configuration"
            );
        }
        let _ = sender.send(sent);
    });
    if worker.is_err() {
        return "failed";
    }
    // The private RPC times out after 10 seconds. An SMTP worker can still
    // finish after this wait, so a timeout must not imply a definite failure.
    match receiver.recv_timeout(Duration::from_secs(6)) {
        Ok(true) => "accepted",
        Ok(false) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => "failed",
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => "unconfirmed",
    }
}
fn upload(
    core: &mut crate::policy::Core,
    actor: &Caller,
    path: &str,
    body: &Value,
) -> Result<Reply> {
    ensure!(actor.admin, "forbidden");
    use base64::Engine;
    if path == "/upload/start" {
        let manifest: crate::jobs::Manifest = serde_json::from_value(body["manifest"].clone())
            .map_err(|_| anyhow::anyhow!("invalid_input"))?;
        crate::jobs::validate_manifest(&core.cfg, &manifest)?;
        ensure!(
            manifest.bundle_bytes <= core.cfg.default_repository_bytes.min(i64::MAX as u64),
            "too_large"
        );
        let count: i64 = core.db.query_row(
            "SELECT count(*) FROM web_uploads WHERE finished=0 AND last_activity>?",
            [now() - 300],
            |r| r.get(0),
        )?;
        ensure!(count < (core.cfg.max_uploads as i64), "rate_limited");
        crate::git::capacity(
            &core.cfg,
            core.reserved(),
            manifest.bundle_bytes.saturating_mul(2),
        )?;
        let upload = id();
        let dir = core.cfg.data_root.join("uploads").join(&upload);
        fs::create_dir(&dir)?;
        let file = crate::config::nofollow(&dir.join("bundle"), true)?;
        file.sync_all()?;
        fs::File::open(&dir)?.sync_all()?;
        fs::File::open(dir.parent().unwrap())?.sync_all()?;
        let tx = core.db.transaction()?;
        tx.execute("INSERT INTO web_uploads(id,user_id,manifest,expected_bytes,created_at,last_activity) VALUES(?,?,?,?,?,?)",params![upload,actor.user_id,json!(manifest).to_string(),manifest.bundle_bytes as i64,now(),now()])?;
        store::audit(
            &tx,
            &actor.user_id,
            "web.upload",
            &upload,
            "intent",
            &id(),
            json!({"bytes":manifest.bundle_bytes}),
        )?;
        tx.commit()?;
        return Ok(Reply(201, json!({"upload_id":upload})));
    }
    let upload = field(body, "upload_id")?;
    ensure!(crate::valid_id(upload), "invalid_input");
    let (owner,manifest,expected,received,finished):(String,String,u64,u64,bool)=core.db.query_row("SELECT user_id,manifest,expected_bytes,received_bytes,finished FROM web_uploads WHERE id=?",[upload],|r|Ok((r.get(0)?,r.get(1)?,r.get::<_,i64>(2)? as u64,r.get::<_,i64>(3)? as u64,r.get(4)?))).optional()?.context("not_found")?;
    ensure!(owner == actor.user_id, "not_found");
    if !finished {
        let active: bool = core.db.query_row(
            "SELECT last_activity>? FROM web_uploads WHERE id=?",
            params![now() - 300, upload],
            |r| r.get(0),
        )?;
        if !active {
            let count: i64 = core.db.query_row(
                "SELECT count(*) FROM web_uploads WHERE finished=0 AND last_activity>?",
                [now() - 300],
                |r| r.get(0),
            )?;
            ensure!(count < (core.cfg.max_uploads as i64), "rate_limited");
            crate::git::capacity(&core.cfg, core.reserved(), expected - received)?;
        }
        core.db.execute(
            "UPDATE web_uploads SET last_activity=? WHERE id=?",
            params![now(), upload],
        )?;
    }
    if path == "/upload/status" {
        return Ok(Reply(
            200,
            json!({"upload_id":upload,"manifest":serde_json::from_str::<Value>(&manifest)?,"next_offset":received,"finished":finished}),
        ));
    }
    let path_bundle = core
        .cfg
        .data_root
        .join("uploads")
        .join(upload)
        .join("bundle");
    if path == "/upload/chunk" {
        ensure!(!finished, "conflict");
        let offset = body["offset"].as_u64().context("invalid_input")?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(field(body, "data")?)
            .map_err(|_| anyhow::anyhow!("invalid_input"))?;
        ensure!(
            !bytes.is_empty()
                && bytes.len() <= 512 << 10
                && offset <= received
                && offset.saturating_add(bytes.len() as u64) <= expected,
            "invalid_input"
        );
        let meta = fs::symlink_metadata(&path_bundle)?;
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink() && meta.nlink() == 1,
            "unsafe upload"
        );
        let mut file = crate::config::nofollow(&path_bundle, false)?;
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(offset))?;
        if offset < received {
            ensure!(offset + bytes.len() as u64 <= received, "conflict");
            let mut prior = vec![0; bytes.len()];
            file.read_exact(&mut prior)?;
            ensure!(prior == bytes, "conflict");
            return Ok(Reply(200, json!({"next_offset":offset+bytes.len() as u64})));
        }
        crate::git::capacity(
            &core.cfg,
            core.reserved().saturating_sub(expected - received),
            bytes.len() as u64,
        )?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        core.db.execute(
            "UPDATE web_uploads SET received_bytes=? WHERE id=?",
            params![(offset + bytes.len() as u64) as i64, upload],
        )?;
        return Ok(Reply(200, json!({"next_offset":offset+bytes.len() as u64})));
    }
    ensure!(
        path == "/upload/finish" && received == expected,
        "invalid_input"
    );
    if !finished {
        let manifest: Value = serde_json::from_str(&manifest)?;
        let tx = core.db.transaction()?;
        // Existing import jobs perform the full checksum and native validation.
        tx.execute(
            "INSERT INTO uploads(id,manifest,bytes,created_at) VALUES(?,?,?,?)",
            params![upload, manifest.to_string(), expected as i64, now()],
        )?;
        tx.execute("UPDATE web_uploads SET finished=1 WHERE id=?", [upload])?;
        store::audit(
            &tx,
            &actor.user_id,
            "web.upload",
            upload,
            "completed",
            &id(),
            json!({"bytes":expected}),
        )?;
        tx.commit()?;
    }
    Ok(Reply(200, json!({"upload_id":upload})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, policy::Core};
    use std::sync::{Arc, Mutex};
    fn fixture() -> (tempfile::TempDir, Core, String) {
        let temp = tempfile::tempdir().unwrap();
        let cfg = Config {
            data_root: temp.path().join("data"),
            runtime_root: temp.path().join("run"),
            executable: std::env::current_exe().unwrap(),
            development: true,
            web_uid: Some(unsafe { libc::geteuid() }),
            web_gid: Some(unsafe { libc::getegid() }),
            web_mail_file: Some(temp.path().join("mail.toml")),
            minimum_free_bytes: 0,
            minimum_free_percent: 0,
            minimum_free_inodes: 0,
            ..Config::default()
        };
        let boot = store::bootstrap_with_email(&cfg, Some("owner@example.com")).unwrap();
        let core = Core::new(cfg).unwrap();
        (temp, core, boot["user_id"].as_str().unwrap().into())
    }
    fn issued(core: &Core, email: &str) -> (String, String) {
        let challenge = prepare(&core.db, email).unwrap();
        let code = challenge.delivery.unwrap().1;
        core.db
            .execute(
                "UPDATE web_challenges SET delivered=1 WHERE id_hash=?",
                [digest(challenge.secret.as_bytes())],
            )
            .unwrap();
        (challenge.secret, code)
    }
    fn login(core: &mut Core, email: &str) -> String {
        let (secret, code) = issued(core, email);
        verify(&mut core.db, &secret, &code, None).unwrap()
    }
    fn assert_session_lifetime(db: &Connection, session: &str) {
        let seconds: i64 = db
            .query_row(
                "SELECT expires_at-created_at FROM web_sessions WHERE id_hash=?",
                [digest(session.as_bytes())],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(seconds, 30 * 86400);
    }
    #[test]
    fn otp_is_single_use_hashed_and_expires() {
        let (_temp, mut core, _) = fixture();
        let (secret, code) = issued(&core, "owner@example.com");
        let stored: String = core
            .db
            .query_row("SELECT code_hash FROM web_challenges", [], |r| r.get(0))
            .unwrap();
        assert_ne!(stored, code);
        assert_ne!(stored, digest(code.as_bytes()));
        let session = verify(&mut core.db, &secret, &code, None).unwrap();
        assert_session_lifetime(&core.db, &session);
        assert!(caller(&core.db, &session).unwrap().admin);
        assert!(store::authenticate(&core.db, &session).unwrap().is_none());
        assert!(verify(&mut core.db, &secret, &code, None).is_err());
        let (next_secret, next_code) = issued(&core, "owner@example.com");
        let rotated = verify(&mut core.db, &next_secret, &next_code, Some(&session)).unwrap();
        assert_ne!(session, rotated);
        assert!(caller(&core.db, &session).is_err());
        assert!(caller(&core.db, &rotated).is_ok());
        let (secret, code) = issued(&core, "owner@example.com");
        core.db
            .execute("UPDATE web_challenges SET expires_at=?", [now() - 1])
            .unwrap();
        assert!(verify(&mut core.db, &secret, &code, None).is_err());
    }
    #[test]
    fn wrong_guesses_commit_and_replacement_does_not_reset_budget() {
        let (_temp, mut core, _) = fixture();
        let (secret, code) = issued(&core, "owner@example.com");
        let wrong = if code == "00000000" {
            "11111111"
        } else {
            "00000000"
        };
        for _ in 0..5 {
            assert!(verify(&mut core.db, &secret, wrong, None).is_err());
        }
        assert!(verify(&mut core.db, &secret, &code, None).is_err());
        for _ in 0..6 {
            let c = prepare(&core.db, "owner@example.com").unwrap();
            if let Some((_, code)) = c.delivery {
                core.db
                    .execute("UPDATE web_challenges SET delivered=1", [])
                    .unwrap();
                for _ in 0..5 {
                    let wrong = if code == "00000000" {
                        "11111111"
                    } else {
                        "00000000"
                    };
                    assert!(verify(&mut core.db, &c.secret, wrong, None).is_err());
                }
            }
        }
        assert!(
            prepare(&core.db, "owner@example.com")
                .unwrap()
                .delivery
                .is_none()
        );
        assert!(
            prepare(&core.db, "unknown@example.com")
                .unwrap()
                .delivery
                .is_none()
        );
    }
    #[test]
    fn undelivered_codes_and_audit_failure_cannot_issue_sessions() {
        let (_temp, mut core, _) = fixture();
        let challenge = prepare(&core.db, "owner@example.com").unwrap();
        let code = challenge.delivery.unwrap().1;
        assert!(verify(&mut core.db, &challenge.secret, &code, None).is_err());
        core.db
            .execute("UPDATE web_challenges SET delivered=1", [])
            .unwrap();
        core.db.execute_batch("CREATE TRIGGER fail_web_audit BEFORE INSERT ON audit_events WHEN NEW.action='web.sign_in' BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        assert!(verify(&mut core.db, &challenge.secret, &code, None).is_err());
        assert_eq!(
            core.db
                .query_row("SELECT count(*) FROM web_sessions", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn policy_changes_logout_email_change_and_expiry_invalidate_sessions() {
        let (_temp, mut core, user) = fixture();
        let session = login(&mut core, "owner@example.com");
        core.db
            .execute(
                "UPDATE users SET enabled=0,version=version+1 WHERE id=?",
                [&user],
            )
            .unwrap();
        assert!(caller(&core.db, &session).is_err());
        core.db
            .execute("UPDATE users SET enabled=1 WHERE id=?", [&user])
            .unwrap();
        assert!(caller(&core.db, &session).is_err());
        let session = login(&mut core, "owner@example.com");
        enroll(&core.db, &user, "changed@example.com").unwrap();
        assert!(caller(&core.db, &session).is_err());
        let session = login(&mut core, "changed@example.com");
        core.db
            .execute("UPDATE web_sessions SET expires_at=?", [now() - 1])
            .unwrap();
        assert!(caller(&core.db, &session).is_err());
        let session = login(&mut core, "changed@example.com");
        let shared = Arc::new(Mutex::new(core));
        let peer = unsafe { libc::geteuid() };
        assert!(
            dispatch(
                &shared,
                "/logout",
                &json!({"session":session,"csrf":"wrong"}),
                peer
            )
            .is_err()
        );
        dispatch(
            &shared,
            "/logout",
            &json!({"session":session,"csrf":csrf(&session)}),
            peer,
        )
        .unwrap();
        assert!(caller(&shared.lock().unwrap().db, &session).is_err());
    }
    #[test]
    fn web_peer_sessions_csrf_and_admin_scope_are_enforced() {
        let (_temp, mut core, user) = fixture();
        let admin = login(&mut core, "owner@example.com");
        let member = id();
        core.db
            .execute(
                "INSERT INTO users(id,display_name,enabled,created_at) VALUES(?,'Member',1,?)",
                params![member, now()],
            )
            .unwrap();
        enroll(&core.db, &member, "member@example.com").unwrap();
        let session = login(&mut core, "member@example.com");
        let shared = Arc::new(Mutex::new(core));
        let peer = unsafe { libc::geteuid() };
        let request = json!({"session":session,"csrf":csrf(&session),"method":"POST","path":"/v1/users","body":{"display_name":"Escalate"}});
        assert!(dispatch(&shared, "/request", &request, peer + 1).is_err());
        assert!(dispatch(&shared, "/request", &request, peer).is_err());
        let mut request = request;
        request["session"] = json!(admin);
        request["csrf"] = json!("wrong");
        assert!(dispatch(&shared, "/request", &request, peer).is_err());
        request["csrf"] = json!(csrf(&admin));
        request["path"] = json!("/v1/tokens");
        request["body"] = json!({"user_id":user,"scopes":["admin"]});
        assert!(dispatch(&shared, "/request", &request, peer).is_err());
        request["path"] = json!("/v1/repositories/anything");
        request["body"] = json!({"acting_user_id":member});
        assert!(dispatch(&shared, "/request", &request, peer).is_err());
        let core = shared.lock().unwrap();
        core.db
            .execute("UPDATE users SET service_admin=0 WHERE id=?", [user])
            .unwrap();
        assert!(!caller(&core.db, &admin).unwrap().admin);
        core.db.execute("INSERT INTO emergency_denies(id,target_type,target_id,reason,actor,created_at) VALUES(?,'user',?,'test','service',?)",params![id(),member,now()]).unwrap();
        assert!(caller(&core.db, &session).is_err());
    }
    #[test]
    fn schema_migration_audit_failure_rolls_back_auth_tables() {
        let (_temp, core, _) = fixture();
        let cfg = core.cfg.clone();
        core.db.execute_batch("DROP TABLE pull_receipts; DROP TABLE pull_events; DROP TABLE pull_requests; DROP TABLE url_imports;DROP TABLE web_uploads;DROP TABLE web_login_limits;DROP TABLE web_sessions;DROP TABLE web_challenges;DROP TABLE web_accounts;DELETE FROM schema_migrations WHERE version>=5;CREATE TRIGGER web_schema_fault BEFORE INSERT ON audit_events WHEN NEW.action='service.schema_migration' BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        drop(core);
        assert!(store::open(&cfg).is_err());
        let db = Connection::open(cfg.data_root.join("control/service.sqlite3")).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='web_accounts'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        db.execute_batch("DROP TRIGGER web_schema_fault").unwrap();
        drop(db);
        let db = store::open(&cfg).unwrap();
        assert_eq!(
            db.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            store::SCHEMA_VERSION
        );
    }
    #[test]
    fn slow_invitations_leave_capacity_for_sign_in() {
        let invitations: Vec<_> = (1..MAIL_WORKERS)
            .map(|_| invitation_permits().unwrap())
            .collect();
        assert!(invitation_permits().is_none());
        let sign_in = MAIL_SLOTS.try_acquire().unwrap();
        assert!(MAIL_SLOTS.try_acquire().is_err());
        drop(invitations);
        assert!(invitation_permits().is_some());
        drop(sign_in);
        assert_eq!(MAIL_SLOTS.available_permits(), MAIL_WORKERS);
    }

    #[test]
    fn invitation_is_single_use_and_independent_of_code_requests() {
        let (_temp, mut core, user) = fixture();
        let token = prepare_invitation(&core.db, &user).unwrap();
        let stored: String = core
            .db
            .query_row(
                "SELECT id_hash FROM web_challenges WHERE code_hash='invite'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(stored, token);
        assert_ne!(stored, digest(token.as_bytes()));
        assert!(invitation(&mut core.db, &token, None, false).is_err());
        assert!(invitation(&mut core.db, &token, None, true).is_err());
        core.db
            .execute("UPDATE web_challenges SET delivered=1", [])
            .unwrap();
        let (secret, code) = issued(&core, "owner@example.com");
        assert!(invitation(&mut core.db, &secret, None, true).is_err());
        assert!(verify(&mut core.db, &token, &code, None).is_err());
        for _ in 0..2 {
            let preview = invitation(&mut core.db, &token, None, false).unwrap();
            assert_eq!(preview.1, json!({"email":"owner@example.com"}));
        }
        core.db.execute_batch("CREATE TRIGGER fail_invite BEFORE INSERT ON audit_events WHEN NEW.action='web.sign_in' BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        assert!(invitation(&mut core.db, &token, None, true).is_err());
        assert_eq!(
            core.db
                .query_row("SELECT count(*) FROM web_sessions", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        core.db.execute_batch("DROP TRIGGER fail_invite").unwrap();
        let result = invitation(&mut core.db, &token, None, true).unwrap();
        let session = field(&result.1, "session").unwrap();
        assert_session_lifetime(&core.db, session);
        assert_eq!(caller(&core.db, session).unwrap().user_id, user);
        assert!(invitation(&mut core.db, &token, None, true).is_err());
        assert!(invitation(&mut core.db, &token, None, false).is_err());
        assert!(verify(&mut core.db, &secret, &code, None).is_err());
        let second = prepare_invitation(&core.db, &user).unwrap();
        core.db
            .execute("UPDATE web_challenges SET delivered=1", [])
            .unwrap();
        login(&mut core, "owner@example.com");
        assert!(invitation(&mut core.db, &second, None, true).is_err());
    }

    #[test]
    fn invitation_rechecks_current_policy_when_confirmed() {
        for change in [
            "UPDATE web_challenges SET expires_at=unixepoch()",
            "UPDATE users SET enabled=0",
            "UPDATE users SET version=version+1",
            "UPDATE web_challenges SET attempts=5",
            "INSERT INTO emergency_denies(id,target_type,target_id,reason,actor,created_at) SELECT 'test','user',id,'test','service',unixepoch() FROM users",
        ] {
            let (_temp, mut core, user) = fixture();
            let token = prepare_invitation(&core.db, &user).unwrap();
            core.db
                .execute("UPDATE web_challenges SET delivered=1", [])
                .unwrap();
            invitation(&mut core.db, &token, None, false).unwrap();
            core.db.execute(change, []).unwrap();
            assert!(
                invitation(&mut core.db, &token, None, true).is_err(),
                "{change}"
            );
            assert!(
                invitation(&mut core.db, &token, None, false).is_err(),
                "{change}"
            );
        }
    }

    #[test]
    fn invitation_origin_and_multipart_content_are_strict() {
        assert_eq!(
            validate_public_origin("https://git.example.test", false).unwrap(),
            "https://git.example.test"
        );
        assert!(validate_public_origin("http://127.0.0.1:8080", true).is_ok());
        assert!(validate_public_origin("http://[::1]:8080", true).is_ok());
        for (origin, development) in [
            ("http://127.0.0.1:8080", false),
            ("http://git.example.test", true),
            ("https://user:pass@git.example.test", false),
            ("https://git.example.test/", false),
            ("https://git.example.test/login", false),
            ("https://git.example.test?x=1", false),
            ("https://git.example.test#fragment", false),
            ("https://git.example.test:0", false),
            ("https://git.example.test:65536", false),
            ("https://git.example.test:bad", false),
            ("https://", false),
            ("ftp://git.example.test", false),
        ] {
            assert!(
                validate_public_origin(origin, development).is_err(),
                "{origin}"
            );
        }
        let token = "a".repeat(64);
        let message = invitation_message(
            "cpgit@example.com",
            "person@example.com",
            "https://git.example.test",
            &token,
        )
        .unwrap();
        let raw = String::from_utf8(message.formatted()).unwrap();
        for expected in [
            "Subject: You're invited to cpgit",
            "multipart/alternative",
            "text/plain",
            "text/html",
            "https://git.example.test/invite#",
        ] {
            assert!(raw.contains(expected), "{expected}");
        }
        assert!(!raw.contains("<img"));
        assert!(!raw.contains('?'));
        let (text, html) = invitation_bodies("https://git.example.test", &token);
        assert!(text.contains(&format!("https://git.example.test/invite#{token}")));
        assert!(text.contains("expires in one hour"));
        assert!(text.contains("ignore this email"));
        assert!(html.contains(&format!(
            "<a href=\"https://git.example.test/invite#{token}\""
        )));
        assert!(html.contains("background-color:#245bd6"));
        assert!(html.contains(">Accept invitation</a>"));
    }
}
