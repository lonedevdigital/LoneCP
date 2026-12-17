use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::{parse_safe_command_tokens, run_cmd_capture};
use crate::store::Store;
use crate::validation::{is_port_in_use, validate_pm2_name, validate_pm2_section, validate_port};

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
    pub section: String,
    pub section_custom: bool,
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
    pub section: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SetPm2SectionReq {
    pub section: String,
}

pub fn resolve_pm2_bin() -> String {
    for candidate in ["/usr/local/bin/pm2", "/usr/bin/pm2"] {
        if std::path::Path::new(candidate).exists() {
            return candidate.to_string();
        }
    }
    "pm2".to_string()
}

fn extract_group_prefix(name: &str) -> Option<&str> {
    let idx = name.find(['-', '_'])?;
    let prefix = &name[..idx];
    let rest = &name[idx + 1..];
    if prefix.len() >= 2 && !rest.is_empty() {
        Some(prefix)
    } else {
        None
    }
}

fn assign_sections(
    procs: &mut [Pm2Process],
    namespaces: &[String],
    custom_sections: &HashMap<String, String>,
) {
    let mut prefix_counts: HashMap<String, usize> = HashMap::new();
    for p in procs.iter() {
        if custom_sections.contains_key(&p.name) {
            continue;
        }
        if let Some(prefix) = extract_group_prefix(&p.name) {
            *prefix_counts
                .entry(prefix.to_ascii_lowercase())
                .or_insert(0) += 1;
        }
    }

    for (p, ns) in procs.iter_mut().zip(namespaces.iter()) {
        if let Some(custom) = custom_sections.get(&p.name).filter(|s| !s.trim().is_empty()) {
            p.section = custom.clone();
            p.section_custom = true;
            continue;
        }
        p.section_custom = false;
        if let Some(prefix) = extract_group_prefix(&p.name) {
            if prefix_counts
                .get(&prefix.to_ascii_lowercase())
                .copied()
                .unwrap_or(0)
                >= 2
            {
                p.section = prefix.to_string();
                continue;
            }
        }
        if !ns.trim().is_empty() && ns != "default" {
            p.section = ns.trim().to_string();
        } else {
            p.section = "General".to_string();
        }
    }
}

async fn list_pm2_raw() -> AppResult<(Vec<Pm2Process>, Vec<String>)> {
    let pm2 = resolve_pm2_bin();
    let out = run_cmd_capture(&pm2, &["jlist"], None, &[], 10).await;
    let Ok(res) = out else {
        return Ok((vec![], vec![]));
    };
    if res.code != 0 || res.stdout.trim().is_empty() {
        return Ok((vec![], vec![]));
    }

    let json: serde_json::Value = serde_json::from_str(res.stdout.trim())
        .map_err(|_| AppError::internal("Failed to parse pm2 jlist output"))?;
    let Some(arr) = json.as_array() else {
        return Ok((vec![], vec![]));
    };

    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut list = Vec::with_capacity(arr.len());
    let mut namespaces = Vec::with_capacity(arr.len());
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
        let namespace = pm2_env["namespace"]
            .as_str()
            .unwrap_or("default")
            .to_string();
        namespaces.push(namespace);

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
            section: "General".to_string(),
            section_custom: false,
            out_log_path: pm2_env["pm_out_log_path"].as_str().unwrap_or("").to_string(),
            err_log_path: pm2_env["pm_err_log_path"].as_str().unwrap_or("").to_string(),
        });
    }
    Ok((list, namespaces))
}

pub async fn list_pm2_processes(_cfg: &AppConfig, store: &Store) -> AppResult<Vec<Pm2Process>> {
    let (mut list, namespaces) = list_pm2_raw().await?;
    let custom_sections = store.get_pm2_sections()?;
    assign_sections(&mut list, &namespaces, &custom_sections);
    Ok(list)
}

pub async fn create_pm2_process(cfg: &AppConfig, store: &Store, req: &CreatePm2Req) -> AppResult<String> {
    let name = validate_pm2_name(&req.name)?;
    let section = match req.section.as_deref() {
        Some(s) => validate_pm2_section(s)?,
        None => String::new(),
    };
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
    if !section.is_empty() {
        store.set_pm2_section(&name, &section)?;
    }
    let _ = run_cmd_capture(&pm2, &["save"], None, &[], 10).await;
    Ok(format!("Started PM2 process '{name}'"))
}

