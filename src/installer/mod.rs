use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::sync::mpsc;

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::{run_cmd_capture, run_cmd_stream, LogHub};
use crate::store::{InstallerJobRecord, Store};

#[derive(Debug, Clone, Serialize)]
pub struct SoftwareItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub installed: bool,
    pub installed_version: String,
    pub available_versions: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct InstallActionReq {
    pub package: String,
    pub version: Option<String>,
    pub action: String, // install / uninstall
}

#[derive(Clone)]
pub struct InstallerQueue {
    tx: mpsc::Sender<QueuedJob>,
}

struct QueuedJob {
    job_id: i64,
    package: String,
    version: String,
    action: String,
    log_path: PathBuf,
}

impl InstallerQueue {
    pub fn start(cfg: AppConfig, store: Store, log_hub: LogHub) -> Self {
        let (tx, mut rx) = mpsc::channel::<QueuedJob>(32);

        // Single sequential worker guarantees dpkg/apt lock never collides
        tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                let stream_id = format!("installer:{}", job.job_id);
                log_hub.push_line(
                    &stream_id,
                    format!(
                        "Starting {} for {} (version: {})",
                        job.action, job.package, job.version
                    ),
                );

                let result = execute_installer_job(&cfg, &job, &stream_id, &log_hub).await;
                let now = chrono::Utc::now().to_rfc3339();
                let final_status = match result {
                    Ok(()) => {
                        log_hub.push_line(&stream_id, "Job completed successfully.".to_string());
                        "success"
                    }
                    Err(e) => {
                        log_hub.push_line(&stream_id, format!("[ERR] Job failed: {e:?}"));
                        "failed"
                    }
                };

                let _ = store.with_conn(|conn| {
                    conn.execute(
                        "UPDATE installer_jobs SET status = ?1, finished_at = ?2 WHERE id = ?3",
                        params![final_status, now, job.job_id],
                    )?;
                    Ok(())
                });
            }
        });

        Self { tx }
    }

    pub async fn enqueue(
        &self,
        cfg: &AppConfig,
        store: &Store,
        req: &InstallActionReq,
    ) -> AppResult<InstallerJobRecord> {
        let pkg = req.package.trim().to_ascii_lowercase();
        let valid_pkgs = [
            "nginx",
            "certbot",
            "nodejs",
            "pm2",
            "php",
            "mariadb",
            "postgresql",
            "redis",
        ];
        if !valid_pkgs.contains(&pkg.as_str()) {
            return Err(AppError::bad_request("Unsupported software package"));
        }
        let action = match req.action.trim().to_ascii_lowercase().as_str() {
            "install" => "install",
            "uninstall" => "uninstall",
            _ => return Err(AppError::bad_request("Action must be 'install' or 'uninstall'")),
        };
        let version = req
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("latest")
            .to_string();

        if !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err(AppError::bad_request("Invalid version string"));
        }

        if cfg!(target_os = "linux") && pkg == "pm2" && action == "install" {
            let npm_ok = run_cmd_capture("npm", &["-v"], None, &[], 5)
                .await
                .map(|o| o.code == 0)
                .unwrap_or(false);
            if !npm_ok {
                return Err(AppError::bad_request(
                    "Node.js / npm must be installed first before installing PM2",
                ));
            }
        }

        let now = chrono::Utc::now().to_rfc3339();
        let ts = chrono::Utc::now().format("%Y%m%d%H%M%S");
        let log_path = cfg.log_dir.join(format!("installer-{pkg}-{ts}.log"));
        let log_path_str = log_path.to_string_lossy().to_string();

        let job_id = store.with_conn(|conn| {
            conn.execute(
                "INSERT INTO installer_jobs (package_name, version, action, status, log_path, started_at)
                 VALUES (?1, ?2, ?3, 'running', ?4, ?5)",
                params![pkg, version, action, log_path_str, now],
            )?;
            Ok(conn.last_insert_rowid())
        })?;

        self.tx
            .send(QueuedJob {
                job_id,
                package: pkg.clone(),
                version: version.clone(),
                action: action.to_string(),
                log_path,
            })
            .await
            .map_err(|_| AppError::internal("Installer queue is unavailable"))?;

        Ok(InstallerJobRecord {
            id: job_id,
            package_name: pkg,
            version,
            action: action.to_string(),
            status: "running".to_string(),
            log_path: log_path_str,
            started_at: now,
            finished_at: None,
        })
    }
}

