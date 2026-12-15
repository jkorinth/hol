// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::io::{BufRead, IsTerminal};

use anyhow::Context;
use clap::{Parser, Subcommand};
use hol::auth::Auth;
use hol::images::Images;
use hol::lookup::Lookup;
use hol::wikimedia::Wikimedia;
use hol::{App, Config, Log, api, db};
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

/// Self-hosted shared shopping list server.
///
/// Configuration is read from environment variables, see `.env.example`.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server (default).
    Serve,
    /// Manage users.
    #[command(subcommand)]
    User(UserCommand),
    /// Check external data sources.
    #[command(subcommand)]
    Sources(SourcesCommand),
    /// Write a consistent copy of the database while the server runs.
    /// Back it up together with the image directory.
    Backup {
        /// File to create; must not exist.
        to: std::path::PathBuf,
    },
}

#[derive(Subcommand)]
enum SourcesCommand {
    /// Look up a barcode and search images once, printing each source's
    /// result or error.
    Check {
        /// Image search text.
        #[arg(default_value = "Bananen")]
        query: String,
        /// Barcode to look up.
        #[arg(long, default_value = "3017620422003")]
        barcode: String,
        /// Language for product names and the Wikipedia to search, e.g. `en`.
        #[arg(long, default_value = "de")]
        lang: String,
    },
}

#[derive(Subcommand)]
enum UserCommand {
    /// Add a user.
    Add {
        name: String,
        /// Read the password from stdin instead of prompting.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Set a new password and sign out all of the user's devices.
    Passwd {
        name: String,
        /// Read the password from stdin instead of prompting.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Delete a user and sign out all of their devices.
    Remove { name: String },
    /// List users and their number of signed-in devices.
    List,
    /// List a user's signed-in devices.
    Devices { name: String },
    /// Sign out one device of a user (ID from `devices`).
    Revoke { name: String, device: uuid::Uuid },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let config = Config::from_env()?;
    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(config).await,
        Command::User(cmd) => user(config, cmd).await,
        Command::Backup { to } => backup(&config, &to).await,
        Command::Sources(SourcesCommand::Check {
            query,
            barcode,
            lang,
        }) => check_sources(config, &query, &barcode, &lang).await,
    }
}

async fn backup(config: &Config, to: &std::path::Path) -> anyhow::Result<()> {
    anyhow::ensure!(!to.exists(), "{} exists already", to.display());
    let pool = db::open(&config.database).await?;
    let path = to.to_str().context("backup path must be UTF-8")?;
    // A single transaction: consistent even while the server writes.
    sqlx::query("VACUUM INTO ?")
        .bind(path)
        .execute(&pool)
        .await
        .with_context(|| format!("writing {path}"))?;
    println!("database copied to {path}");
    Ok(())
}

async fn serve(config: Config) -> anyhow::Result<()> {
    let log = Log::load(db::open(&config.database).await?, hol::log::SNAPSHOT_EVERY).await?;
    let images = Images::open(&config.image_dir)
        .with_context(|| format!("opening {}", config.image_dir.display()))?;
    let mut app = App::new(log, images, config.https).with_trusted_proxies(&config.trusted_proxies);
    if !config.trusted_proxies.is_empty() {
        tracing::info!(proxies = ?config.trusted_proxies, "trusting X-Forwarded-For");
    }
    let (lookup, wikimedia) = sources(&config)?;
    if let Some(l) = lookup {
        app = app.with_lookup(l);
    }
    if let Some(w) = wikimedia {
        app = app.with_wikimedia(w);
    }
    if config.web_dir.join("index.html").is_file() {
        tracing::info!(dir = %config.web_dir.display(), "serving web UI");
        app = app.with_web_dir(config.web_dir);
    } else {
        tracing::warn!(dir = %config.web_dir.display(), "no web UI found, serving API only");
    }
    let app = api::router(app).layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("binding {}", config.bind))?;
    tracing::info!(addr = %config.bind, version = env!("CARGO_PKG_VERSION"), "listening");
    // The peer address is needed for rate limits per client.
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown())
    .await?;
    Ok(())
}

