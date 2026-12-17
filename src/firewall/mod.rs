use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::run_cmd_capture;
use crate::store::{CronJobRecord, Store};
use crate::validation::validate_port;

#[derive(Debug, Clone, Serialize)]
pub struct FirewallStatus {
    pub enabled: bool,
    pub installed: bool,
    pub protected_ports: Vec<u16>,
    pub ssh_ports: Vec<u16>,
    pub panel_port: u16,
    pub rules: Vec<FirewallRule>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FirewallRule {
    pub num: u32,
    pub to: String,
    pub action: String,
    pub from: String,
    pub protected: bool,
}

#[derive(Debug, Deserialize)]
pub struct AddFirewallRuleReq {
    pub action: String, // allow / deny
    pub port: String,   // e.g. "80" or "8000:8100"
    pub proto: String,  // tcp / udp / any
    pub from_ip: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateCronReq {
    pub name: String,
    pub schedule: String,
    pub command: String,
}

/// Auto-detects active SSH ports from /etc/ssh/sshd_config and defaults to 22
pub async fn detect_ssh_ports(cfg: &AppConfig) -> Vec<u16> {
    let mut ports = Vec::new();
    if cfg.is_linux_prod {
        if let Ok(content) = tokio::fs::read_to_string("/etc/ssh/sshd_config").await {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with('#') {
                    continue;
                }
                if let Some(rest) = trimmed.strip_prefix("Port ") {
                    if let Ok(p) = rest.trim().parse::<u16>() {
                        if !ports.contains(&p) {
                            ports.push(p);
                        }
                    }
                }
            }
        }
    }
    if ports.is_empty() {
        ports.push(22);
    }
    ports
}

pub async fn get_firewall_status(cfg: &AppConfig, store: &Store) -> AppResult<FirewallStatus> {
    let panel_port: u16 = store
        .get_setting("panel_port")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(cfg.port);
    let ssh_ports = detect_ssh_ports(cfg).await;
    let mut protected_ports = ssh_ports.clone();
    if !protected_ports.contains(&panel_port) {
        protected_ports.push(panel_port);
    }

    if !cfg!(target_os = "linux") {
        return Ok(FirewallStatus {
            enabled: false,
            installed: false,
            protected_ports,
            ssh_ports,
            panel_port,
            rules: vec![],
        });
    }

    let out = run_cmd_capture("ufw", &["status", "numbered"], None, &[], 10).await;
    match out {
        Ok(res) if res.code == 0 => {
            let enabled = res.stdout.lines().any(|l| l.contains("Status: active"));
            let mut rules = Vec::new();
            for line in res.stdout.lines() {
                if let Some(rule) = parse_ufw_numbered_line(line, &protected_ports) {
                    rules.push(rule);
                }
            }
            Ok(FirewallStatus {
                enabled,
                installed: true,
                protected_ports,
                ssh_ports,
                panel_port,
                rules,
            })
        }
        _ => Ok(FirewallStatus {
            enabled: false,
            installed: std::path::Path::new("/usr/sbin/ufw").exists(),
            protected_ports,
            ssh_ports,
            panel_port,
            rules: vec![],
        }),
    }
}

fn parse_ufw_numbered_line(line: &str, protected_ports: &[u16]) -> Option<FirewallRule> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') {
        return None;
    }
    let end_bracket = trimmed.find(']')?;
    let num: u32 = trimmed[1..end_bracket].trim().parse().ok()?;
    let rest = trimmed[end_bracket + 1..].trim();
    let cols: Vec<&str> = rest.split("  ").map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    let to = cols.first().copied().unwrap_or("").to_string();
    let action = cols.get(1).copied().unwrap_or("").to_string();
    let from = cols.get(2).copied().unwrap_or("Anywhere").to_string();
    let port_num: Option<u16> = to.split('/').next().and_then(|p| p.parse().ok());
    let protected = port_num.map(|p| protected_ports.contains(&p)).unwrap_or(false);
    Some(FirewallRule {
        num,
        to,
        action,
        from,
        protected,
    })
}

