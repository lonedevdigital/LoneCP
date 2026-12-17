use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::run_cmd_capture;
use crate::validation::validate_db_ident;

#[derive(Debug, Clone, Serialize)]
pub struct DatabaseInfo {
    pub engine: String,
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupFileInfo {
    pub filename: String,
    pub engine: String,
    pub size_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DbUserInfo {
    pub username: String,
    pub host: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DbTableInfo {
    pub name: String,
    pub rows: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RedisInfo {
    pub running: bool,
    pub version: String,
    pub used_memory_human: String,
    pub connected_clients: u64,
    pub total_keys: u64,
    pub uptime_secs: u64,
}

#[derive(Debug, Deserialize)]
pub struct CreateDatabaseReq {
    pub engine: String, // mariadb | postgresql
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateDbUserReq {
    pub engine: String,
    pub username: String,
    pub password: String,
    pub database: String,
    pub host: Option<String>, // localhost | %
}

#[derive(Debug, Deserialize)]
pub struct BackupRestoreReq {
    pub engine: String,
    pub database: String,
    pub filename: Option<String>,
}

pub async fn list_databases(cfg: &AppConfig, engine: &str) -> AppResult<Vec<DatabaseInfo>> {
    let _ = cfg;
    match engine {
        "mariadb" => {
            // Ubuntu/Debian MariaDB uses unix_socket auth as root without password
            let sql = "SELECT table_schema, COALESCE(SUM(data_length + index_length), 0) FROM information_schema.tables GROUP BY table_schema;";
            let out = run_cmd_capture("mariadb", &["-N", "-B", "-e", sql], None, &[], 10).await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("MariaDB query failed: {}", out.stderr.trim())));
            }
            let mut list = Vec::new();
            for line in out.stdout.lines() {
                let mut cols = line.split('\t');
                let Some(name) = cols.next() else { continue };
                if matches!(name, "information_schema" | "performance_schema" | "mysql" | "sys") {
                    continue;
                }
                let size_bytes: u64 = cols.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                list.push(DatabaseInfo {
                    engine: "mariadb".into(),
                    name: name.to_string(),
                    size_bytes,
                });
            }
            Ok(list)
        }
        "postgresql" => {
            let sql = "SELECT datname, pg_database_size(datname) FROM pg_database WHERE datistemplate = false;";
            let out = run_cmd_capture(
                "su",
                &["-", "postgres", "-c", &format!("psql -t -A -F $'\\t' -c \"{sql}\"")],
                None,
                &[],
                10,
            )
            .await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("PostgreSQL query failed: {}", out.stderr.trim())));
            }
            let mut list = Vec::new();
            for line in out.stdout.lines() {
                let mut cols = line.split('\t');
                let Some(name) = cols.next() else { continue };
                if name.is_empty() || name == "postgres" {
                    continue;
                }
                let size_bytes: u64 = cols.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                list.push(DatabaseInfo {
                    engine: "postgresql".into(),
                    name: name.to_string(),
                    size_bytes,
                });
            }
            Ok(list)
        }
        _ => Err(AppError::bad_request("Engine must be mariadb or postgresql")),
    }
}

pub async fn create_database(_cfg: &AppConfig, req: &CreateDatabaseReq) -> AppResult<String> {
    let db_name = validate_db_ident(&req.name)?;

    match req.engine.as_str() {
        "mariadb" => {
            let sql = format!("CREATE DATABASE IF NOT EXISTS `{db_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;");
            let out = run_cmd_capture("mariadb", &["-e", &sql], None, &[], 10).await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("Failed to create DB: {}", out.stderr.trim())));
            }
            Ok(format!("MariaDB database '{db_name}' created"))
        }
        "postgresql" => {
            let out = run_cmd_capture("su", &["-", "postgres", "-c", &format!("createdb {db_name}")], None, &[], 10).await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("Failed to create PostgreSQL DB: {}", out.stderr.trim())));
            }
            Ok(format!("PostgreSQL database '{db_name}' created"))
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

pub async fn delete_database(_cfg: &AppConfig, engine: &str, name: &str) -> AppResult<String> {
    let db_name = validate_db_ident(name)?;

    match engine {
        "mariadb" => {
            let sql = format!("DROP DATABASE IF EXISTS `{db_name}`;");
            let out = run_cmd_capture("mariadb", &["-e", &sql], None, &[], 10).await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("Failed to drop DB: {}", out.stderr.trim())));
            }
            Ok(format!("MariaDB database '{db_name}' dropped"))
        }
        "postgresql" => {
            let out = run_cmd_capture("su", &["-", "postgres", "-c", &format!("dropdb {db_name}")], None, &[], 10).await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("Failed to drop DB: {}", out.stderr.trim())));
            }
            Ok(format!("PostgreSQL database '{db_name}' dropped"))
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