/// External data sources enabled by the configuration.
fn sources(config: &Config) -> anyhow::Result<(Option<Lookup>, Option<Wikimedia>)> {
    let contact = config.contact.as_deref();
    let lookup = match &config.open_food_facts {
        Some(url) => {
            tracing::info!(%url, "product lookup enabled");
            if contact.is_none() {
                tracing::warn!("HOL_CONTACT is not set; Open Food Facts asks for a contact");
            }
            Some(Lookup::new(url, contact).context("HOL_OPEN_FOOD_FACTS_URL")?)
        }
        None => None,
    };
    let wikimedia = match (&config.wikimedia, contact) {
        (Some((wikipedia, commons)), Some(contact)) => {
            tracing::info!(%wikipedia, %commons, wikidata = ?config.wikidata, "wikimedia image search enabled");
            let w = Wikimedia::new(wikipedia, commons, Some(contact))
                .context("HOL_WIKIPEDIA_URL / HOL_COMMONS_URL")?;
            Some(match &config.wikidata {
                Some(url) => w.with_wikidata(url).context("HOL_WIKIDATA_URL")?,
                None => w,
            })
        }
        (Some(_), None) => {
            tracing::warn!(
                "wikimedia image search disabled: set HOL_CONTACT to an e-mail address or URL, \
                 as Wikimedia's User-Agent policy requires"
            );
            None
        }
        (None, _) => None,
    };
    Ok((lookup, wikimedia))
}

/// Tries every external source once and reports how it went.
async fn check_sources(
    config: Config,
    query: &str,
    barcode: &str,
    lang: &str,
) -> anyhow::Result<()> {
    let (lookup, wikimedia) = sources(&config)?;
    if lookup.is_none() && wikimedia.is_none() {
        println!("no external sources enabled");
        return Ok(());
    }
    if let Some(l) = &lookup {
        match l.product(barcode, lang).await {
            Ok(Some((p, image))) => println!(
                "barcode {barcode}: {} (image: {})",
                p.name.unwrap_or_default(),
                if image.is_some() { "yes" } else { "no" }
            ),
            Ok(None) => println!("barcode {barcode}: not found"),
            Err(e) => println!("barcode {barcode}: FAILED {e}"),
        }
    }
    let search = hol::image_search::ImageSearch::new(lookup, wikimedia);
    let result = search.search(query, lang).await?;
    println!("image search {query:?} ({lang}):");
    for s in &result.sources {
        let state = match s.status {
            hol::image_search::Status::Ok => "ok",
            hol::image_search::Status::Busy => "busy",
            hol::image_search::Status::Failed => "FAILED",
        };
        println!(
            "  {:<18} {:<6} {} hits  {}",
            s.source,
            state,
            s.hits,
            s.error.as_deref().unwrap_or("")
        );
    }
    for c in &result.candidates {
        println!("    [{}] {}", c.source, c.title);
    }
    println!("icons:");
    for info in search.sources() {
        match search.fetch_icon(info).await {
            Ok(png) => println!("  {:<18} ok     {} bytes", info.name, png.len()),
            Err(e) => println!("  {:<18} FAILED {e}", info.name),
        }
    }
    Ok(())
}

fn read_password(from_stdin: bool) -> anyhow::Result<String> {
    if from_stdin || !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_owned());
    }
    let password = rpassword::prompt_password("Password: ")?;
    if rpassword::prompt_password("Repeat password: ")? != password {
        anyhow::bail!("passwords do not match");
    }
    Ok(password)
}

async fn user(config: Config, cmd: UserCommand) -> anyhow::Result<()> {
    let auth = Auth::new(db::open(&config.database).await?);
    match cmd {
        UserCommand::Add {
            name,
            password_stdin,
        } => {
            let password = read_password(password_stdin)?;
            auth.add_user(&name, &password).await?;
            println!("added {name}");
        }
        UserCommand::Passwd {
            name,
            password_stdin,
        } => {
            let password = read_password(password_stdin)?;
            auth.set_password(&name, &password).await?;
            println!("password changed, all devices of {name} signed out");
        }
        UserCommand::Remove { name } => {
            auth.remove_user(&name).await?;
            println!("removed {name}");
        }
        UserCommand::List => {
            for (name, devices) in auth.list_users().await? {
                println!("{name}\t{devices} device(s)");
            }
        }
        UserCommand::Devices { name } => {
            println!("ID\tDEVICE\tLAST USED");
            for d in auth.devices_of(&name).await? {
                println!("{}\t{}\t{}", d.id, d.device, ago(d.last_used_at));
            }
        }
        UserCommand::Revoke { name, device } => {
            if auth.revoke_device_of(&name, device).await? {
                println!("signed out {device}");
            } else {
                anyhow::bail!("{name} has no device {device}");
            }
        }
    }
    Ok(())
}

/// Formats a Unix millisecond timestamp relative to now.
fn ago(ms: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    match (now - ms) / 86_400_000 {
        0 => "today".into(),
        1 => "1 day ago".into(),
        n => format!("{n} days ago"),
    }
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = term => {}
    }
    tracing::info!("shutting down");
}
