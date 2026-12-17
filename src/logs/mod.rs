use serde::Serialize;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::run_cmd_capture;
use crate::pm2::read_pm2_logs;
use crate::validation::validate_domain;

#[derive(Debug, Serialize)]
pub struct LogResponse {
    pub source: String,
    pub lines: Vec<String>,
}

/// Efficiently tails up to `max_lines` using a bounded VecDeque (never loads huge logs into RAM)
pub fn tail_file_lines(path: &Path, max_lines: usize) -> AppResult<Vec<String>> {
    if !path.exists() {
        return Ok(vec![]);
    }
    let limit = max_lines.clamp(10, 2000);
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut ring: VecDeque<String> = VecDeque::with_capacity(limit);
    for line in reader.lines().map_while(Result::ok) {
        if ring.len() >= limit {
            ring.pop_front();
        }
        ring.push_back(line);
    }
    Ok(ring.into_iter().collect())
}

pub async fn query_logs(
    cfg: &AppConfig,
    source: &str,
    target: Option<&str>,
    stream: Option<&str>,
    search: Option<&str>,
    lines: usize,
) -> AppResult<LogResponse> {
    let limit = lines.clamp(10, 1000);
    let mut raw_lines = match source {
        "system" => {
            if !cfg!(target_os = "linux") {
                return Err(AppError::bad_request("Systemd journalctl logs require Ubuntu/Debian Linux"));
            }
            let n_str = limit.to_string();
            let mut args = vec!["-n", &n_str, "--no-pager", "-o", "short-iso"];
            let unit_clean;
            if let Some(unit) = target.map(str::trim).filter(|s| !s.is_empty()) {
                if !unit.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
                    return Err(AppError::bad_request("Invalid systemd unit name"));
                }
                unit_clean = unit.to_string();
                args.push("-u");
                args.push(&unit_clean);
            }
            let out = run_cmd_capture("journalctl", &args, None, &[], 10).await?;
            out.stdout.lines().map(|l| l.to_string()).collect()
        }
        "nginx" => {
            let log_kind = if stream == Some("error") { "error" } else { "access" };
            let path = if let Some(dom) = target.map(str::trim).filter(|s| !s.is_empty()) {
                let clean = validate_domain(dom)?;
                PathBuf::from(format!("/var/log/nginx/{clean}.{log_kind}.log"))
            } else {
                PathBuf::from(format!("/var/log/nginx/{log_kind}.log"))
            };
            tail_file_lines(&path, limit)?
        }
        "pm2" => {
            let app_name = target
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::bad_request("PM2 app name is required"))?;
            let pm2_stream = if stream == Some("stderr") { "stderr" } else { "stdout" };
            read_pm2_logs(cfg, app_name, pm2_stream, limit).await?
        }
        "deploy" | "installer" => {
            let path_str = target
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::bad_request("Log file path is required"))?;
            let p = PathBuf::from(path_str);
            let canon_log_dir = std::fs::canonicalize(&cfg.log_dir).unwrap_or_else(|_| cfg.log_dir.clone());
            let canon_target = std::fs::canonicalize(&p).map_err(|_| AppError::not_found("Log file not found"))?;
            if !canon_target.starts_with(&canon_log_dir) {
                return Err(AppError::forbidden("Access denied outside loneCP log directory"));
            }
            tail_file_lines(&canon_target, limit)?
        }
        "panel" => {
            let panel_log = cfg.log_dir.join("lonecp.log");
            if panel_log.exists() {
                tail_file_lines(&panel_log, limit)?
            } else if cfg!(target_os = "linux") {
                let n_str = limit.to_string();
                let out = run_cmd_capture(
                    "journalctl",
                    &["-u", "lonecp", "-n", &n_str, "--no-pager", "-o", "short-iso"],
                    None,
                    &[],
                    10,
                )
                .await?;
                out.stdout.lines().map(|l| l.to_string()).collect()
            } else {
                vec![]
            }
        }
        _ => return Err(AppError::bad_request("Unknown log source")),
    };

    if let Some(q) = search.map(str::trim).filter(|s| !s.is_empty()) {
        let q_lower = q.to_ascii_lowercase();
        raw_lines.retain(|line| line.to_ascii_lowercase().contains(&q_lower));
    }

    Ok(LogResponse {
        source: source.to_string(),
        lines: raw_lines,
    })
}