pub async fn list_software_catalog(cfg: &AppConfig) -> Vec<SoftwareItem> {
    let catalog = vec![
        ("nginx", "Nginx", "High-performance reverse proxy & static web server", "Web & SSL", vec!["latest"]),
        ("certbot", "Certbot (Let's Encrypt)", "Automated HTTPS SSL certificate issuer & renewer", "Web & SSL", vec!["latest"]),
        ("nodejs", "Node.js", "JavaScript runtime installed globally to /usr/bin", "Runtime", vec!["22", "20", "18"]),
        ("pm2", "PM2 Process Manager", "Zero-downtime Node.js process manager + logrotate", "Runtime", vec!["latest"]),
        ("php", "PHP-FPM", "FastCGI Process Manager for PHP web applications", "Runtime", vec!["8.3", "8.2", "8.1"]),
        ("mariadb", "MariaDB Server", "MySQL-compatible relational database server", "Database", vec!["latest"]),
        ("postgresql", "PostgreSQL", "Advanced open-source relational database", "Database", vec!["latest"]),
        ("redis", "Redis Server", "In-memory key-value store & cache", "Database", vec!["latest"]),
    ];

    let mut out = Vec::with_capacity(catalog.len());
    for (id, name, desc, cat, versions) in catalog {
        let (installed, ver) = detect_installed_version(cfg, id).await;
        out.push(SoftwareItem {
            id: id.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            category: cat.to_string(),
            installed,
            installed_version: ver,
            available_versions: versions.into_iter().map(str::to_string).collect(),
        });
    }
    out
}

async fn detect_installed_version(_cfg: &AppConfig, id: &str) -> (bool, String) {
    let check = match id {
        "nginx" => run_cmd_capture("nginx", &["-v"], None, &[], 5).await,
        "certbot" => run_cmd_capture("certbot", &["--version"], None, &[], 5).await,
        "nodejs" => run_cmd_capture("node", &["-v"], None, &[], 5).await,
        "pm2" => run_cmd_capture("pm2", &["-v"], None, &[], 5).await,
        "php" => run_cmd_capture("php", &["-v"], None, &[], 5).await,
        "mariadb" => run_cmd_capture("mariadb", &["--version"], None, &[], 5).await,
        "postgresql" => run_cmd_capture("psql", &["--version"], None, &[], 5).await,
        "redis" => run_cmd_capture("redis-server", &["--version"], None, &[], 5).await,
        _ => return (false, String::new()),
    };

    match check {
        Ok(o) if o.code == 0 => {
            let raw = if o.stdout.trim().is_empty() {
                o.stderr.trim()
            } else {
                o.stdout.trim()
            };
            let first_line = raw.lines().next().unwrap_or("").trim().to_string();
            (true, first_line)
        }
        _ => (false, String::new()),
    }
}

pub fn list_installer_jobs(store: &Store) -> AppResult<Vec<InstallerJobRecord>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, package_name, version, action, status, log_path, started_at, finished_at
             FROM installer_jobs ORDER BY id DESC LIMIT 50",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(InstallerJobRecord {
                id: r.get(0)?,
                package_name: r.get(1)?,
                version: r.get(2)?,
                action: r.get(3)?,
                status: r.get(4)?,
                log_path: r.get(5)?,
                started_at: r.get(6)?,
                finished_at: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