pub async fn toggle_ufw(cfg: &AppConfig, store: &Store, enable: bool) -> AppResult<String> {
    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("UFW firewall requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to manage UFW firewall"));
    }
    if enable {
        // SSH + Panel lockout safeguard: always ensure SSH & Panel ports are allowed BEFORE enabling UFW
        let ssh_ports = detect_ssh_ports(cfg).await;
        for p in ssh_ports {
            let rule = format!("{p}/tcp");
            let _ = run_cmd_capture("ufw", &["allow", &rule], None, &[], 10).await;
        }
        let panel_port: u16 = store
            .get_setting("panel_port")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(cfg.port);
        let restrict_ip = store
            .get_setting("restrict_ip_access")?
            .map(|v| v == "true")
            .unwrap_or(false);
        if !restrict_ip {
            let prule = format!("{panel_port}/tcp");
            let _ = run_cmd_capture("ufw", &["allow", &prule], None, &[], 10).await;
        }
        let _ = run_cmd_capture("ufw", &["allow", "80/tcp"], None, &[], 10).await;
        let _ = run_cmd_capture("ufw", &["allow", "443/tcp"], None, &[], 10).await;
        let res = run_cmd_capture("ufw", &["--force", "enable"], None, &[], 15).await?;
        if res.code != 0 {
            return Err(AppError::internal(format!("Failed to enable UFW: {}", res.stderr)));
        }
        Ok("UFW enabled with SSH & Panel ports safeguarded".to_string())
    } else {
        let res = run_cmd_capture("ufw", &["disable"], None, &[], 15).await?;
        if res.code != 0 {
            return Err(AppError::internal(format!("Failed to disable UFW: {}", res.stderr)));
        }
        Ok("UFW disabled".to_string())
    }
}

pub async fn add_ufw_rule(cfg: &AppConfig, req: &AddFirewallRuleReq) -> AppResult<String> {
    let action = match req.action.to_ascii_lowercase().as_str() {
        "allow" => "allow",
        "deny" => "deny",
        _ => return Err(AppError::bad_request("Action must be 'allow' or 'deny'")),
    };
    let port_clean = req.port.trim();
    if port_clean.contains(':') {
        let parts: Vec<&str> = port_clean.split(':').collect();
        if parts.len() != 2 {
            return Err(AppError::bad_request("Invalid port range"));
        }
        let p1: u16 = parts[0].parse().map_err(|_| AppError::bad_request("Invalid start port"))?;
        let p2: u16 = parts[1].parse().map_err(|_| AppError::bad_request("Invalid end port"))?;
        validate_port(p1)?;
        validate_port(p2)?;
    } else {
        let p: u16 = port_clean.parse().map_err(|_| AppError::bad_request("Invalid port number"))?;
        validate_port(p)?;
    }

    let proto = match req.proto.to_ascii_lowercase().as_str() {
        "tcp" | "udp" => Some(req.proto.to_ascii_lowercase()),
        "any" | "" => None,
        _ => return Err(AppError::bad_request("Protocol must be tcp, udp, or any")),
    };

    let target = match proto {
        Some(p) => format!("{port_clean}/{p}"),
        None => port_clean.to_string(),
    };

    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("UFW firewall requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to add UFW rules"));
    }

    let mut args: Vec<String> = vec![action.to_string()];
    if let Some(ref ip) = req.from_ip.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !ip.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'/')) {
            return Err(AppError::bad_request("Invalid source IP/CIDR"));
        }
        args.push("from".to_string());
        args.push((*ip).to_string());
        args.push("to".to_string());
        args.push("any".to_string());
        args.push("port".to_string());
        args.push(port_clean.to_string());
    } else {
        args.push(target.clone());
    }

    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let res = run_cmd_capture("ufw", &arg_refs, None, &[], 15).await?;
    if res.code != 0 {
        return Err(AppError::internal(format!("Failed to add rule: {}", res.stderr)));
    }
    Ok(format!("Rule added: {action} {target}"))
}

