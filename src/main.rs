mod api;
mod auth;
mod config;
mod crypto;
mod database;
mod error;
mod exec;
mod files;
mod firewall;
mod github;
mod installer;
mod logs;
mod nginx;
mod pm2;
mod self_update;
mod store;
mod sysmon;
mod terminal;
mod validation;

use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

use crate::api::{build_router, AppState};
use crate::auth::AuthService;
use crate::config::AppConfig;
use crate::exec::LogHub;
use crate::github::DeployManager;
use crate::installer::InstallerQueue;
use crate::store::Store;
use crate::sysmon::SysMon;

#[derive(Parser)]
#[command(name = "lonecp", version, about = "Ultra-lightweight native Linux Server Control Panel")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the loneCP server
    Serve {
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        bind: Option<String>,
        #[arg(long, default_value_t = false)]
        no_tls: bool,
    },
    /// Reset password for an admin user
    ResetPassword {
        #[arg(default_value = "admin")]
        username: String,
    },
    /// Atomically self-update loneCP binary without touching running user apps
    SelfUpdate {
        #[arg(long)]
        binary: PathBuf,
        #[arg(long)]
        sha256: Option<String>,
    },
    /// Print loneCP version
    Version,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,rustls=warn")),
        )
        .init();

    // Install rustls default crypto provider once at startup
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let cli = Cli::parse();
    match cli.command.unwrap_or(Commands::Serve {
        port: None,
        bind: None,
        no_tls: false,
    }) {
        Commands::Version => {
            println!("loneCP {}", env!("CARGO_PKG_VERSION"));
        }
        Commands::ResetPassword { username } => {
            let cfg = AppConfig::load(None, None, true).expect("Failed to load config");
            let store = Store::open(&cfg.db_path).expect("Failed to open SQLite DB");
            let new_pw = crypto::random_password(16);
            let hash = AuthService::hash_password(&new_pw).expect("Hash error");
            let updated = store
                .with_conn(|conn| {
                    Ok(conn.execute(
                        "UPDATE users SET password_hash = ?1, token_version = token_version + 1 WHERE username = ?2",
                        rusqlite::params![hash, username],
                    )?)
                })
                .expect("DB update error");
            if updated == 0 {
                eprintln!("User '{username}' not found.");
                std::process::exit(1);
            }
            println!("Password reset for '{username}'. New temporary password: {new_pw}");
        }
        Commands::SelfUpdate { binary, sha256 } => {
            match self_update::atomic_self_update(&binary, sha256.as_deref()).await {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("Self-update failed: {e:?}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Serve { port, bind, no_tls } => {
            run_server(port, bind, no_tls).await;
        }
    }
}

async fn run_server(port: Option<u16>, bind: Option<String>, no_tls: bool) {
    let mut cfg = AppConfig::load(port, bind, no_tls).expect("Failed to initialize config");
    let store = Store::open(&cfg.db_path).expect("Failed to initialize SQLite store");

    // Respect persisted port & restrict_ip_access settings if CLI did not override
    if port.is_none() {
        if let Ok(Some(saved_port)) = store.get_setting("panel_port") {
            if let Ok(p) = saved_port.parse::<u16>() {
                cfg.port = p;
            }
        }
    }
    if store
        .get_setting("restrict_ip_access")
        .ok()
        .flatten()
        .as_deref()
        == Some("true")
    {
        cfg.bind_ip = "127.0.0.1".to_string();
    }

    if let Some(init_pw) = store
        .ensure_default_admin(AuthService::hash_password)
        .expect("Failed to ensure admin user")
    {
        println!("=======================================================");
        println!(" loneCP First-Run Admin Account Created");
        println!(" Username : admin");
        println!(" Password : {init_pw}");
        println!("=======================================================");
    }

    let auth = Arc::new(AuthService::new(&cfg.master_key));
    let sysmon = Arc::new(SysMon::new());
    let log_hub = LogHub::new();
    let installer = InstallerQueue::start(cfg.clone(), store.clone(), log_hub.clone());
    let deploy_mgr = DeployManager::new();

    let state = AppState {
        cfg: cfg.clone(),
        store,
        auth,
        sysmon,
        log_hub,
        installer,
        deploy_mgr,
    };

    let app = build_router(state).into_make_service_with_connect_info::<SocketAddr>();
    let addr: SocketAddr = format!("{}:{}", cfg.bind_ip, cfg.port)
        .parse()
        .expect("Invalid bind address/port");

    let proto = if cfg.tls_enabled { "https" } else { "http" };
    let display_ip = config::detect_local_ipv4()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    tracing::info!(
        "loneCP v{} listening on {}://{}:{} (bind: {})",
        env!("CARGO_PKG_VERSION"),
        proto,
        display_ip,
        cfg.port,
        addr
    );

    let handle = axum_server::Handle::new();
    let shutdown_handle = handle.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        tracing::info!("Graceful shutdown signal received; draining active panel requests without affecting live apps...");
        shutdown_handle.graceful_shutdown(Some(std::time::Duration::from_secs(5)));
    });

    if cfg.tls_enabled {
        let tls_cfg = axum_server::tls_rustls::RustlsConfig::from_pem_file(&cfg.cert_path, &cfg.key_path)
            .await
            .expect("Failed to load TLS certificate/key");
        axum_server::bind_rustls(addr, tls_cfg)
            .handle(handle)
            .serve(app)
            .await
            .expect("HTTPS server error");
    } else {
        axum_server::bind(addr)
            .handle(handle)
            .serve(app)
            .await
            .expect("HTTP server error");
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