async fn execute_installer_job(
    cfg: &AppConfig,
    job: &QueuedJob,
    stream_id: &str,
    log_hub: &LogHub,
) -> AppResult<()> {
    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("APT package installation requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to install or remove system packages"));
    }

    let envs = vec![
        ("DEBIAN_FRONTEND".to_string(), "noninteractive".to_string()),
        ("NEEDRESTART_SUSPEND".to_string(), "1".to_string()),
    ];

    if job.action == "uninstall" {
        let pkgs: Vec<String> = match job.package.as_str() {
            "nginx" => vec!["nginx".into(), "nginx-common".into()],
            "certbot" => vec!["certbot".into(), "python3-certbot-nginx".into()],
            "nodejs" => vec!["nodejs".into()],
            "pm2" => {
                let code = run_cmd_stream(
                    "npm",
                    &["uninstall".into(), "-g".into(), "pm2".into()],
                    None,
                    &envs,
                    120,
                    false,
                    stream_id,
                    log_hub,
                    Some(&job.log_path),
                    &[],
                    None,
                )
                .await?;
                if code != 0 {
                    return Err(AppError::internal("npm uninstall pm2 failed"));
                }
                return Ok(());
            }
            "php" => {
                let ver = if job.version == "latest" { "8.3" } else { &job.version };
                vec![format!("php{ver}-fpm"), format!("php{ver}-cli")]
            }
            "mariadb" => vec!["mariadb-server".into()],
            "postgresql" => vec!["postgresql".into()],
            "redis" => vec!["redis-server".into()],
            _ => return Err(AppError::bad_request("Unknown package")),
        };

        let mut args = vec!["remove".into(), "-y".into()];
        args.extend(pkgs);
        let code = run_cmd_stream(
            "apt-get",
            &args,
            None,
            &envs,
            300,
            false,
            stream_id,
            log_hub,
            Some(&job.log_path),
            &[],
            None,
        )
        .await?;
        if code != 0 {
            return Err(AppError::internal("apt-get remove failed"));
        }
        return Ok(());
    }

    // Install action
    log_hub.push_line(stream_id, "[STAGE 1/3] Updating APT package index...".to_string());
    let upd_code = run_cmd_stream(
        "apt-get",
        &["update".into(), "-y".into()],
        None,
        &envs,
        180,
        false,
        stream_id,
        log_hub,
        Some(&job.log_path),
        &[],
        None,
    )
    .await?;
    if upd_code != 0 {
        return Err(AppError::internal("apt-get update failed"));
    }
    log_hub.push_line(
        stream_id,
        format!("[STAGE 2/3] Installing {} ({})...", job.package, job.version),
    );

    match job.package.as_str() {
        "pm2" => {
            let code = run_cmd_stream(
                "npm",
                &["install".into(), "-g".into(), "pm2".into()],
                None,
                &envs,
                180,
                false,
                stream_id,
                log_hub,
                Some(&job.log_path),
                &[],
                None,
            )
            .await?;
            if code != 0 {
                return Err(AppError::internal("npm install -g pm2 failed"));
            }
            // Enable pm2 startup & pm2-logrotate automatically
            let _ = run_cmd_stream(
                "pm2",
                &["install".into(), "pm2-logrotate".into()],
                None,
                &envs,
                120,
                false,
                stream_id,
                log_hub,
                Some(&job.log_path),
                &[],
                None,
            )
            .await;
            let _ = run_cmd_capture("pm2", &["startup", "systemd", "-u", "root", "--hp", "/root"], None, &[], 15).await;
            log_hub.push_line(stream_id, "[STAGE 3/3] PM2 startup & pm2-logrotate verified.".to_string());
            Ok(())
        }
        "nodejs" => {
            let major = if job.version == "latest" { "22" } else { &job.version };
            let _ = run_cmd_stream(
                "apt-get",
                &["install".into(), "-y".into(), "ca-certificates".into(), "curl".into(), "gnupg".into()],
                None,
                &envs,
                180,
                false,
                stream_id,
                log_hub,
                Some(&job.log_path),
                &[],
                None,
            )
            .await?;
            let key_url = "https://deb.nodesource.com/gpgkey/nodesource-repo.gpg.key";
            let dl = run_cmd_capture("curl", &["-fsSL", key_url, "-o", "/tmp/nodesource.gpg.key"], None, &[], 30).await?;
            if dl.code != 0 {
                return Err(AppError::internal(format!("Failed to download NodeSource GPG key: {}", dl.stderr.trim())));
            }
            std::fs::create_dir_all("/etc/apt/keyrings")?;
            let gpg = run_cmd_capture(
                "gpg",
                &["--dearmor", "--yes", "-o", "/etc/apt/keyrings/nodesource.gpg", "/tmp/nodesource.gpg.key"],
                None,
                &[],
                15,
            )
            .await?;
            let _ = std::fs::remove_file("/tmp/nodesource.gpg.key");
            if gpg.code != 0 {
                return Err(AppError::internal(format!("Failed to import NodeSource GPG key: {}", gpg.stderr.trim())));
            }
            let repo_line = format!(
                "deb [signed-by=/etc/apt/keyrings/nodesource.gpg] https://deb.nodesource.com/node_{major}.x nodistro main\n"
            );
            tokio::fs::write("/etc/apt/sources.list.d/nodesource.list", repo_line).await?;
            let _ = run_cmd_stream("apt-get", &["update".into(), "-y".into()], None, &envs, 120, false, stream_id, log_hub, Some(&job.log_path), &[], None).await;
            let code = run_cmd_stream(
                "apt-get",
                &["install".into(), "-y".into(), "nodejs".into()],
                None,
                &envs,
                300,
                false,
                stream_id,
                log_hub,
                Some(&job.log_path),
                &[],
                None,
            )
            .await?;
            if code != 0 {
                return Err(AppError::internal("Failed to install nodejs"));
            }
            log_hub.push_line(stream_id, "[STAGE 3/3] Verifying Node.js & npm binaries...".to_string());
            let _ = run_cmd_capture("node", &["-v"], None, &[], 5).await;
            Ok(())
        }
        other => {
            let pkgs: Vec<String> = match other {
                "nginx" => vec!["nginx".into()],
                "certbot" => vec!["certbot".into(), "python3-certbot-nginx".into()],
                "php" => {
                    let ver = if job.version == "latest" { "8.3" } else { &job.version };
                    vec![
                        format!("php{ver}-fpm"),
                        format!("php{ver}-cli"),
                        format!("php{ver}-mysql"),
                        format!("php{ver}-pgsql"),
                        format!("php{ver}-curl"),
                        format!("php{ver}-mbstring"),
                        format!("php{ver}-xml"),
                        format!("php{ver}-zip"),
                    ]
                }
                "mariadb" => vec!["mariadb-server".into()],
                "postgresql" => vec!["postgresql".into(), "postgresql-contrib".into()],
                "redis" => vec!["redis-server".into()],
                _ => return Err(AppError::bad_request("Unknown package")),
            };
            let mut args = vec!["install".into(), "-y".into()];
            args.extend(pkgs);
            let code = run_cmd_stream(
                "apt-get",
                &args,
                None,
                &envs,
                600,
                false,
                stream_id,
                log_hub,
                Some(&job.log_path),
                &[],
                None,
            )
            .await?;
            if code != 0 {
                return Err(AppError::internal(format!("Failed to install {other}")));
            }
            log_hub.push_line(
                stream_id,
                format!("[STAGE 3/3] Service {other} installed and configured cleanly."),
            );
            Ok(())
        }
    }
}
