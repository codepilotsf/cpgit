use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use gitsvc::{api, config::Config, store};
use serde_json::{Value, json};
use std::{fs, io::Write, path::PathBuf};

#[derive(Parser)]
#[command(version, about = "Standalone private Git service and operator CLI")]
struct Cli {
    #[arg(long, global = true, default_value = "/etc/gitsvc/config.toml")]
    config: PathBuf,
    #[command(subcommand)]
    command: Commands,
}
#[derive(Subcommand)]
enum Commands {
    /// One isolated socket-activated HTTPS fetch worker; no daemon credentials.
    FetchWorker {
        #[arg(long)]
        fetch_config: PathBuf,
        #[arg(long)]
        listen: Option<PathBuf>,
    },
    /// Offline full-instance recovery archives; stop daemon, web, SSH and workers first.
    Backup {
        #[command(subcommand)]
        action: Backup,
    },
    /// Initialize a new service; prints the bootstrap token exactly once.
    Init {
        #[arg(long)]
        admin_email: Option<String>,
    },
    /// Run the daemon on its private Unix sockets.
    Serve,
    /// Run the separate browser service using its own non-secret configuration.
    Web {
        #[arg(long)]
        web_config: PathBuf,
    },
    /// Install fixed pre/post-receive entry points in a new or empty directory.
    InstallHooks,
    /// Call the authenticated management API. Use a mode-0600 token file.
    Api {
        method: String,
        path: String,
        #[arg(long)]
        json: Option<String>,
        #[arg(long)]
        body_file: Option<PathBuf>,
        #[arg(long)]
        token_file: PathBuf,
        #[arg(long)]
        if_match: Option<i64>,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Inspect operational readiness.
    Status {
        #[arg(long)]
        token_file: PathBuf,
    },
    /// Stage an operator-supplied bundle and manifest; API receives only an opaque ID.
    Stage {
        bundle: PathBuf,
        manifest: PathBuf,
        #[arg(long)]
        token_file: PathBuf,
    },
    /// Download an export artifact with permission checked for each bounded chunk.
    Download {
        operation_id: String,
        destination: PathBuf,
        #[arg(long)]
        token_file: PathBuf,
    },
    /// AuthorizedKeysCommand helper; arguments must be OpenSSH's %t and %k.
    AuthorizedKey { key_type: String, key_data: String },
    /// Restricted entry for a service-generated forced command (also used by tests).
    RestrictedLogin {
        #[arg(short = 'c')]
        command: String,
    },
    /// Fixed Git hook entry; invoked through service-controlled hooks.
    Hook {
        #[arg(long)]
        post: bool,
    },
    /// Offline recovery, only after stopping daemon, Git listener, and Git workers.
    Recover {
        #[arg(long)]
        workers_stopped: bool,
        #[command(subcommand)]
        action: Recovery,
    },
}
#[derive(Subcommand)]
enum Backup {
    /// Create a private, checksummed archive using an explicit host-file inventory.
    Create {
        #[arg(long)]
        workers_stopped: bool,
        #[arg(long)]
        inventory: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Validate every checksum, path and format version without restoring.
    Verify { archive: PathBuf },
    /// Restore to a new private recovery tree; never overwrite or start services.
    Restore {
        archive: PathBuf,
        destination: PathBuf,
        #[arg(long)]
        workers_stopped: bool,
    },
}
#[derive(Subcommand)]
enum Recovery {
    /// Issue a replacement operator token; existing credentials are not exposed.
    BootstrapToken,
    /// Block a user, key, or repository without the daemon.
    Deny {
        target_type: String,
        target_id: String,
        reason: String,
    },
    /// Reconcile interrupted session intents against current refs.
    Reconcile,
    /// Retry a failed durable operation after fixing its underlying fault.
    Retry { operation_id: String },
    /// Revoke a key/token or disable a user without a running daemon.
    Revoke {
        target_type: String,
        target_id: String,
    },
    /// Clear one explicit emergency deny; snapshot replay cannot clear it.
    ClearDeny { deny_id: String },
    /// Restore an existing operator's enabled administrator status.
    RestoreAdmin { user_id: String },
    /// Validate retained bytes and make an errored repository archived.
    Repair { repository_id: String },
}
fn token(path: &std::path::Path) -> Result<String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file()
            && !m.file_type().is_symlink()
            && m.permissions().mode() & 0o077 == 0
            && m.uid() == unsafe { libc::geteuid() },
        "token file must be private and owned by the current operator"
    );
    let token = fs::read_to_string(path)?.trim().to_owned();
    ensure!(
        token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid token file"
    );
    Ok(token)
}
fn call(
    cfg: &Config,
    token: &str,
    method: &str,
    path: &str,
    body: &Value,
    version: Option<i64>,
    idem: Option<&str>,
) -> Result<Value> {
    let (status, value) = api::client(
        &cfg.socket("management"),
        method,
        path,
        Some(token),
        body,
        version,
        idem,
    )?;
    ensure!(status < 400, "API returned {status}: {}", value);
    Ok(value)
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("gitsvc: {error:#}");
        std::process::exit(1);
    }
}
async fn run() -> Result<()> {
    unsafe {
        libc::umask(0o077);
    }
    let name = std::env::args_os()
        .next()
        .and_then(|p| PathBuf::from(p).file_name().map(|s| s.to_owned()));
    let name = name.and_then(|n| n.into_string().ok()).unwrap_or_default();
    if name == "gitsvc-askpass" {
        return gitsvc::fetch::askpass();
    }
    if name == "pre-receive" || name == "post-receive" {
        let cfg = Config::load(&PathBuf::from(
            std::env::var("GITSVC_CONFIG").context("missing fixed hook context")?,
        ))?;
        return gitsvc::ssh::hook(&cfg, name == "post-receive");
    }
    if name == "gitsvc-login" {
        let args: Vec<_> = std::env::args().skip(1).collect();
        ensure!(
            args.len() == 2 && args[0] == "-c",
            "interactive login is disabled"
        );
        let key = gitsvc::ssh::forced_identity(&args[1])?;
        let path = PathBuf::from("/etc/gitsvc/config.toml");
        let cfg = Config::load(&path)?;
        let code = gitsvc::ssh::session(&cfg, &path, key)?;
        std::process::exit(code);
    }
    let cli = Cli::parse();
    if let Commands::FetchWorker {
        fetch_config,
        listen,
    } = &cli.command
    {
        return gitsvc::fetch::serve(fetch_config, listen.as_deref());
    }
    if let Commands::Web { web_config } = &cli.command {
        return gitsvc::web::serve(web_config).await;
    }
    if let Commands::Backup { action } = &cli.command {
        let result = match action {
            Backup::Create {
                workers_stopped,
                inventory,
                output,
            } => {
                ensure!(
                    *workers_stopped,
                    "stop daemon, web, Git listeners and workers; pass --workers-stopped"
                );
                let cfg = Config::load(&cli.config)?;
                gitsvc::backup::create(&cfg, &cli.config, inventory, output)?
            }
            Backup::Verify { archive } => {
                json!({"status":"verified","manifest":gitsvc::backup::verify(archive)?})
            }
            Backup::Restore {
                archive,
                destination,
                workers_stopped,
            } => {
                ensure!(
                    *workers_stopped,
                    "replacement services and workers must be stopped; pass --workers-stopped"
                );
                gitsvc::backup::restore(archive, destination)?
            }
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    let cfg = Config::load(&cli.config)?;
    match cli.command {
        Commands::Backup { .. } => unreachable!(),
        Commands::Init { admin_email } => println!(
            "{}",
            serde_json::to_string_pretty(&store::bootstrap_with_email(
                &cfg,
                admin_email.as_deref()
            )?)?
        ),
        Commands::Serve => api::serve(cfg).await?,
        Commands::Web { .. } => unreachable!(),
        Commands::FetchWorker { .. } => unreachable!(),
        Commands::InstallHooks => gitsvc::ssh::install_hooks(&cfg)?,
        Commands::Api {
            method,
            path,
            json: input,
            body_file,
            token_file,
            if_match,
            idempotency_key,
        } => {
            ensure!(
                input.is_none() || body_file.is_none(),
                "use --json or --body-file"
            );
            let body = if let Some(file) = body_file {
                serde_json::from_slice(&fs::read(file)?)?
            } else {
                serde_json::from_str(input.as_deref().unwrap_or("{}"))?
            };
            let result = call(
                &cfg,
                &token(&token_file)?,
                &method,
                &path,
                &body,
                if_match,
                idempotency_key.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Commands::Status { token_file } => println!(
            "{}",
            serde_json::to_string_pretty(&call(
                &cfg,
                &token(&token_file)?,
                "GET",
                "/v1/health/ready",
                &json!({}),
                None,
                None
            )?)?
        ),
        Commands::AuthorizedKey { key_type, key_data } => {
            gitsvc::ssh::lookup(&cfg, &key_type, &key_data)?
        }
        Commands::RestrictedLogin { command } => {
            let key = gitsvc::ssh::forced_identity(&command)?;
            std::process::exit(gitsvc::ssh::session(&cfg, &cli.config, key)?);
        }
        Commands::Hook { post } => gitsvc::ssh::hook(&cfg, post)?,
        Commands::Stage {
            bundle,
            manifest,
            token_file,
        } => {
            let body = gitsvc::jobs::stage(&cfg, &bundle, &manifest)?;
            println!(
                "{}",
                call(
                    &cfg,
                    &token(&token_file)?,
                    "POST",
                    "/v1/uploads",
                    &body,
                    None,
                    None
                )?
            );
        }
        Commands::Download {
            operation_id,
            destination,
            token_file,
        } => {
            ensure!(gitsvc::valid_id(&operation_id), "invalid operation ID");
            ensure!(!destination.exists(), "destination must not exist");
            let token = token(&token_file)?;
            fs::create_dir(&destination)?;
            let mut out = gitsvc::config::nofollow(&destination.join("bundle"), true)?;
            let mut offset = 0;
            let mut last = None;
            loop {
                let chunk = call(
                    &cfg,
                    &token,
                    "GET",
                    &format!("/v1/exports/{operation_id}/content?offset={offset}"),
                    &json!({}),
                    None,
                    None,
                )?;
                ensure!(
                    chunk["offset"].as_u64() == Some(offset),
                    "invalid artifact offset"
                );
                use base64::Engine;
                let data = base64::engine::general_purpose::STANDARD
                    .decode(chunk["data"].as_str().context("invalid export response")?)?;
                out.write_all(&data)?;
                let next = chunk["next_offset"]
                    .as_u64()
                    .context("invalid export offset")?;
                ensure!(next == offset + data.len() as u64, "invalid export offset");
                offset = next;
                let manifest = chunk["manifest"].clone();
                if let Some(prior) = &last {
                    ensure!(prior == &manifest, "export changed during download");
                }
                last = Some(manifest);
                if chunk["eof"] == true {
                    break;
                }
                ensure!(!data.is_empty(), "export made no progress");
            }
            out.sync_all()?;
            let manifest = last.unwrap();
            let expected: gitsvc::jobs::Manifest = serde_json::from_value(manifest.clone())?;
            ensure!(
                gitsvc::jobs::hash_file(&destination.join("bundle"))?
                    == (expected.bundle_sha256, expected.bundle_bytes),
                "export checksum mismatch"
            );
            let mut file = gitsvc::config::nofollow(&destination.join("manifest.json"), true)?;
            file.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
            file.sync_all()?;
            println!("Downloaded verified export to {}", destination.display());
        }
        Commands::Recover {
            workers_stopped,
            action,
        } => {
            ensure!(
                workers_stopped,
                "stop daemon, Git listener and all workers; then pass --workers-stopped"
            );
            let _owner = cfg.ownership_lock()?;
            let mut core = gitsvc::policy::Core::new(cfg)?;
            match action {
                Recovery::Revoke {
                    target_type,
                    target_id,
                } => {
                    ensure!(gitsvc::valid_id(&target_id), "invalid target ID");
                    let tx = core.db.transaction()?;
                    let sql = match target_type.as_str() {
                        "key" => {
                            "UPDATE ssh_keys SET revoked_at=COALESCE(revoked_at,unixepoch()) WHERE id=?"
                        }
                        "token" => {
                            "UPDATE api_tokens SET revoked_at=COALESCE(revoked_at,unixepoch()) WHERE id=?"
                        }
                        "user" => "UPDATE users SET enabled=0,version=version+1 WHERE id=?",
                        _ => anyhow::bail!("target type must be key, token or user"),
                    };
                    ensure!(tx.execute(sql, [&target_id])? == 1, "target not found");
                    store::bump(&tx)?;
                    store::audit(
                        &tx,
                        "offline-operator",
                        "recovery.revoke",
                        &target_id,
                        "completed",
                        &gitsvc::id(),
                        json!({"target_type":target_type}),
                    )?;
                    tx.commit()?;
                }
                Recovery::ClearDeny { deny_id } => {
                    let tx = core.db.transaction()?;
                    ensure!(tx.execute("UPDATE emergency_denies SET cleared_at=COALESCE(cleared_at,unixepoch()) WHERE id=?",[&deny_id])?==1,"deny not found");
                    store::bump(&tx)?;
                    store::audit(
                        &tx,
                        "offline-operator",
                        "recovery.clear_deny",
                        &deny_id,
                        "completed",
                        &gitsvc::id(),
                        json!({}),
                    )?;
                    tx.commit()?;
                }
                Recovery::RestoreAdmin { user_id } => {
                    let tx = core.db.transaction()?;
                    ensure!(tx.execute("UPDATE users SET enabled=1,service_admin=1,version=version+1 WHERE id=?",[&user_id])?==1,"user not found");
                    store::bump(&tx)?;
                    store::audit(
                        &tx,
                        "offline-operator",
                        "recovery.restore_admin",
                        &user_id,
                        "completed",
                        &gitsvc::id(),
                        json!({}),
                    )?;
                    tx.commit()?;
                }
                Recovery::Repair { repository_id } => {
                    let _lock = gitsvc::git::lock(&core.cfg, &repository_id, true)?;
                    let repo = store::repository(&core.db, &repository_id)?
                        .context("repository not found")?;
                    ensure!(
                        repo.state == "error",
                        "only errored repositories can be repaired"
                    );
                    let path = gitsvc::git::verify_identity(&core.cfg, &repo)?;
                    gitsvc::git::run(&core.cfg, &path, &["fsck", "--full", "--strict"])?;
                    let head = String::from_utf8(gitsvc::git::run(
                        &core.cfg,
                        &path,
                        &["symbolic-ref", "HEAD"],
                    )?)?;
                    let branch = head
                        .trim()
                        .strip_prefix("refs/heads/")
                        .context("invalid repository HEAD")?;
                    gitsvc::git::valid_branch(&core.cfg, branch)?;
                    let pending:i64=core.db.query_row("SELECT count(*) FROM operations WHERE repository_id=? AND status IN('pending','running')",[&repository_id],|r|r.get(0))?;
                    ensure!(pending == 0, "resolve pending operations first");
                    // A failed purge is still an irreversible intent; repair must
                    // not clear its admission fence or relabel the repository.
                    ensure!(
                        !store::purge_fence(&core.db, &repository_id)?,
                        "resolve the purge intent first"
                    );
                    let tx = core.db.transaction()?;
                    tx.execute("UPDATE repositories SET state='archived',barrier=NULL,default_branch=?,version=version+1 WHERE id=?",rusqlite::params![branch,repository_id])?;
                    store::bump(&tx)?;
                    store::audit(
                        &tx,
                        "offline-operator",
                        "recovery.repair",
                        &repository_id,
                        "archived",
                        &gitsvc::id(),
                        json!({"default_branch":branch}),
                    )?;
                    tx.commit()?;
                    core.measure(&repository_id)?;
                }
                Recovery::BootstrapToken => {
                    use rusqlite::params;
                    let token = gitsvc::secret()?;
                    let tid = gitsvc::id();
                    let tx = core.db.transaction()?;
                    let uid:String=tx.query_row("SELECT id FROM users WHERE enabled=1 AND service_admin=1 ORDER BY created_at LIMIT 1",[],|r|r.get(0))?;
                    tx.execute("INSERT INTO api_tokens(id,digest,user_id,scopes,repositories,created_at) VALUES(?,?,?,'[\"admin\"]','[]',?)",params![tid,gitsvc::digest(token.as_bytes()),uid,gitsvc::now()])?;
                    store::audit(
                        &tx,
                        "offline-operator",
                        "recovery.token",
                        &tid,
                        "completed",
                        &gitsvc::id(),
                        json!({}),
                    )?;
                    tx.commit()?;
                    println!("{}", json!({"token_id":tid,"token":token}));
                }
                Recovery::Deny {
                    target_type,
                    target_id,
                    reason,
                } => {
                    ensure!(
                        ["user", "key", "repository"].contains(&target_type.as_str())
                            && gitsvc::valid_id(&target_id),
                        "invalid target"
                    );
                    gitsvc::label(&reason)?;
                    let tx = core.db.transaction()?;
                    let deny = gitsvc::id();
                    tx.execute("INSERT INTO emergency_denies(id,target_type,target_id,reason,actor,created_at) VALUES(?,?,?,?,'offline-operator',?)",rusqlite::params![deny,target_type,target_id,reason,gitsvc::now()])?;
                    store::bump(&tx)?;
                    store::audit(
                        &tx,
                        "offline-operator",
                        "recovery.deny",
                        &target_id,
                        "completed",
                        &deny,
                        json!({"target_type":target_type,"reason":reason}),
                    )?;
                    tx.commit()?;
                }
                Recovery::Reconcile => {
                    let sessions = {
                        let mut stmt = core.db.prepare(
                            "SELECT id,repository_id FROM sessions WHERE ended_at IS NULL",
                        )?;
                        stmt.query_map([], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })?
                        .collect::<std::result::Result<Vec<_>, _>>()?
                    };
                    for (sid, repo) in sessions {
                        let _lock = gitsvc::git::lock(&core.cfg, &repo, true)?;
                        core.reconcile_refs(&sid, &repo)?;
                        core.measure(&repo)?;
                        let tx = core.db.transaction()?;
                        tx.execute(
                            "UPDATE sessions SET ended_at=?,status='interrupted' WHERE id=?",
                            rusqlite::params![gitsvc::now(), sid],
                        )?;
                        let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM operations WHERE repository_id=? AND status IN('pending','running') AND kind NOT IN('export','maintenance-check','maintenance-repack'))",[&repo],|r|r.get(0))?;
                        let state: String = tx.query_row(
                            "SELECT state FROM repositories WHERE id=?",
                            [&repo],
                            |r| r.get(0),
                        )?;
                        if !pending && state != "error" {
                            // Reconciliation ends sessions, not a committed purge
                            // intent: a failed attempt must stay fenced until the
                            // operator retries it to completion.
                            let fenced: bool = store::purge_fence(&tx, &repo)?;
                            if !fenced {
                                tx.execute(
                                    "UPDATE repositories SET barrier=NULL WHERE id=?",
                                    [&repo],
                                )?;
                                store::bump(&tx)?;
                            }
                        }
                        store::audit(
                            &tx,
                            "offline-operator",
                            "recovery.session",
                            &repo,
                            "reconciled",
                            &sid,
                            json!({"workers_stopped":true}),
                        )?;
                        tx.commit()?;
                    }
                }
                Recovery::Retry { operation_id } => {
                    ensure!(gitsvc::valid_id(&operation_id), "invalid operation ID");
                    let (kind,state,repo):(String,String,String)=core.db.query_row("SELECT o.kind,r.state,r.id FROM operations o JOIN repositories r ON r.id=o.repository_id WHERE o.id=?",[&operation_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
                    ensure!(
                        kind == "purge" || !store::purge_fence(&core.db, &repo)?,
                        "resolve the purge intent before retrying another operation"
                    );
                    ensure!(
                        state == "error"
                            || kind == "purge"
                            || matches!(
                                kind.as_str(),
                                "export" | "maintenance-check" | "maintenance-repack"
                            ),
                        "operation no longer owns an errored repository; submit a new action"
                    );
                    let tx = core.db.transaction()?;
                    let changed=tx.execute("UPDATE operations SET status='pending',error=NULL,phase='retry_requested',updated_at=? WHERE id=? AND status='failed'",rusqlite::params![gitsvc::now(),operation_id])?;
                    ensure!(changed == 1, "no failed operation found");
                    store::audit(
                        &tx,
                        "offline-operator",
                        "recovery.retry",
                        &operation_id,
                        "requested",
                        &gitsvc::id(),
                        json!({}),
                    )?;
                    tx.commit()?;
                }
            }
        }
    }
    Ok(())
}
