use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::crypto::random_password;
use crate::error::{AppError, AppResult};

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRecord {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub totp_secret_enc: String,
    pub totp_enabled: bool,
    pub token_version: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubAppRecord {
    pub id: i64,
    pub name: String,
    pub repo_url: String,
    pub auth_type: String,
    pub secret_enc: String,
    pub branch: String,
    pub target_ref: String,
    pub current_commit: String,
    pub current_tag: String,
    pub base_path: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppServiceRecord {
    pub id: i64,
    pub app_id: i64,
    pub name: String,
    pub root_dir: String,
    pub service_type: String,
    pub install_cmd: String,
    pub build_cmd: String,
    pub start_cmd: String,
    pub output_dir: String,
    pub port: u16,
    pub pm2_name: String,
    pub env_enc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeploymentRecord {
    pub id: i64,
    pub app_id: i64,
    pub ref_name: String,
    pub commit_hash: String,
    pub status: String,
    pub duration_ms: i64,
    pub log_path: String,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainRecord {
    pub id: i64,
    pub domain: String,
    pub mode: String,
    pub upstream_port: u16,
    pub root_path: String,
    pub php_version: String,
    pub websocket_enabled: bool,
    pub max_body_mb: u32,
    pub app_service_id: Option<i64>,
    pub ssl_enabled: bool,
    pub force_https: bool,
    pub ssl_expires_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallerJobRecord {
    pub id: i64,
    pub package_name: String,
    pub version: String,
    pub action: String,
    pub status: String,
    pub log_path: String,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJobRecord {
    pub id: i64,
    pub name: String,
    pub schedule: String,
    pub command: String,
    pub enabled: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogRecord {
    pub id: i64,
    pub timestamp: String,
    pub username: String,
    pub ip_address: String,
    pub action: String,
    pub target: String,
    pub status: String,
    pub detail: String,
}

impl Store {
    pub fn open(db_path: &Path) -> AppResult<Self> {
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            PRAGMA foreign_keys = ON;
            PRAGMA temp_store = MEMORY;
            ",
        )?;
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        store.migrate()?;
        store.recover_interrupted_jobs()?;
        Ok(store)
    }

    pub fn with_conn<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&Connection) -> AppResult<T>,
    {
        let guard = self
            .conn
            .lock()
            .map_err(|_| AppError::internal("Database lock poisoned"))?;
        f(&guard)
    }

    fn migrate(&self) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS users (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    username TEXT NOT NULL UNIQUE,
                    password_hash TEXT NOT NULL,
                    totp_secret_enc TEXT NOT NULL DEFAULT '',
                    totp_enabled INTEGER NOT NULL DEFAULT 0,
                    token_version INTEGER NOT NULL DEFAULT 1,
                    created_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS github_apps (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL UNIQUE,
                    repo_url TEXT NOT NULL,
                    auth_type TEXT NOT NULL DEFAULT 'public',
                    secret_enc TEXT NOT NULL DEFAULT '',
                    branch TEXT NOT NULL DEFAULT 'main',
                    target_ref TEXT NOT NULL DEFAULT 'main',
                    current_commit TEXT NOT NULL DEFAULT '',
                    current_tag TEXT NOT NULL DEFAULT '',
                    base_path TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS app_services (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    app_id INTEGER NOT NULL REFERENCES github_apps(id) ON DELETE CASCADE,
                    name TEXT NOT NULL,
                    root_dir TEXT NOT NULL DEFAULT '.',
                    service_type TEXT NOT NULL DEFAULT 'pm2',
                    install_cmd TEXT NOT NULL DEFAULT 'npm ci',
                    build_cmd TEXT NOT NULL DEFAULT 'npm run build',
                    start_cmd TEXT NOT NULL DEFAULT 'npm start',
                    output_dir TEXT NOT NULL DEFAULT 'dist',
                    port INTEGER NOT NULL DEFAULT 3000,
                    pm2_name TEXT NOT NULL DEFAULT '',
                    env_enc TEXT NOT NULL DEFAULT '',
                    UNIQUE(app_id, name)
                );

                CREATE TABLE IF NOT EXISTS deployments (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    app_id INTEGER NOT NULL REFERENCES github_apps(id) ON DELETE CASCADE,
                    ref_name TEXT NOT NULL,
                    commit_hash TEXT NOT NULL DEFAULT '',
                    status TEXT NOT NULL,
                    duration_ms INTEGER NOT NULL DEFAULT 0,
                    log_path TEXT NOT NULL,
                    started_at TEXT NOT NULL,
                    finished_at TEXT
                );

                CREATE TABLE IF NOT EXISTS domains (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    domain TEXT NOT NULL UNIQUE,
                    mode TEXT NOT NULL DEFAULT 'proxy',
                    upstream_port INTEGER NOT NULL DEFAULT 3000,
                    root_path TEXT NOT NULL DEFAULT '',
                    php_version TEXT NOT NULL DEFAULT '8.3',
                    websocket_enabled INTEGER NOT NULL DEFAULT 1,
                    max_body_mb INTEGER NOT NULL DEFAULT 50,
                    app_service_id INTEGER REFERENCES app_services(id) ON DELETE SET NULL,
                    ssl_enabled INTEGER NOT NULL DEFAULT 0,
                    force_https INTEGER NOT NULL DEFAULT 0,
                    ssl_expires_at TEXT,
                    created_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS installer_jobs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    package_name TEXT NOT NULL,
                    version TEXT NOT NULL DEFAULT 'latest',
                    action TEXT NOT NULL,
                    status TEXT NOT NULL,
                    log_path TEXT NOT NULL,
                    started_at TEXT NOT NULL,
                    finished_at TEXT
                );

                CREATE TABLE IF NOT EXISTS cron_jobs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL UNIQUE,
                    schedule TEXT NOT NULL,
                    command TEXT NOT NULL,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    created_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS audit_logs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    timestamp TEXT NOT NULL,
                    username TEXT NOT NULL,
                    ip_address TEXT NOT NULL,
                    action TEXT NOT NULL,
                    target TEXT NOT NULL,
                    status TEXT NOT NULL,
                    detail TEXT NOT NULL DEFAULT ''
                );
                CREATE TABLE IF NOT EXISTS pm2_groups (
                    app_name TEXT PRIMARY KEY,
                    section_name TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_audit_ts ON audit_logs(id DESC);
                CREATE INDEX IF NOT EXISTS idx_deploy_app ON deployments(app_id, id DESC);
                ",
            )?;

            // Seed default settings safely
            let defaults = [
                ("panel_port", "8443"),
                ("access_mode", "ip"),
                ("panel_domain", ""),
                ("restrict_ip_access", "false"),
                ("release_retention_count", "5"),
                ("backup_retention_count", "7"),
                ("swap_alert_mb", "512"),
                ("timezone", "UTC"),
            ];
            for (k, v) in defaults {
                conn.execute(
                    "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
                    params![k, v],
                )?;
            }
            Ok(())
        })
    }

    /// Startup recovery: mark jobs left in `running` state after crash/reboot as `interrupted`.
    /// Never affects running PM2/Nginx user workloads.
    pub fn recover_interrupted_jobs(&self) -> AppResult<()> {
        let now = chrono::Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let d_count = conn.execute(
                "UPDATE deployments SET status = 'interrupted', finished_at = ?1 WHERE status = 'running'",
                params![now],
            )?;
            let i_count = conn.execute(
                "UPDATE installer_jobs SET status = 'interrupted', finished_at = ?1 WHERE status = 'running'",
                params![now],
            )?;
            if d_count > 0 || i_count > 0 {
                tracing::warn!(
                    deployments_recovered = d_count,
                    installer_jobs_recovered = i_count,
                    "Recovered interrupted background jobs from previous run"
                );
            }
            Ok(())
        })
    }

    pub fn ensure_default_admin<F>(&self, hash_fn: F) -> AppResult<Option<String>>
    where
        F: FnOnce(&str) -> AppResult<String>,
    {
        let user_count: i64 = self.with_conn(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?)
        })?;

        if user_count > 0 {
            return Ok(None);
        }

        let initial_password = std::env::var("LONECP_INIT_PASSWORD")
            .ok()
            .filter(|s| s.len() >= 8)
            .unwrap_or_else(|| random_password(16));
        let hash = hash_fn(&initial_password)?;
        let now = chrono::Utc::now().to_rfc3339();

        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO users (username, password_hash, totp_secret_enc, totp_enabled, token_version, created_at)
                 VALUES (?1, ?2, '', 0, 1, ?3)",
                params!["admin", hash, now],
            )?;
            Ok(())
        })?;

        Ok(Some(initial_password))
    }

    pub fn get_user_by_username(&self, username: &str) -> AppResult<Option<UserRecord>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT id, username, password_hash, totp_secret_enc, totp_enabled, token_version, created_at
                     FROM users WHERE username = ?1",
                    params![username],
                    |row| {
                        Ok(UserRecord {
                            id: row.get(0)?,
                            username: row.get(1)?,
                            password_hash: row.get(2)?,
                            totp_secret_enc: row.get(3)?,
                            totp_enabled: row.get::<_, i64>(4)? != 0,
                            token_version: row.get(5)?,
                            created_at: row.get(6)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    pub fn get_user_by_id(&self, user_id: i64) -> AppResult<Option<UserRecord>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT id, username, password_hash, totp_secret_enc, totp_enabled, token_version, created_at
                     FROM users WHERE id = ?1",
                    params![user_id],
                    |row| {
                        Ok(UserRecord {
                            id: row.get(0)?,
                            username: row.get(1)?,
                            password_hash: row.get(2)?,
                            totp_secret_enc: row.get(3)?,
                            totp_enabled: row.get::<_, i64>(4)? != 0,
                            token_version: row.get(5)?,
                            created_at: row.get(6)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    pub fn get_setting(&self, key: &str) -> AppResult<Option<String>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }

    pub fn get_all_settings(&self) -> AppResult<std::collections::BTreeMap<String, String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT key, value FROM settings ORDER BY key ASC")?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
            let mut map = std::collections::BTreeMap::new();
            for row in rows {
                let (k, v) = row?;
                map.insert(k, v);
            }
            Ok(map)
        })
    }

    pub fn set_setting(&self, key: &str, value: &str) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }

    pub fn write_audit(
        &self,
        username: &str,
        ip: &str,
        action: &str,
        target: &str,
        status: &str,
        detail: &str,
    ) {
        let now = chrono::Utc::now().to_rfc3339();
        let res = self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO audit_logs (timestamp, username, ip_address, action, target, status, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![now, username, ip, action, target, status, detail],
            )?;
            // Keep audit log bounded (latest 5000 rows) to prevent unbounded DB growth
            conn.execute(
                "DELETE FROM audit_logs WHERE id NOT IN (SELECT id FROM audit_logs ORDER BY id DESC LIMIT 5000)",
                [],
            )?;
            Ok(())
        });
        if let Err(e) = res {
            tracing::warn!(?e, "Failed to write audit log");
        }
    }

    pub fn list_audit_logs(&self, limit: usize, search: Option<&str>) -> AppResult<Vec<AuditLogRecord>> {
        let lim = limit.clamp(1, 500) as i64;
        self.with_conn(|conn| {
            let mut out = Vec::new();
            if let Some(q) = search.filter(|s| !s.trim().is_empty()) {
                let pattern = format!("%{}%", q.trim());
                let mut stmt = conn.prepare(
                    "SELECT id, timestamp, username, ip_address, action, target, status, detail
                     FROM audit_logs
                     WHERE action LIKE ?1 OR target LIKE ?1 OR detail LIKE ?1 OR username LIKE ?1
                     ORDER BY id DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![pattern, lim], map_audit_row)?;
                for r in rows {
                    out.push(r?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT id, timestamp, username, ip_address, action, target, status, detail
                     FROM audit_logs ORDER BY id DESC LIMIT ?1",
                )?;
                let rows = stmt.query_map(params![lim], map_audit_row)?;
                for r in rows {
                    out.push(r?);
                }
            }
            Ok(out)
        })
    }

    pub fn get_pm2_sections(&self) -> AppResult<std::collections::HashMap<String, String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT app_name, section_name FROM pm2_groups")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut map = std::collections::HashMap::new();
            for row in rows {
                let (app, sec) = row?;
                map.insert(app, sec);
            }
            Ok(map)
        })
    }

    pub fn set_pm2_section(&self, app_name: &str, section_name: &str) -> AppResult<()> {
        let now = chrono::Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            if section_name.trim().is_empty() {
                conn.execute("DELETE FROM pm2_groups WHERE app_name = ?1", params![app_name])?;
            } else {
                conn.execute(
                    "INSERT INTO pm2_groups (app_name, section_name, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(app_name) DO UPDATE SET section_name = excluded.section_name, updated_at = excluded.updated_at",
                    params![app_name, section_name.trim(), now],
                )?;
            }
            Ok(())
        })
    }

    pub fn delete_pm2_section(&self, app_name: &str) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute("DELETE FROM pm2_groups WHERE app_name = ?1", params![app_name])?;
            Ok(())
        })
    }
}

fn map_audit_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuditLogRecord> {
    Ok(AuditLogRecord {
        id: row.get(0)?,
        timestamp: row.get(1)?,
        username: row.get(2)?,
        ip_address: row.get(3)?,
        action: row.get(4)?,
        target: row.get(5)?,
        status: row.get(6)?,
        detail: row.get(7)?,
    })
}