pub async fn delete_ufw_rule(cfg: &AppConfig, store: &Store, rule_num: u32) -> AppResult<String> {
    let status = get_firewall_status(cfg, store).await?;
    if let Some(rule) = status.rules.iter().find(|r| r.num == rule_num) {
        if rule.protected {
            return Err(AppError::forbidden(
                "Cannot delete rule protecting active SSH or loneCP panel port",
            ));
        }
    }
    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("UFW firewall requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to delete UFW rules"));
    }
    let num_str = rule_num.to_string();
    let res = run_cmd_capture("ufw", &["--force", "delete", &num_str], None, &[], 15).await?;
    if res.code != 0 {
        return Err(AppError::internal(format!("Failed to delete rule: {}", res.stderr)));
    }
    Ok(format!("Deleted UFW rule #{rule_num}"))
}

// --- Cron Jobs ---

pub fn list_cron_jobs(store: &Store) -> AppResult<Vec<CronJobRecord>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, schedule, command, enabled, created_at FROM cron_jobs ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CronJobRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                schedule: r.get(2)?,
                command: r.get(3)?,
                enabled: r.get::<_, i64>(4)? != 0,
                created_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub fn create_cron_job(cfg: &AppConfig, store: &Store, req: &CreateCronReq) -> AppResult<CronJobRecord> {
    let name = req.name.trim();
    let schedule = req.schedule.trim();
    let command = req.command.trim();

    if name.is_empty() || name.len() > 64 || name.contains('\n') || name.contains('\r') {
        return Err(AppError::bad_request("Cron name must be 1-64 characters without newlines"));
    }
    let fields: Vec<&str> = schedule.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(AppError::bad_request("Cron schedule must have 5 fields (e.g. '0 * * * *')"));
    }
    if command.is_empty() || command.contains('\n') || command.contains('\r') {
        return Err(AppError::bad_request("Invalid cron command"));
    }

    let now = chrono::Utc::now().to_rfc3339();
    let id = store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO cron_jobs (name, schedule, command, enabled, created_at) VALUES (?1, ?2, ?3, 1, ?4)",
            params![name, schedule, command, now],
        )?;
        Ok(conn.last_insert_rowid())
    })?;
    sync_cron_file(cfg, store)?;

    Ok(CronJobRecord {
        id,
        name: name.to_string(),
        schedule: schedule.to_string(),
        command: command.to_string(),
        enabled: true,
        created_at: now,
    })
}

pub fn toggle_cron_job(cfg: &AppConfig, store: &Store, id: i64, enabled: bool) -> AppResult<()> {
    store.with_conn(|conn| {
        conn.execute(
            "UPDATE cron_jobs SET enabled = ?1 WHERE id = ?2",
            params![if enabled { 1 } else { 0 }, id],
        )?;
        Ok(())
    })?;
    sync_cron_file(cfg, store)
}

pub fn delete_cron_job(cfg: &AppConfig, store: &Store, id: i64) -> AppResult<()> {
    store.with_conn(|conn| {
        conn.execute("DELETE FROM cron_jobs WHERE id = ?1", params![id])?;
        Ok(())
    })?;
    sync_cron_file(cfg, store)
}

fn sync_cron_file(cfg: &AppConfig, store: &Store) -> AppResult<()> {
    let jobs = list_cron_jobs(store)?;
    let mut content = String::from("# Managed by loneCP — do not edit manually\nSHELL=/bin/sh\nPATH=/usr/local/sbin:/usr/local/bin:/sbin:/bin:/usr/sbin:/usr/bin\n\n");
    for job in jobs {
        if job.enabled {
            content.push_str(&format!("# {}\n{} root {}\n", job.name, job.schedule, job.command));
        }
    }
    let path = if cfg.is_linux_prod {
        std::path::PathBuf::from("/etc/cron.d/lonecp")
    } else {
        cfg.config_dir.join("cron-lonecp")
    };
    std::fs::write(path, content)?;
    Ok(())
}