pub async fn control_pm2(_cfg: &AppConfig, store: &Store, name: &str, action: &str) -> AppResult<String> {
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
    if action == "delete" {
        let _ = store.delete_pm2_section(&clean_name);
    }
    Ok(format!("PM2 {action} executed for '{clean_name}'"))
}

pub fn assign_pm2_section(store: &Store, name: &str, section: &str) -> AppResult<String> {
    let clean_name = validate_pm2_name(name)?;
    let clean_section = validate_pm2_section(section)?;
    store.set_pm2_section(&clean_name, &clean_section)?;
    if clean_section.is_empty() {
        Ok(format!("Reset section for '{clean_name}' to automatic"))
    } else {
        Ok(format!("Assigned '{clean_name}' to section '{clean_section}'"))
    }
}

pub async fn control_pm2_section(
    cfg: &AppConfig,
    store: &Store,
    section: &str,
    action: &str,
) -> AppResult<String> {
    let clean_section = validate_pm2_section(section)?;
    if clean_section.is_empty() {
        return Err(AppError::bad_request("Section name is required"));
    }
    if !matches!(action, "start" | "stop" | "restart" | "reload" | "flush") {
        return Err(AppError::bad_request("Unsupported section batch action"));
    }

    let procs = list_pm2_processes(cfg, store).await?;
    let targets: Vec<String> = procs
        .into_iter()
        .filter(|p| p.section.eq_ignore_ascii_case(&clean_section))
        .map(|p| p.name)
        .collect();
    if targets.is_empty() {
        return Err(AppError::not_found(format!(
            "No PM2 processes found in section '{clean_section}'"
        )));
    }

    let pm2 = resolve_pm2_bin();
    let count = targets.len();
    for app_name in targets {
        let res = run_cmd_capture(&pm2, &[action, &app_name], None, &[], 20).await?;
        if res.code != 0 {
            return Err(AppError::internal(format!(
                "pm2 {action} {app_name} failed: {}",
                res.stderr.trim()
            )));
        }
    }
    Ok(format!(
        "Executed '{action}' on {count} process(es) in section '{clean_section}'"
    ))
}

pub async fn read_pm2_logs(_cfg: &AppConfig, name: &str, stream: &str, lines: usize) -> AppResult<Vec<String>> {
    let clean_name = validate_pm2_name(name)?;
    let is_err = stream == "stderr";
    let limit = lines.clamp(10, 1000);

    let (procs, _) = list_pm2_raw().await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_proc(name: &str) -> Pm2Process {
        Pm2Process {
            pm_id: 0,
            name: name.to_string(),
            status: "online".to_string(),
            cpu: 0.0,
            memory_bytes: 0,
            uptime_ms: 0,
            restarts: 0,
            mode: "fork".to_string(),
            pid: 1,
            cwd: String::new(),
            port: None,
            section: String::new(),
            section_custom: false,
            out_log_path: String::new(),
            err_log_path: String::new(),
        }
    }

    #[test]
    fn groups_by_shared_prefix_and_respects_custom_override() {
        let mut procs = vec![
            stub_proc("Ainz-API"),
            stub_proc("Ainz-Admin"),
            stub_proc("Roseveil-Reader"),
            stub_proc("Roseveil-Api"),
            stub_proc("solo-worker"),
        ];
        let namespaces = vec!["default".to_string(); procs.len()];
        let mut custom = HashMap::new();
        custom.insert("solo-worker".to_string(), "Background".to_string());

        assign_sections(&mut procs, &namespaces, &custom);

        assert_eq!(procs[0].section, "Ainz");
        assert!(!procs[0].section_custom);
        assert_eq!(procs[1].section, "Ainz");
        assert_eq!(procs[2].section, "Roseveil");
        assert_eq!(procs[3].section, "Roseveil");
        assert_eq!(procs[4].section, "Background");
        assert!(procs[4].section_custom);
    }
}
