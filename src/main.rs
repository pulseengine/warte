//! warte — the PulseEngine control tower.
//!
//! A CI dashboard with an ask feature, agent orchestration, access control,
//! multi-instance sync, and mobile access.
//!
//! German: "watchtower" — and "bitte warte auf mich", "please wait for me".

use clap::Parser;
use warte::cli::{Cli, Commands, OutputFormat};
use warte::{db::Database, server, Config};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Initialize tracing
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warte=info,tower_http=info".into()),
        )
        .init();

    // REQ-TLS-002: every HTTPS client takes aws-lc-rs (hybrid PQ first)
    warte::tls::install();
    // #286: the item's link was --url; name its new spelling
    if let Some(m) = warte::cli::url_twice_hint(&std::env::args().collect::<Vec<_>>()) {
        eprintln!("{m}");
        std::process::exit(2);
    }
    let cli = Cli::parse();
    // REQ-DEPLOY-003: every command reads the config --config names
    let config_path = cli.config.clone();

    match cli.command {
        Commands::Serve { bind } => {
            let mut config = Config::load_at(config_path.as_deref())?;
            if let Some(bind) = bind {
                config.bind = bind;
            }
            let db = Database::connect(&config.db_path).await?;
            // REQ-STORE-004: the schema the server starts on, for rehearsals
            match db.schema_version().await {
                Some(v) => tracing::info!("database schema at migration {v:03}"),
                None => tracing::warn!("database schema version unknown"),
            }
            server::serve(config, db).await?;
        }

        Commands::SchemaBack { to } => {
            let config = Config::load_at(config_path.as_deref())?;
            // holding warte's address also keeps one from starting meanwhile
            let _held = tokio::net::TcpListener::bind(&config.bind)
                .await
                .map_err(|e| {
                    anyhow::anyhow!(
                        "nothing was changed: {} is not free ({e}); warte seems to be running, \
                         stop warte first and run this again",
                        config.bind
                    )
                })?;
            let gone = warte::db::step_back(&config.db_path, to).await?;
            if gone.is_empty() {
                println!("nothing to do: no migration after {to:03} is recorded");
            } else {
                let l: Vec<String> = gone.iter().map(|v| format!("{v:03}")).collect();
                println!(
                    "an older warte that knows migrations up to {to:03} can start on this database; \
                     forgotten: {}. Their tables stay, and this version picks them up again.",
                    l.join(", ")
                );
            }
        }

        Commands::Status => {
            let config = Config::load_at(config_path.as_deref())?;
            let client = warte::tls::client();
            let url = format!("http://{}/api/health", config.bind);
            match client.get(&url).send().await {
                Ok(resp) => {
                    let health: serde_json::Value = resp.json().await?;
                    match cli.format {
                        OutputFormat::Json => {
                            println!("{}", serde_json::to_string_pretty(&health)?)
                        }
                        OutputFormat::Text => {
                            println!("warte control tower");
                            println!("  status:    {}", health["status"]);
                            println!("  instance:  {}", health["instance_id"]);
                            println!("  version:   {}", health["version"]);
                            println!("  timestamp: {}", health["timestamp"]);
                        }
                    }
                }
                Err(_) => {
                    eprintln!("warte is not running at {}", config.bind);
                    std::process::exit(1);
                }
            }
        }

        Commands::Agents {
            action:
                Some(warte::cli::AgentsCommands::Rm {
                    id,
                    reason,
                    with_data,
                }),
            ..
        } => {
            let code = warte::agent::rm_cli(config_path.as_deref(), &id, &reason, with_data).await;
            std::process::exit(code);
        }
        Commands::Agents {
            action: Some(warte::cli::AgentsCommands::Merge { from, into, reason }),
            ..
        } => {
            let code = warte::agent::merge_cli(config_path.as_deref(), &from, &into, &reason).await;
            std::process::exit(code);
        }
        Commands::Agents {
            action: Some(warte::cli::AgentsCommands::Repos { action }),
            ..
        } => {
            let code = warte::ghtoken::cli::repos(config_path.as_deref(), action).await;
            std::process::exit(code);
        }
        Commands::PushHelper {
            allowed_signers,
            scratch,
            log,
            git_base,
            api_base,
            once,
            every,
            conn,
        } => {
            let h = warte::wfchange::client::Helper {
                conn,
                allowed_signers,
                scratch,
                log,
                git_base,
                api_base,
                pause: warte::wfchange::client::PAUSE,
            };
            std::process::exit(warte::wfchange::client::run(h, once, every).await);
        }
        Commands::Agent { action } => {
            let code = warte::ghtoken::cli::client(action).await;
            std::process::exit(code);
        }
        Commands::Agents { health, .. } => {
            let json = matches!(cli.format, OutputFormat::Json);
            let code =
                warte::agent::list_cli(config_path.as_deref(), health.as_deref(), json).await;
            std::process::exit(code);
        }

        Commands::Schedule => {
            println!("Weekly cron schedule");
            println!("  (not yet implemented — see https://github.com/pulseengine/warte/issues)");
        }

        Commands::Watch {
            ci: _,
            repo,
            pr,
            branch,
            since,
            timeout,
            url,
            ca_cert,
        } => {
            let base = match url {
                Some(u) => u.trim_end_matches('/').to_string(),
                None => format!("http://{}", Config::load_at(config_path.as_deref())?.bind),
            };
            let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
            let token = warte::cli::token_for(
                &base,
                env("WARTE_TOKEN"),
                env("WARTE_TOKEN_FILE").map(Into::into),
                env,
            );
            let bearer = token.and_then(|t| {
                t.map_err(|e| eprintln!("warte watch: asking without a token: {e}"))
                    .ok()
            });
            let code = warte::watch::client::run(
                &base,
                &repo,
                pr,
                branch.as_deref(),
                since,
                timeout,
                ca_cert.as_deref(),
                bearer.as_deref(),
            )
            .await?;
            std::process::exit(code);
        }

        Commands::Admit {
            repo,
            kind,
            url,
            ca_cert,
            trace,
            dir,
            token,
            token_file,
        } => {
            // REQ-QUEUE-006: warte counts a trace answer only from an agent
            let base = match url {
                Some(u) => u.trim_end_matches('/').to_string(),
                None => format!("http://{}", Config::load_at(config_path.as_deref())?.bind),
            };
            let env = |k: &str| std::env::var(k).ok();
            let bearer = match warte::cli::token_for(&base, token, token_file, env) {
                Some(Ok(t)) => Some(t),
                Some(Err(e)) => {
                    eprintln!("warte admit: asking without a token: {e}");
                    None
                }
                None => {
                    if trace {
                        eprintln!("warte admit --trace: not counted by warte: no token");
                    }
                    None
                }
            };
            let trace = if trace {
                match warte::admission::trace::local(&dir) {
                    Ok((t, branch)) => {
                        if t.missing() {
                            eprintln!(
                                "trace missing: this branch changes code but cites no \
                                 REQ-/FEAT-/SWREQ- and changes no rivet artifact:"
                            );
                            for f in &t.code {
                                eprintln!("  {f}");
                            }
                        }
                        Some((t.missing(), branch))
                    }
                    Err(e) => {
                        eprintln!("warte admit --trace: {e}");
                        std::process::exit(warte::admission::admit::EXIT_ERROR);
                    }
                }
            } else {
                None
            };
            let code = warte::admission::admit::run(
                &base,
                &repo,
                &kind,
                ca_cert.as_deref(),
                trace.as_ref().map(|(m, b)| (*m, b.as_str())),
                bearer.as_deref(),
            )
            .await;
            std::process::exit(code);
        }

        Commands::Sessions { action } => match action {
            warte::cli::SessionsCommands::Check { file } => {
                let f = warte::sessions::load(&file).map_err(anyhow::Error::msg)?;
                let enabled = f.sessions.iter().filter(|s| s.enabled).count();
                match cli.format {
                    OutputFormat::Json => println!(
                        "{}",
                        serde_json::json!({"ok": true, "version": f.version,
                            "sessions": f.sessions.len(), "enabled": enabled})
                    ),
                    OutputFormat::Text => println!(
                        "ok: sessions v{}, {} sessions, {} enabled",
                        f.version,
                        f.sessions.len(),
                        enabled
                    ),
                }
            }
            other => {
                let code = warte::sessions::lifecycle::run_cli(
                    other,
                    matches!(cli.format, OutputFormat::Json),
                )
                .map_err(anyhow::Error::msg)?;
                std::process::exit(code);
            }
        },
        Commands::News {
            since,
            source,
            grep,
            state,
            url,
            ca_cert,
            token,
        } => {
            let base = match url {
                Some(u) => u.trim_end_matches('/').to_string(),
                None => format!("http://{}", Config::load_at(config_path.as_deref())?.bind),
            };
            let q = warte::news::Query {
                since,
                source,
                grep,
                state,
            };
            let body =
                warte::news::client::fetch(&base, &q, ca_cert.as_deref(), token.as_deref()).await?;
            match cli.format {
                OutputFormat::Json => println!("{body}"),
                OutputFormat::Text => print!("{}", warte::news::client::text(&body)?),
            }
        }
        Commands::Nav { action } => match action {
            warte::cli::NavCommands::Check { file, self_id } => {
                // with --self, exactly the startup path; without, any listed id
                let f = match self_id {
                    Some(id) => warte::nav::load(&warte::nav::NavConfig { file, self_id: id }),
                    None => std::fs::read_to_string(&file)
                        .map_err(|e| e.to_string())
                        .and_then(|t| warte::nav::parse(&t))
                        .and_then(|f| {
                            let me = f.apps.first().map(|a| a.id.clone()).unwrap_or_default();
                            warte::nav::check(&f, &me).map(|_| f)
                        })
                        .map_err(|e| format!("[nav] {}: {e}", file.display())),
                }
                .map_err(anyhow::Error::msg)?;
                match cli.format {
                    OutputFormat::Json => println!(
                        "{}",
                        serde_json::json!({"ok": true, "version": f.version, "apps": f.apps.len()})
                    ),
                    OutputFormat::Text => {
                        println!("ok: nav v{}, {} apps", f.version, f.apps.len())
                    }
                }
            }
        },
        Commands::Fleet { action } => match action {
            warte::cli::FleetCommands::Show { instance } => {
                let text = std::fs::read_to_string(&instance)
                    .map_err(|e| anyhow::anyhow!("{}: {e}", instance.display()))?;
                let f = warte::fleet::from_spar(&text).map_err(anyhow::Error::msg)?;
                match cli.format {
                    OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&f)?),
                    OutputFormat::Text => {
                        println!("{}", f.root);
                        for m in &f.machines {
                            let boards: Vec<&str> =
                                m.boards.iter().map(|b| b.catalog.as_str()).collect();
                            println!(
                                "  {:<20} {:<12} {:<7} {}{}",
                                m.host,
                                m.kind,
                                m.location,
                                if m.ground_station {
                                    "ground station "
                                } else {
                                    ""
                                },
                                boards.join(", ")
                            );
                        }
                        for p in &f.problems {
                            println!("  problem: {p}");
                        }
                    }
                }
                if !f.problems.is_empty() {
                    std::process::exit(1);
                }
            }
        },

        Commands::Token { action } => match action {
            warte::cli::TokenCommands::Mint {
                agent_id,
                valid_hours,
                any_agent,
                mut rights,
                only,
                owner,
            } => {
                let config = Config::load_at(config_path.as_deref())?;
                if any_agent {
                    rights.push(warte::auth::RIGHT_ANY_AGENT.to_string());
                }
                let mint = if only {
                    warte::auth::mint_agent_token_only
                } else {
                    warte::auth::mint_agent_token_owned
                };
                let t = mint(&config, &agent_id, valid_hours, &rights, owner.as_deref())?;
                println!("{t}");
            }
            warte::cli::TokenCommands::Revoke { agent_id, by } => {
                use warte::auth::withdraw;
                let config = Config::load_at(config_path.as_deref())?;
                let env = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
                let by = by
                    .or_else(|| env("SUDO_USER"))
                    .or_else(|| env("USER"))
                    .unwrap_or_else(|| "unknown".into());
                let at = chrono::Utc::now();
                let now = at.timestamp();
                // the list first: it is what the server checks
                let list = withdraw::list(&config, &agent_id, &by, now)?;
                eprintln!(
                    "{agent_id}: every token issued until {} is withdrawn (by {by}, in {}). A new one: warte token mint {agent_id}",
                    at.format("%Y-%m-%d %H:%M:%S UTC"),
                    list.display()
                );
                let rest = async {
                    let db = Database::connect(&config.db_path).await?;
                    if withdraw::follow_up(&db, &agent_id, &by, now).await? {
                        eprintln!(
                            "its GitHub tokens are ended by the running server within a minute; do not restart it before that"
                        );
                    }
                    withdraw::doubts(&db, &agent_id, now).await
                };
                for d in rest.await.map_err(|e: anyhow::Error| {
                    e.context("the tokens are withdrawn, but the record and the agent's GitHub tokens are not done: run this again")
                })? {
                    eprintln!("note: {d}");
                }
            }
        },

        Commands::Probe { action } => match action {
            warte::cli::ProbeCommands::Token { host } => {
                let config = Config::load_at(config_path.as_deref())?;
                let db = Database::connect(&config.db_path).await?;
                let t =
                    warte::probe::enroll::mint(&db, &host, chrono::Utc::now().timestamp()).await?;
                println!("{t}");
                eprintln!(
                    "one-time token for {host}, valid {} min. On {host}: warte probe enroll <token> --ground <url>",
                    warte::probe::enroll::TOKEN_TTL_S / 60
                );
            }
            warte::cli::ProbeCommands::Focus { mode, from, write } => {
                let Some(from) = from.or_else(warte::probe::focus::default_path) else {
                    eprintln!("warning: no HOME, so no Focus file; nothing written");
                    std::process::exit(1);
                };
                match warte::probe::focus::run(&from, &mode, write.as_deref()) {
                    Ok(line) => println!("{line}"),
                    Err(e) => {
                        eprintln!("warning: {e}; nothing written");
                        std::process::exit(1);
                    }
                }
            }
            warte::cli::ProbeCommands::Revoke { host } => {
                let config = Config::load_at(config_path.as_deref())?;
                let db = Database::connect(&config.db_path).await?;
                warte::probe::enroll::revoke(&db, &host, chrono::Utc::now().timestamp()).await?;
                warte::hub::quic::SaStore::new(db.pool().clone())
                    .revoke(&host)
                    .await
                    .map_err(anyhow::Error::msg)?;
                eprintln!(
                    "{host} revoked: its reports and renewals are refused until it enrolls with a new token (warte probe token --host {host})"
                );
            }
            warte::cli::ProbeCommands::Enroll {
                token,
                ground,
                host,
                state_dir,
                ca_cert,
            } => {
                let host = host
                    .or_else(sysinfo::System::host_name)
                    .ok_or_else(|| anyhow::anyhow!("cannot tell this host's name; pass --host"))?;
                warte::probe::enroll::enroll(
                    &ground,
                    &token,
                    &host,
                    &state_dir,
                    ca_cert.as_deref(),
                )
                .await?;
                println!(
                    "enrolled {host}: key, certificate and CA in {}",
                    state_dir.display()
                );
            }
            warte::cli::ProbeCommands::Send {
                ground,
                state_dir,
                ca_cert,
                feeds,
            } => {
                warte::probe::send::send(&ground, &state_dir, ca_cert.as_deref(), &feeds).await?;
            }
            warte::cli::ProbeCommands::Privileged { out } => {
                let (p, errors) =
                    warte::probe::hardware::privileged_collect(chrono::Utc::now().timestamp())
                        .await;
                for e in &errors {
                    eprintln!("warte probe privileged: {e}");
                }
                warte::probe::hardware::write_privileged(&out, &p)?;
                println!("{} disk(s) written to {}", p.disks.len(), out.display());
                // nothing read: fail, so the unit shows it (the file says so too)
                if warte::probe::hardware::privileged_failed(&p) {
                    std::process::exit(1);
                }
            }
            warte::cli::ProbeCommands::InstallHooks { yes } => {
                use warte::probe::hooks;
                let home = std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
                let exe = std::env::current_exe()?.canonicalize()?;
                let changes = hooks::plan(&home, &exe.to_string_lossy())?;
                if changes.is_empty() {
                    println!("Every agent found here already has the warte hook.");
                    return Ok(());
                }
                for c in &changes {
                    println!(
                        "{} — {}{}",
                        c.agent,
                        c.path.display(),
                        if c.before.is_none() {
                            " (new file)"
                        } else {
                            ""
                        }
                    );
                    print!("{}", hooks::diff(c.before.as_deref(), &c.after));
                    println!();
                }
                if !yes {
                    use std::io::Write;
                    print!("Write {} file(s)? [y/N] ", changes.len());
                    std::io::stdout().flush()?;
                    let mut answer = String::new();
                    std::io::stdin().read_line(&mut answer)?;
                    if !matches!(answer.trim(), "y" | "Y" | "yes") {
                        println!("Nothing written.");
                        return Ok(());
                    }
                }
                let now = chrono::Utc::now().timestamp();
                for c in &changes {
                    match hooks::apply(c, now)? {
                        Some(b) => println!("wrote {} (backup: {})", c.path.display(), b.display()),
                        None => println!("wrote {}", c.path.display()),
                    }
                }
            }
            warte::cli::ProbeCommands::Hook { event } => {
                use std::io::Read;
                let mut s = String::new();
                let _ = std::io::stdin().take(1 << 20).read_to_string(&mut s);
                warte::probe::activity::hook_as(
                    &s,
                    event.as_deref(),
                    chrono::Utc::now().timestamp(),
                );
            }
            warte::cli::ProbeCommands::Pressure {
                format,
                measure,
                state_dir,
            } => {
                let state_dir = state_dir.unwrap_or_else(warte::probe::pressure::default_state_dir);
                let out = warte::probe::pressure::local(
                    &state_dir,
                    measure,
                    &warte::probe::pressure::Thresholds::from_env(),
                    chrono::Utc::now().timestamp(),
                );
                match format.as_str() {
                    "json" => println!("{}", serde_json::to_string_pretty(&out)?),
                    "text" => print!("{}", warte::probe::pressure::text(&out)),
                    f => {
                        eprintln!("unknown --format {f:?} (text, json)");
                        std::process::exit(2);
                    }
                }
            }
            warte::cli::ProbeCommands::Report => {
                let r = warte::probe::collect(None).await;
                match cli.format {
                    OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&r)?),
                    OutputFormat::Text => print!("{}", warte::probe::text(&r)),
                }
            }
        },

        Commands::Access { action } => {
            use warte::cli::AccessCommands;
            match action {
                AccessCommands::Grant { agent_id, rights } => {
                    println!("Granting {} to agent {}", rights, agent_id);
                    // TODO: call API
                }
                AccessCommands::Revoke { agent_id, rights } => {
                    println!("Revoking {} from agent {}", rights, agent_id);
                    // TODO: call API
                }
                AccessCommands::List { agent_id } => {
                    let config = Config::load_at(config_path.as_deref())?;
                    let client = warte::tls::client();
                    let url = format!("http://{}/api/access/list/{}", config.bind, agent_id);
                    let resp = client.get(&url).send().await?;
                    let rights: Vec<serde_json::Value> = resp.json().await?;
                    match cli.format {
                        OutputFormat::Json => {
                            println!("{}", serde_json::to_string_pretty(&rights)?)
                        }
                        OutputFormat::Text => {
                            for right in &rights {
                                println!("  {}:{}", right["resource"], right["action"]);
                            }
                        }
                    }
                }
            }
        }

        Commands::Migrate { source, path } => {
            let config = Config::load_at(config_path.as_deref())?;
            let db = Database::connect(&config.db_path).await?;
            let path = std::path::PathBuf::from(&path);

            let result = match source.as_str() {
                "temper" => {
                    println!(
                        "Migrating repo hardening config from temper ({})...",
                        path.display()
                    );
                    warte::migrate::migrate_temper(db.pool(), &path).await?
                }
                "hub" => {
                    eprintln!(
                        "the original hub needs no import: run `warte hub --data-dir <its dir>`, which reads it as-is (see `warte docs ground-station`)."
                    );
                    std::process::exit(2);
                }
                _ => {
                    eprintln!("Unknown source: {}. Expected 'temper'.", source);
                    std::process::exit(2);
                }
            };

            match cli.format {
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&result)?);
                }
                OutputFormat::Text => {
                    println!("Migration from {} complete:", result.source);
                    println!("  imported:  {}", result.imported);
                    println!("  skipped:   {}", result.skipped);
                    println!("  errors:    {}", result.errors.len());
                    println!("  checksum:  {}", &result.checksum[..16]);
                    for err in &result.errors {
                        eprintln!("  ERROR: {}", err);
                    }
                }
            }
        }

        Commands::Hub {
            http,
            udp,
            allow,
            data_dir,
            org,
            brand,
        } => {
            warte::hub::set_brand(&brand);
            warte::hub::check_allow(&allow).map_err(anyhow::Error::msg)?;
            let hub = warte::hub::Hub::open(&data_dir, &org).map_err(anyhow::Error::msg)?;
            hub.spawn_ingest(&udp, allow).map_err(anyhow::Error::msg)?;
            let listener = tokio::net::TcpListener::bind(&http).await?;
            tracing::info!(%http, %udp, %data_dir, "ground station up");
            axum::serve(listener, hub.router()).await?;
        }

        Commands::CiAgent { action } => {
            let config = Config::load_at(config_path.as_deref())?;
            // the agent loop, its ledger thread and the blocking GitHub client
            // are plain threads: run them off the async runtime
            let r =
                tokio::task::spawn_blocking(move || warte::ciagent::run(action, &config.ci_agent))
                    .await?;
            if let Err(e) = r {
                eprintln!("warte ci-agent: {e}");
                std::process::exit(1);
            }
        }

        Commands::Arch {
            action: warte::cli::ArchCommands::Check { file },
        } => {
            let text = match std::fs::read_to_string(&file) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("warte arch check: {}: {e}", file.display());
                    std::process::exit(2);
                }
            };
            match warte::architecture::check(&text) {
                Ok(c) => {
                    let a = &c.architecture;
                    println!(
                        "valid: {} zone(s), {} component(s), {} connection(s), {} crossing a zone",
                        a.zones.len(),
                        a.components.len(),
                        a.connections.len(),
                        c.crossings.values().filter(|x| **x).count()
                    );
                    for f in &c.findings {
                        println!("finding: {f}");
                    }
                }
                Err(errs) => {
                    for e in errs {
                        eprintln!("error: {e}");
                    }
                    std::process::exit(1);
                }
            }
        }

        Commands::Docs { topic, check } => {
            if check {
                if !warte::docs::run_check() {
                    std::process::exit(1);
                }
            } else if let Some(topic) = topic {
                if !warte::docs::print_topic(&topic) {
                    std::process::exit(1);
                }
            } else {
                warte::docs::print_topic_list();
            }
        }
    }

    Ok(())
}