pub async fn create_db_user(cfg: &AppConfig, req: &CreateDbUserReq) -> AppResult<String> {
    let user = validate_db_ident(&req.username)?;
    let db = validate_db_ident(&req.database)?;
    if req.password.len() < 8 {
        return Err(AppError::bad_request("Database password must be at least 8 characters"));
    }
    if req.password.bytes().any(|b| b.is_ascii_control())
        || req.password.contains('\'')
        || req.password.contains('\\')
    {
        return Err(AppError::bad_request("Password contains disallowed quote, backslash, or control characters"));
    }
    let host = match req.host.as_deref().unwrap_or("localhost") {
        "localhost" => "localhost",
        "%" => "%",
        _ => return Err(AppError::bad_request("Host must be 'localhost' or '%'")),
    };

    let _ = cfg;
    match req.engine.as_str() {
        "mariadb" => {
            // Pipe SQL via stdin so password never appears in `ps` process args
            let sql = format!(
                "CREATE USER IF NOT EXISTS '{user}'@'{host}' IDENTIFIED BY '{pw}';\nGRANT ALL PRIVILEGES ON `{db}`.* TO '{user}'@'{host}';\nFLUSH PRIVILEGES;\n",
                pw = req.password
            );
            run_sql_stdin("mariadb", &[], &sql).await?;
            Ok(format!("User '{user}' granted privileges on '{db}'"))
        }
        "postgresql" => {
            let sql = format!(
                "DO $$ BEGIN CREATE USER {user} WITH PASSWORD '{pw}'; EXCEPTION WHEN duplicate_object THEN ALTER USER {user} WITH PASSWORD '{pw}'; END $$;\nGRANT ALL PRIVILEGES ON DATABASE {db} TO {user};\n",
                pw = req.password
            );
            run_sql_stdin("su", &["-", "postgres", "-c", "psql -v ON_ERROR_STOP=1"], &sql).await?;
            Ok(format!("PostgreSQL user '{user}' granted privileges on '{db}'"))
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

async fn run_sql_stdin(bin: &str, args: &[&str], sql: &str) -> AppResult<()> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::internal(format!("Failed to execute {bin}: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(sql.as_bytes()).await?;
    }
    let output = child.wait_with_output().await?;
    if !output.status.success() {
        return Err(AppError::internal(format!(
            "SQL execution failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

pub async fn backup_database(cfg: &AppConfig, engine: &str, db_name_raw: &str) -> AppResult<BackupFileInfo> {
    let db_name = validate_db_ident(db_name_raw)?;
    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let filename = format!("{engine}-{db_name}-{ts}.sql.gz");
    let dest = cfg.backups_dir.join(&filename);

    let dump_out = match engine {
        "mariadb" => run_cmd_capture("mysqldump", &["--single-transaction", &db_name], None, &[], 180).await?,
        "postgresql" => run_cmd_capture("su", &["-", "postgres", "-c", &format!("pg_dump {db_name}")], None, &[], 180).await?,
        _ => return Err(AppError::bad_request("Unsupported engine")),
    };
    if dump_out.code != 0 {
        return Err(AppError::internal(format!("Dump failed: {}", dump_out.stderr.trim())));
    }
    let file = std::fs::File::create(&dest)?;
    let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    use std::io::Write;
    gz.write_all(dump_out.stdout.as_bytes())?;
    gz.finish()?;

    let size_bytes = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    Ok(BackupFileInfo {
        filename,
        engine: engine.to_string(),
        size_bytes,
        created_at: chrono::Utc::now().to_rfc3339(),
    })
}

pub fn list_backups(cfg: &AppConfig) -> AppResult<Vec<BackupFileInfo>> {
    let mut out = Vec::new();
    if !cfg.backups_dir.exists() {
        return Ok(out);
    }
    for entry in std::fs::read_dir(&cfg.backups_dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".sql.gz") {
            continue;
        }
        let meta = entry.metadata()?;
        let engine = name.split('-').next().unwrap_or("unknown").to_string();
        let created_at = meta
            .modified()
            .ok()
            .map(|t| {
                let dt: chrono::DateTime<chrono::Utc> = t.into();
                dt.to_rfc3339()
            })
            .unwrap_or_default();
        out.push(BackupFileInfo {
            filename: name,
            engine,
            size_bytes: meta.len(),
            created_at,
        });
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(out)
}

pub fn resolve_backup_file(cfg: &AppConfig, filename: &str) -> AppResult<PathBuf> {
    let clean = filename.trim();
    if clean.is_empty()
        || clean.contains("..")
        || !clean.ends_with(".sql.gz")
        || !clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(AppError::bad_request("Invalid backup filename"));
    }
    let path = cfg.backups_dir.join(clean);
    if !path.exists() {
        return Err(AppError::not_found("Backup file not found"));
    }
    Ok(path)
}

pub async fn restore_database(cfg: &AppConfig, req: &BackupRestoreReq) -> AppResult<String> {
    let db_name = validate_db_ident(&req.database)?;
    let fname = req
        .filename
        .as_deref()
        .ok_or_else(|| AppError::bad_request("Backup filename is required"))?;
    let path = resolve_backup_file(cfg, fname)?;

    let file = std::fs::File::open(&path)?;
    let mut gz = flate2::read::GzDecoder::new(file);
    let mut sql = String::new();
    use std::io::Read;
    gz.read_to_string(&mut sql)
        .map_err(|e| AppError::bad_request(format!("Failed to decompress backup: {e}")))?;

    let _ = cfg;
    match req.engine.as_str() {
        "mariadb" => {
            run_sql_stdin("mariadb", &[&db_name], &sql).await?;
            Ok(format!("Restored '{fname}' into MariaDB '{db_name}'"))
        }
        "postgresql" => {
            let cmd = format!("psql -v ON_ERROR_STOP=1 -d {db_name}");
            run_sql_stdin("su", &["-", "postgres", "-c", &cmd], &sql).await?;
            Ok(format!("Restored '{fname}' into PostgreSQL '{db_name}'"))
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

pub fn delete_backup(cfg: &AppConfig, filename: &str) -> AppResult<()> {
    let path = resolve_backup_file(cfg, filename)?;
    std::fs::remove_file(path)?;
    Ok(())
}

pub async fn restore_uploaded_sql(engine: &str, db_raw: &str, bytes: &[u8], is_gz: bool) -> AppResult<String> {
    let db_name = validate_db_ident(db_raw)?;
    let sql = if is_gz {
        use std::io::Read;
        let mut gz = flate2::read::GzDecoder::new(bytes);
        let mut out = String::new();
        gz.read_to_string(&mut out)
            .map_err(|e| AppError::bad_request(format!("Invalid .sql.gz archive: {e}")))?;
        out
    } else {
        String::from_utf8(bytes.to_vec())
            .map_err(|_| AppError::bad_request("SQL file must be UTF-8 text"))?
    };

    match engine {
        "mariadb" => {
            run_sql_stdin("mariadb", &[&db_name], &sql).await?;
            Ok(format!("Imported SQL dump into MariaDB '{db_name}'"))
        }
        "postgresql" => {
            let cmd = format!("psql -v ON_ERROR_STOP=1 -d {db_name}");
            run_sql_stdin("su", &["-", "postgres", "-c", &cmd], &sql).await?;
            Ok(format!("Imported SQL dump into PostgreSQL '{db_name}'"))
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

pub async fn list_db_users(engine: &str) -> AppResult<Vec<DbUserInfo>> {
    match engine {
        "mariadb" => {
            let sql = "SELECT User, Host FROM mysql.user WHERE User NOT IN ('', 'mariadb.sys', 'mysql', 'root') ORDER BY User;";
            let out = run_cmd_capture("mariadb", &["-N", "-B", "-e", sql], None, &[], 10).await;
            let Ok(res) = out else { return Ok(vec![]) };
            if res.code != 0 {
                return Ok(vec![]);
            }
            let mut list = Vec::new();
            for line in res.stdout.lines() {
                let mut cols = line.split('\t');
                let Some(u) = cols.next() else { continue };
                let host = cols.next().unwrap_or("localhost");
                list.push(DbUserInfo {
                    username: u.to_string(),
                    host: host.to_string(),
                });
            }
            Ok(list)
        }
        "postgresql" => {
            let sql = "SELECT usename FROM pg_user WHERE usename != 'postgres' ORDER BY usename;";
            let out = run_cmd_capture(
                "su",
                &["-", "postgres", "-c", &format!("psql -t -A -c \"{sql}\"")],
                None,
                &[],
                10,
            )
            .await;
            let Ok(res) = out else { return Ok(vec![]) };
            if res.code != 0 {
                return Ok(vec![]);
            }
            Ok(res
                .stdout
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|u| DbUserInfo {
                    username: u.to_string(),
                    host: "local".to_string(),
                })
                .collect())
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

pub async fn delete_db_user(engine: &str, username: &str, host: Option<&str>) -> AppResult<String> {
    let user = validate_db_ident(username)?;
    if matches!(user.as_str(), "root" | "postgres" | "mysql") {
        return Err(AppError::forbidden("Refusing to drop built-in system database user"));
    }
    match engine {
        "mariadb" => {
            let h = match host.unwrap_or("localhost") {
                "localhost" => "localhost",
                "%" => "%",
                _ => return Err(AppError::bad_request("Host must be 'localhost' or '%'")),
            };
            let sql = format!("DROP USER IF EXISTS '{user}'@'{h}'; FLUSH PRIVILEGES;");
            run_sql_stdin("mariadb", &[], &sql).await?;
            Ok(format!("Dropped MariaDB user '{user}'@'{h}'"))
        }
        "postgresql" => {
            let sql = format!("DROP ROLE IF EXISTS {user};");
            run_sql_stdin("su", &["-", "postgres", "-c", "psql -v ON_ERROR_STOP=1"], &sql).await?;
            Ok(format!("Dropped PostgreSQL role '{user}'"))
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

pub async fn list_db_tables(engine: &str, db_raw: &str) -> AppResult<Vec<DbTableInfo>> {
    let db = validate_db_ident(db_raw)?;
    match engine {
        "mariadb" => {
            let sql = format!(
                "SELECT table_name, COALESCE(table_rows, 0), COALESCE(data_length + index_length, 0) FROM information_schema.tables WHERE table_schema = '{db}' ORDER BY (data_length + index_length) DESC;"
            );
            let out = run_cmd_capture("mariadb", &["-N", "-B", "-e", &sql], None, &[], 10).await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("Failed to list tables: {}", out.stderr.trim())));
            }
            let mut list = Vec::new();
            for line in out.stdout.lines() {
                let mut cols = line.split('\t');
                let Some(name) = cols.next() else { continue };
                let rows = cols.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let size_bytes = cols.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                list.push(DbTableInfo {
                    name: name.to_string(),
                    rows,
                    size_bytes,
                });
            }
            Ok(list)
        }
        "postgresql" => {
            let sql = "SELECT relname, COALESCE(n_live_tup, 0), pg_total_relation_size(relid) FROM pg_stat_user_tables ORDER BY pg_total_relation_size(relid) DESC;";
            let out = run_cmd_capture(
                "su",
                &["-", "postgres", "-c", &format!("psql -d {db} -t -A -F $'\\t' -c \"{sql}\"")],
                None,
                &[],
                10,
            )
            .await?;
            if out.code != 0 {
                return Err(AppError::internal(format!("Failed to list PG tables: {}", out.stderr.trim())));
            }
            let mut list = Vec::new();
            for line in out.stdout.lines() {
                let mut cols = line.split('\t');
                let Some(name) = cols.next().filter(|s| !s.is_empty()) else { continue };
                let rows = cols.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let size_bytes = cols.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                list.push(DbTableInfo {
                    name: name.to_string(),
                    rows,
                    size_bytes,
                });
            }
            Ok(list)
        }
        _ => Err(AppError::bad_request("Unsupported database engine")),
    }
}

pub async fn get_redis_info() -> RedisInfo {
    let Ok(ping) = run_cmd_capture("redis-cli", &["PING"], None, &[], 5).await else {
        return RedisInfo {
            running: false,
            version: String::new(),
            used_memory_human: "0B".to_string(),
            connected_clients: 0,
            total_keys: 0,
            uptime_secs: 0,
        };
    };
    if ping.code != 0 || !ping.stdout.trim().eq_ignore_ascii_case("PONG") {
        return RedisInfo {
            running: false,
            version: String::new(),
            used_memory_human: "0B".to_string(),
            connected_clients: 0,
            total_keys: 0,
            uptime_secs: 0,
        };
    }

    let info_out = run_cmd_capture("redis-cli", &["INFO"], None, &[], 5).await;
    let dbsize_out = run_cmd_capture("redis-cli", &["DBSIZE"], None, &[], 5).await;
    let mut version = String::new();
    let mut mem = "0B".to_string();
    let mut clients = 0u64;
    let mut uptime = 0u64;

    if let Ok(o) = info_out {
        for line in o.stdout.lines() {
            if let Some(v) = line.strip_prefix("redis_version:") {
                version = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("used_memory_human:") {
                mem = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("connected_clients:") {
                clients = v.trim().parse().unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("uptime_in_seconds:") {
                uptime = v.trim().parse().unwrap_or(0);
            }
        }
    }

    let total_keys = dbsize_out
        .ok()
        .and_then(|o| o.stdout.trim().parse::<u64>().ok())
        .unwrap_or(0);

    RedisInfo {
        running: true,
        version,
        used_memory_human: mem,
        connected_clients: clients,
        total_keys,
        uptime_secs: uptime,
    }
}

pub async fn redis_flush_all() -> AppResult<String> {
    let out = run_cmd_capture("redis-cli", &["FLUSHALL"], None, &[], 10).await?;
    if out.code != 0 {
        return Err(AppError::internal(format!("Redis FLUSHALL failed: {}", out.stderr.trim())));
    }
    Ok("Redis cache flushed cleanly (FLUSHALL)".to_string())
}
