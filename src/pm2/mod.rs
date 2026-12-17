use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::{parse_safe_command_tokens, run_cmd_capture};
use crate::validation::{is_port_in_use, validate_pm2_name, validate_port};

#[derive(Debug, Clone, Serialize)]
pub struct Pm2Process {
    pub pm_id: i64,
    pub name: String,
    pub status: String,
    pub cpu: f64,
    pub memory_bytes: u64,
    pub uptime_ms: i64,
    pub restarts: i64,
    pub mode: String,
    pub pid: u32,
    pub cwd: String,
    pub port: Option<u16>,
    pub out_log_path: String,
    pub err_log_path: String,
}

#[derive(Debug, Deserialize)]
pub struct CreatePm2Req {
    pub name: String,
    pub cwd: String,
    pub script: String,
    pub args: Option<String>,
    pub instances: Option<u16>,
    pub port: Option<u16>,
}

pub fn resolve_pm2_bin() -> String {
    for candidate in ["/usr/local/bin/pm2", "/usr/bin/pm2"] {
        if std::path::Path::new(candidate).exists() {
            return candidate.to_string();
        }
    }
    "pm2".to_string()
}

pub async fn list_pm2_processes(_cfg: &AppConfig) -> AppResult<Vec<Pm2Process>> {
    let pm2 = resolve_pm2_bin();
    let out = run_cmd_capture(&pm2, &["jlist"], None, &[], 10).await;
    let Ok(res) = out else {
        return Ok(vec![]);
    };
    if res.code != 0 || res.stdout.trim().is_empty() {
        return Ok(vec![]);
    }

    let json: serde_json::Value = serde_json::from_str(res.stdout.trim())
        .map_err(|_| AppError::internal("Failed to parse pm2 jlist output"))?;
    let Some(arr) = json.as_array() else {
        return Ok(vec![]);
    };

    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut list = Vec::with_capacity(arr.len());
    for item in arr {
        let pm2_env = &item["pm2_env"];
        let monit = &item["monit"];
        let pm_uptime = pm2_env["pm_uptime"].as_i64().unwrap_or(now_ms);
        let status = pm2_env["status"].as_str().unwrap_or("unknown").to_string();
        let uptime_ms = if status == "online" {
            (now_ms - pm_uptime).max(0)
        } else {
            0
        };
        let port = pm2_env["env"]["PORT"]
            .as_str()
            .and_then(|s| s.parse::<u16>().ok())
            .or_else(|| pm2_env["env"]["PORT"].as_u64().map(|n| n as u16));

        list.push(Pm2Process {
            pm_id: item["pm_id"].as_i64().unwrap_or(0),
            name: item["name"].as_str().unwrap_or("unknown").to_string(),
            status,
            cpu: monit["cpu"].as_f64().unwrap_or(0.0),
            memory_bytes: monit["memory"].as_u64().unwrap_or(0),
            uptime_ms,
            restarts: pm2_env["restart_time"].as_i64().unwrap_or(0),
            mode: pm2_env["exec_mode"]
                .as_str()
                .unwrap_or("fork")
                .trim_end_matches("_mode")
                .to_string(),
            pid: item["pid"].as_u64().unwrap_or(0) as u32,
            cwd: pm2_env["pm_cwd"].as_str().unwrap_or("").to_string(),
            port,
            out_log_path: pm2_env["pm_out_log_path"].as_str().unwrap_or("").to_string(),
            err_log_path: pm2_env["pm_err_log_path"].as_str().unwrap_or("").to_string(),
        });
    }
    Ok(list)
}

pub async fn create_pm2_process(cfg: &AppConfig, req: &CreatePm2Req) -> AppResult<String> {
    let name = validate_pm2_name(&req.name)?;
    if let Some(port) = req.port {
        validate_port(port)?;
        if is_port_in_use(port) {
            return Err(AppError::conflict(format!(
                "Port {port} is already in use by another running service"
            )));
        }
    }

    let script_tokens = parse_safe_command_tokens(&req.script)?;
    let cwd_path = PathBuf::from(req.cwd.trim());
    if !cwd_path.exists() {
        return Err(AppError::bad_request("Working directory does not exist"));
    }

    let _ = cfg;
    let pm2 = resolve_pm2_bin();
    let mut args = vec![
        "start".to_string(),
        script_tokens[0].clone(),
        "--name".to_string(),
        name.clone(),
        "--time".to_string(),
    ];
    if let Some(inst) = req.instances.filter(|&i| i > 1) {
        args.push("-i".to_string());
        args.push(inst.to_string());
    }
    if script_tokens.len() > 1 || req.args.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false) {
        args.push("--".to_string());
        args.extend(script_tokens[1..].iter().cloned());
        if let Some(extra) = req.args.as_deref().filter(|s| !s.trim().is_empty()) {
            args.extend(parse_safe_command_tokens(extra)?);
        }
    }

    let mut envs: Vec<(&str, &str)> = Vec::new();
    let port_str = req.port.map(|p| p.to_string());
    if let Some(ref ps) = port_str {
        envs.push(("PORT", ps.as_str()));
    }

    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let res = run_cmd_capture(&pm2, &arg_refs, Some(&cwd_path), &envs, 30).await?;
    if res.code != 0 {
        return Err(AppError::internal(format!("PM2 start failed: {}", res.stderr.trim())));
    }
    let _ = run_cmd_capture(&pm2, &["save"], None, &[], 10).await;
    Ok(format!("Started PM2 process '{name}'"))
}

pub async fn control_pm2(_cfg: &AppConfig, name: &str, action: &str) -> AppResult<String> {
    if action == "save" {
        let pm2 = resolve_pm2_bin();
        let res = run_cmd_capture(&pm2, &["save"], None, &[], 10).await?;
        if res.code != 0 {
            return Err(AppError::internal(format!("pm2 save failed: {}", res.stderr)));
        }
        return Ok("PM2 process list saved".to_string());
    }

    let clean_name = validate_pm2_name(name)?;
    if !matches!(action, "start" | "stop" | "restart" | "reload" | "delete" | "flush") {
        return Err(AppError::bad_request("Unsupported PM2 action"));
    }

    let pm2 = resolve_pm2_bin();
    let res = run_cmd_capture(&pm2, &[action, &clean_name], None, &[], 20).await?;
    if res.code != 0 {
        return Err(AppError::internal(format!(
            "pm2 {action} {clean_name} failed: {}",
            res.stderr.trim()
        )));
    }
    Ok(format!("PM2 {action} executed for '{clean_name}'"))
}

pub async fn read_pm2_logs(cfg: &AppConfig, name: &str, stream: &str, lines: usize) -> AppResult<Vec<String>> {
    let clean_name = validate_pm2_name(name)?;
    let is_err = stream == "stderr";
    let limit = lines.clamp(10, 1000);

    let procs = list_pm2_processes(cfg).await?;
    let proc = procs
        .into_iter()
        .find(|p| p.name == clean_name)
        .ok_or_else(|| AppError::not_found("PM2 process not found"))?;

    let path = if is_err {
        proc.err_log_path
    } else {
        proc.out_log_path
    };
    if path.is_empty() || !std::path::Path::new(&path).exists() {
        return Ok(vec![]);
    }

    Ok(crate::logs::tail_file_lines(std::path::Path::new(&path), limit)?)
}
