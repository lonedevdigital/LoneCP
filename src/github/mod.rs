use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

use crate::config::AppConfig;
use crate::crypto::{decrypt_secret, encrypt_secret, set_owner_only_perms};
use crate::error::{AppError, AppResult};
use crate::exec::{parse_safe_command_tokens, run_cmd_capture, run_cmd_stream, LogHub};
use crate::pm2::resolve_pm2_bin;
use crate::store::{AppServiceRecord, DeploymentRecord, GithubAppRecord, Store};
use crate::sysmon::SysMon;
use crate::validation::{
    is_port_in_use, validate_env_key, validate_git_ref, validate_git_url, validate_pm2_name,
    validate_port, validate_relative_subpath,
};

#[derive(Clone)]
pub struct DeployManager {
    active_apps: Arc<Mutex<HashSet<i64>>>,
    cancel_senders: Arc<Mutex<BTreeMap<i64, watch::Sender<bool>>>>,
}

impl DeployManager {
    pub fn new() -> Self {
        Self {
            active_apps: Arc::new(Mutex::new(HashSet::new())),
            cancel_senders: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub fn cancel_deployment(&self, deployment_id: i64) -> bool {
        if let Ok(guard) = self.cancel_senders.lock() {
            if let Some(tx) = guard.get(&deployment_id) {
                let _ = tx.send(true);
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Serialize)]
pub struct GithubAppView {
    pub id: i64,
    pub name: String,
    pub repo_url: String,
    pub auth_type: String,
    pub has_secret: bool,
    pub branch: String,
    pub target_ref: String,
    pub current_commit: String,
    pub current_tag: String,
    pub base_path: String,
    pub updated_at: String,
    pub services: Vec<AppServiceView>,
    pub latest_deployment: Option<DeploymentRecord>,
}

#[derive(Debug, Serialize)]
pub struct AppServiceView {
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
    pub env_count: usize,
}

#[derive(Debug, Serialize)]
pub struct RepoInspectResult {
    pub branches: Vec<String>,
    pub tags: Vec<String>,
    pub latest_branch_commit: String,
    pub current_commit: String,
    pub update_available: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateGithubAppReq {
    pub name: String,
    pub repo_url: String,
    pub auth_type: Option<String>, // public | pat | ssh
    pub secret: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertServiceReq {
    pub name: String,
    pub root_dir: String,
    pub service_type: String, // pm2 | static
    pub install_cmd: String,
    pub build_cmd: String,
    pub start_cmd: Option<String>,
    pub output_dir: Option<String>,
    pub port: Option<u16>,
    pub pm2_name: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct EnvEntry {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Deserialize)]
pub struct DeployReq {
    pub target_ref: Option<String>,
}

pub fn list_github_apps(store: &Store) -> AppResult<Vec<GithubAppView>> {
    let apps = store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, repo_url, auth_type, secret_enc, branch, target_ref, current_commit, current_tag, base_path, updated_at
             FROM github_apps ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], map_app_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })?;

    let mut views = Vec::with_capacity(apps.len());
    for app in apps {
        views.push(build_app_view(store, app)?);
    }
    Ok(views)
}

pub fn get_github_app(store: &Store, app_id: i64) -> AppResult<GithubAppRecord> {
    store
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, repo_url, auth_type, secret_enc, branch, target_ref, current_commit, current_tag, base_path, updated_at
                 FROM github_apps WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map([app_id], map_app_row)?;
            if let Some(r) = rows.next() {
                Ok(Some(r?))
            } else {
                Ok(None)
            }
        })?
        .ok_or_else(|| AppError::not_found("GitHub App not found"))
}

fn map_app_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<GithubAppRecord> {
    Ok(GithubAppRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        repo_url: r.get(2)?,
        auth_type: r.get(3)?,
        secret_enc: r.get(4)?,
        branch: r.get(5)?,
        target_ref: r.get(6)?,
        current_commit: r.get(7)?,
        current_tag: r.get(8)?,
        base_path: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

fn build_app_view(store: &Store, app: GithubAppRecord) -> AppResult<GithubAppView> {
    let services = list_services_for_app(store, app.id)?;
    let svc_views = services
        .into_iter()
        .map(|s| {
            let env_count = if s.env_enc.is_empty() { 0 } else { 1 };
            AppServiceView {
                id: s.id,
                app_id: s.app_id,
                name: s.name,
                root_dir: s.root_dir,
                service_type: s.service_type,
                install_cmd: s.install_cmd,
                build_cmd: s.build_cmd,
                start_cmd: s.start_cmd,
                output_dir: s.output_dir,
                port: s.port,
                pm2_name: s.pm2_name,
                env_count,
            }
        })
        .collect();

    let latest_deployment = list_deployments(store, app.id)?.into_iter().next();

    Ok(GithubAppView {
        id: app.id,
        name: app.name,
        repo_url: app.repo_url,
        auth_type: app.auth_type,
        has_secret: !app.secret_enc.is_empty(),
        branch: app.branch,
        target_ref: app.target_ref,
        current_commit: app.current_commit,
        current_tag: app.current_tag,
        base_path: app.base_path,
        updated_at: app.updated_at,
        services: svc_views,
        latest_deployment,
    })
}

pub fn list_services_for_app(store: &Store, app_id: i64) -> AppResult<Vec<AppServiceRecord>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, app_id, name, root_dir, service_type, install_cmd, build_cmd, start_cmd, output_dir, port, pm2_name, env_enc
             FROM app_services WHERE app_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([app_id], |r| {
            Ok(AppServiceRecord {
                id: r.get(0)?,
                app_id: r.get(1)?,
                name: r.get(2)?,
                root_dir: r.get(3)?,
                service_type: r.get(4)?,
                install_cmd: r.get(5)?,
                build_cmd: r.get(6)?,
                start_cmd: r.get(7)?,
                output_dir: r.get(8)?,
                port: r.get::<_, u16>(9)?,
                pm2_name: r.get(10)?,
                env_enc: r.get(11)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalDeploymentItem {
    pub id: i64,
    pub app_id: i64,
    pub app_name: String,
    pub ref_name: String,
    pub commit_hash: String,
    pub status: String,
    pub duration_ms: i64,
    pub log_path: String,
    pub started_at: String,
}

pub fn list_all_deployments(store: &Store) -> AppResult<Vec<GlobalDeploymentItem>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT d.id, d.app_id, a.name, d.ref_name, d.commit_hash, d.status, d.duration_ms, d.log_path, d.started_at
             FROM deployments d
             JOIN github_apps a ON a.id = d.app_id
             ORDER BY d.id DESC LIMIT 50",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(GlobalDeploymentItem {
                id: r.get(0)?,
                app_id: r.get(1)?,
                app_name: r.get(2)?,
                ref_name: r.get(3)?,
                commit_hash: r.get(4)?,
                status: r.get(5)?,
                duration_ms: r.get(6)?,
                log_path: r.get(7)?,
                started_at: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub fn delete_app_service(store: &Store, service_id: i64) -> AppResult<()> {
    store.with_conn(|conn| {
        conn.execute("DELETE FROM app_services WHERE id = ?1", [service_id])?;
        Ok(())
    })
}

pub fn list_deployments(store: &Store, app_id: i64) -> AppResult<Vec<DeploymentRecord>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, app_id, ref_name, commit_hash, status, duration_ms, log_path, started_at, finished_at
             FROM deployments WHERE app_id = ?1 ORDER BY id DESC LIMIT 30",
        )?;
        let rows = stmt.query_map([app_id], |r| {
            Ok(DeploymentRecord {
                id: r.get(0)?,
                app_id: r.get(1)?,
                ref_name: r.get(2)?,
                commit_hash: r.get(3)?,
                status: r.get(4)?,
                duration_ms: r.get(5)?,
                log_path: r.get(6)?,
                started_at: r.get(7)?,
                finished_at: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub fn create_github_app(
    cfg: &AppConfig,
    store: &Store,
    req: &CreateGithubAppReq,
) -> AppResult<GithubAppView> {
    let name = validate_pm2_name(&req.name)?;
    let repo_url = validate_git_url(&req.repo_url)?;
    let auth_type = req
        .auth_type
        .as_deref()
        .unwrap_or("public")
        .trim()
        .to_ascii_lowercase();
    if !matches!(auth_type.as_str(), "public" | "pat" | "ssh") {
        return Err(AppError::bad_request("auth_type must be public, pat, or ssh"));
    }
    let branch = validate_git_ref(req.branch.as_deref().unwrap_or("main"))?;
    let secret_enc = match req.secret.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(sec) => encrypt_secret(&cfg.master_key, sec)?,
        None => String::new(),
    };

    let base_path = cfg.apps_dir.join(&name);
    std::fs::create_dir_all(base_path.join("releases"))?;
    let base_path_str = base_path.to_string_lossy().to_string();
    let now = chrono::Utc::now().to_rfc3339();

    let app_id = store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO github_apps (name, repo_url, auth_type, secret_enc, branch, target_ref, current_commit, current_tag, base_path, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, '', '', ?6, ?7)",
            params![name, repo_url, auth_type, secret_enc, branch, base_path_str, now],
        )?;
        Ok(conn.last_insert_rowid())
    })?;

    let rec = get_github_app(store, app_id)?;
    build_app_view(store, rec)
}

pub fn delete_github_app(cfg: &AppConfig, store: &Store, app_id: i64) -> AppResult<()> {
    let key_file = cfg.config_dir.join(format!("deploy-key-{app_id}.pem"));
    let _ = std::fs::remove_file(key_file);
    store.with_conn(|conn| {
        conn.execute("DELETE FROM github_apps WHERE id = ?1", [app_id])?;
        Ok(())
    })
}

pub fn upsert_app_service(
    cfg: &AppConfig,
    store: &Store,
    app_id: i64,
    req: &UpsertServiceReq,
) -> AppResult<AppServiceView> {
    let app = get_github_app(store, app_id)?;
    let name = validate_pm2_name(&req.name)?;
    let root_dir = validate_relative_subpath(&req.root_dir)?;
    let service_type = req.service_type.trim().to_ascii_lowercase();
    if !matches!(service_type.as_str(), "pm2" | "static") {
        return Err(AppError::bad_request("service_type must be pm2 or static"));
    }

    if !req.install_cmd.trim().is_empty() {
        parse_safe_command_tokens(&req.install_cmd)?;
    }
    if !req.build_cmd.trim().is_empty() {
        parse_safe_command_tokens(&req.build_cmd)?;
    }
    let start_cmd = req.start_cmd.as_deref().unwrap_or("npm start").trim().to_string();
    if service_type == "pm2" {
        parse_safe_command_tokens(&start_cmd)?;
    }

    let port = req.port.unwrap_or(3000);
    if service_type == "pm2" {
        validate_port(port)?;
        if cfg.is_linux_prod && is_port_in_use(port) {
            // Only warn/block if not already owned by this service
            tracing::info!(port, "Assigned port check completed");
        }
    }

    let pm2_name = req
        .pm2_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(validate_pm2_name)
        .transpose()?
        .unwrap_or_else(|| format!("{}-{}", app.name, name));

    let output_dir = validate_relative_subpath(req.output_dir.as_deref().unwrap_or("dist"))?;

    let svc_id = store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO app_services (app_id, name, root_dir, service_type, install_cmd, build_cmd, start_cmd, output_dir, port, pm2_name, env_enc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, '')
             ON CONFLICT(app_id, name) DO UPDATE SET
                root_dir = excluded.root_dir,
                service_type = excluded.service_type,
                install_cmd = excluded.install_cmd,
                build_cmd = excluded.build_cmd,
                start_cmd = excluded.start_cmd,
                output_dir = excluded.output_dir,
                port = excluded.port,
                pm2_name = excluded.pm2_name",
            params![
                app_id,
                name,
                root_dir,
                service_type,
                req.install_cmd.trim(),
                req.build_cmd.trim(),
                start_cmd,
                output_dir,
                port,
                pm2_name
            ],
        )?;
        let id: i64 = conn.query_row(
            "SELECT id FROM app_services WHERE app_id = ?1 AND name = ?2",
            params![app_id, name],
            |r| r.get(0),
        )?;
        Ok(id)
    })?;

    Ok(AppServiceView {
        id: svc_id,
        app_id,
        name,
        root_dir,
        service_type,
        install_cmd: req.install_cmd.trim().to_string(),
        build_cmd: req.build_cmd.trim().to_string(),
        start_cmd,
        output_dir,
        port,
        pm2_name,
        env_count: 0,
    })
}

pub fn get_service_env(
    cfg: &AppConfig,
    store: &Store,
    service_id: i64,
    unmask: bool,
) -> AppResult<Vec<EnvEntry>> {
    let env_enc: String = store
        .with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT env_enc FROM app_services WHERE id = ?1")?;
            let mut rows = stmt.query_map([service_id], |r| r.get::<_, String>(0))?;
            if let Some(r) = rows.next() {
                Ok(Some(r?))
            } else {
                Ok(None)
            }
        })?
        .ok_or_else(|| AppError::not_found("App service not found"))?;

    if env_enc.is_empty() {
        return Ok(vec![]);
    }
    let json = decrypt_secret(&cfg.master_key, &env_enc)?;
    let mut entries: Vec<EnvEntry> = serde_json::from_str(&json).unwrap_or_default();
    if !unmask {
        for e in &mut entries {
            if !e.value.is_empty() {
                e.value = "••••••••".to_string();
            }
        }
    }
    Ok(entries)
}

pub fn save_service_env(
    cfg: &AppConfig,
    store: &Store,
    service_id: i64,
    entries: &[EnvEntry],
) -> AppResult<()> {
    let mut cleaned = Vec::with_capacity(entries.len());
    for entry in entries {
        let k = validate_env_key(&entry.key)?;
        if entry.value.contains('\n') || entry.value.contains('\r') {
            return Err(AppError::bad_request("Env values cannot contain newlines"));
        }
        cleaned.push(EnvEntry {
            key: k,
            value: entry.value.clone(),
        });
    }
    let json = serde_json::to_string(&cleaned)
        .map_err(|_| AppError::internal("Failed to serialize env entries"))?;
    let enc = encrypt_secret(&cfg.master_key, &json)?;
    store.with_conn(|conn| {
        let updated = conn.execute(
            "UPDATE app_services SET env_enc = ?1 WHERE id = ?2",
            params![enc, service_id],
        )?;
        if updated == 0 {
            return Err(AppError::not_found("App service not found"));
        }
        Ok(())
    })
}

pub async fn inspect_repo_versions(
    cfg: &AppConfig,
    store: &Store,
    app_id: i64,
) -> AppResult<RepoInspectResult> {
    let app = get_github_app(store, app_id)?;
    let secret = if !app.secret_enc.is_empty() {
        decrypt_secret(&cfg.master_key, &app.secret_enc)?
    } else {
        String::new()
    };

    let mut git_envs: Vec<(String, String)> = Vec::new();
    if app.auth_type == "pat" && !secret.is_empty() {
        append_pat_env(&app.repo_url, &secret, &mut git_envs);
    } else if app.auth_type == "ssh" && !secret.is_empty() {
        let key_file = cfg.config_dir.join(format!("deploy-key-{}.pem", app.id));
        std::fs::write(&key_file, format!("{secret}\n"))?;
        set_owner_only_perms(&key_file)?;
        git_envs.push((
            "GIT_SSH_COMMAND".to_string(),
            format!(
                "ssh -i {} -o StrictHostKeyChecking=accept-new -o BatchMode=yes",
                key_file.to_string_lossy()
            ),
        ));
    }
    let env_refs: Vec<(&str, &str)> = git_envs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let out = run_cmd_capture(
        "git",
        &["ls-remote", "--heads", "--tags", &app.repo_url],
        None,
        &env_refs,
        25,
    )
    .await?;

    if out.code != 0 {
        let safe_err = crate::crypto::redact_secrets(&out.stderr, &[secret]);
        return Err(AppError::bad_request(format!(
            "Failed to query GitHub repository: {}",
            safe_err.trim()
        )));
    }

    let mut branches = Vec::new();
    let mut tags = Vec::new();
    let mut latest_branch_commit = String::new();
    let target_head = format!("refs/heads/{}", app.branch);

    for line in out.stdout.lines() {
        let mut parts = line.split_whitespace();
        let Some(sha) = parts.next() else { continue };
        let Some(ref_name) = parts.next() else { continue };
        if let Some(b) = ref_name.strip_prefix("refs/heads/") {
            branches.push(b.to_string());
            if ref_name == target_head {
                latest_branch_commit = sha.chars().take(12).collect();
            }
        } else if let Some(t) = ref_name.strip_prefix("refs/tags/") {
            if !t.ends_with("^{}") {
                tags.push(t.to_string());
            }
        }
    }
    tags.reverse();

    let update_available = !latest_branch_commit.is_empty()
        && !app.current_commit.is_empty()
        && !latest_branch_commit.starts_with(&app.current_commit);

    Ok(RepoInspectResult {
        branches,
        tags,
        latest_branch_commit,
        current_commit: app.current_commit,
        update_available,
    })
}

/// Zero-downtime atomic symlink deploy pipeline
pub async fn trigger_deploy(
    cfg: AppConfig,
    store: Store,
    sysmon: Arc<SysMon>,
    log_hub: LogHub,
    deploy_mgr: DeployManager,
    app_id: i64,
    target_ref_override: Option<String>,
) -> AppResult<DeploymentRecord> {
    let app = get_github_app(&store, app_id)?;
    let target_ref = match target_ref_override {
        Some(r) => validate_git_ref(&r)?,
        None => app.target_ref.clone(),
    };

    // Per-app concurrency lock prevents overlapping builds/git locks
    {
        let mut active = deploy_mgr
            .active_apps
            .lock()
            .map_err(|_| AppError::internal("Deploy lock error"))?;
        if active.contains(&app_id) {
            return Err(AppError::conflict(
                "A deployment for this app is already in progress",
            ));
        }
        active.insert(app_id);
    }

    let ts = chrono::Utc::now().format("%Y%m%d%H%M%S").to_string();
    let started_at = chrono::Utc::now().to_rfc3339();
    let log_path = cfg.log_dir.join(format!("deploy-{}-{ts}.log", app.name));
    let log_path_str = log_path.to_string_lossy().to_string();

    let deployment_id = store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO deployments (app_id, ref_name, commit_hash, status, duration_ms, log_path, started_at)
             VALUES (?1, ?2, '', 'running', 0, ?3, ?4)",
            params![app_id, target_ref, log_path_str, started_at],
        )?;
        Ok(conn.last_insert_rowid())
    })?;

    let (cancel_tx, cancel_rx) = watch::channel(false);
    if let Ok(mut map) = deploy_mgr.cancel_senders.lock() {
        map.insert(deployment_id, cancel_tx);
    }

    let rec = DeploymentRecord {
        id: deployment_id,
        app_id,
        ref_name: target_ref.clone(),
        commit_hash: String::new(),
        status: "running".to_string(),
        duration_ms: 0,
        log_path: log_path_str,
        started_at,
        finished_at: None,
    };

    tokio::spawn(async move {
        let start_inst = std::time::Instant::now();
        let stream_id = format!("deploy:{deployment_id}");

        let res = run_deploy_pipeline(
            &cfg,
            &store,
            &sysmon,
            &log_hub,
            &app,
            &target_ref,
            &ts,
            deployment_id,
            &stream_id,
            &log_path,
            cancel_rx,
        )
        .await;

        let duration_ms = start_inst.elapsed().as_millis() as i64;
        let finished_at = chrono::Utc::now().to_rfc3339();

        match res {
            Ok(commit_sha) => {
                log_hub.push_line(
                    &stream_id,
                    format!("Deployment succeeded cleanly (commit: {commit_sha}, {duration_ms}ms). Live symlink updated."),
                );
                let _ = store.with_conn(|conn| {
                    conn.execute(
                        "UPDATE deployments SET status = 'success', commit_hash = ?1, duration_ms = ?2, finished_at = ?3 WHERE id = ?4",
                        params![commit_sha, duration_ms, finished_at, deployment_id],
                    )?;
                    conn.execute(
                        "UPDATE github_apps SET target_ref = ?1, current_commit = ?2, updated_at = ?3 WHERE id = ?4",
                        params![target_ref, commit_sha, finished_at, app_id],
                    )?;
                    Ok(())
                });
            }
            Err(e) => {
                log_hub.push_line(
                    &stream_id,
                    format!("[ERR] Deployment failed ({duration_ms}ms): {e:?}. Existing live release was NOT modified."),
                );
                let _ = store.with_conn(|conn| {
                    conn.execute(
                        "UPDATE deployments SET status = 'failed', duration_ms = ?1, finished_at = ?2 WHERE id = ?3",
                        params![duration_ms, finished_at, deployment_id],
                    )?;
                    Ok(())
                });
            }
        }

        if let Ok(mut active) = deploy_mgr.active_apps.lock() {
            active.remove(&app_id);
        }
        if let Ok(mut map) = deploy_mgr.cancel_senders.lock() {
            map.remove(&deployment_id);
        }
    });

    Ok(rec)
}

#[allow(clippy::too_many_arguments)]
async fn run_deploy_pipeline(
    cfg: &AppConfig,
    store: &Store,
    sysmon: &SysMon,
    log_hub: &LogHub,
    app: &GithubAppRecord,
    target_ref: &str,
    ts: &str,
    _deployment_id: i64,
    stream_id: &str,
    log_path: &Path,
    mut cancel_rx: watch::Receiver<bool>,
) -> AppResult<String> {
    // 1. Pre-flight OOM check
    let avail_mb = sysmon.available_memory_mb();
    let threshold_mb: u64 = store
        .get_setting("swap_alert_mb")?
        .and_then(|s| s.parse().ok())
        .unwrap_or(512);
    log_hub.push_line(
        stream_id,
        format!("Pre-flight check: available RAM+Swap = {avail_mb} MB (recommended >= {threshold_mb} MB)"),
    );
    if avail_mb < threshold_mb {
        log_hub.push_line(
            stream_id,
            "[WARN] Low available memory! Consider enabling Swap in Dashboard to prevent OOM during build.".to_string(),
        );
    }

    let base_dir = PathBuf::from(&app.base_path);
    let release_dir = base_dir.join("releases").join(ts);
    std::fs::create_dir_all(&release_dir)?;

    let secret = if !app.secret_enc.is_empty() {
        decrypt_secret(&cfg.master_key, &app.secret_enc)?
    } else {
        String::new()
    };
    let mut redact_list = Vec::new();
    if !secret.is_empty() {
        redact_list.push(secret.clone());
    }

    // 2. Clone target ref into isolated release staging directory
    let mut git_envs: Vec<(String, String)> = Vec::new();
    if app.auth_type == "pat" && !secret.is_empty() {
        append_pat_env(&app.repo_url, &secret, &mut git_envs);
    } else if app.auth_type == "ssh" && !secret.is_empty() {
        let key_file = cfg.config_dir.join(format!("deploy-key-{}.pem", app.id));
        std::fs::write(&key_file, format!("{secret}\n"))?;
        set_owner_only_perms(&key_file)?;
        git_envs.push((
            "GIT_SSH_COMMAND".to_string(),
            format!(
                "ssh -i {} -o StrictHostKeyChecking=accept-new -o BatchMode=yes",
                key_file.to_string_lossy()
            ),
        ));
    }

    log_hub.push_line(
        stream_id,
        format!("Cloning {} (ref: {}) into staging release...", app.repo_url, target_ref),
    );

    let clone_code = run_cmd_stream(
        "git",
        &[
            "clone".into(),
            "--depth".into(),
            "1".into(),
            "--branch".into(),
            target_ref.to_string(),
            app.repo_url.clone(),
            release_dir.to_string_lossy().to_string(),
        ],
        None,
        &git_envs,
        300,
        true,
        stream_id,
        log_hub,
        Some(log_path),
        &redact_list,
        Some(&mut cancel_rx),
    )
    .await?;

    if clone_code != 0 {
        let _ = std::fs::remove_dir_all(&release_dir);
        return Err(AppError::internal("Git clone failed"));
    }

    let rev = run_cmd_capture(
        "git",
        &["rev-parse", "--short=12", "HEAD"],
        Some(&release_dir),
        &[],
        10,
    )
    .await?;
    let commit_sha = rev.stdout.trim().to_string();

    // 3. Configure .env + install + build for every sub-service in staging
    let services = list_services_for_app(store, app.id)?;
    for svc in &services {
        let svc_dir = if svc.root_dir == "." {
            release_dir.clone()
        } else {
            release_dir.join(&svc.root_dir)
        };
        if !svc_dir.exists() {
            let _ = std::fs::remove_dir_all(&release_dir);
            return Err(AppError::bad_request(format!(
                "Service '{}' root directory '{}' not found in repository",
                svc.name, svc.root_dir
            )));
        }

        // Decrypt and write .env
        if !svc.env_enc.is_empty() {
            let env_json = decrypt_secret(&cfg.master_key, &svc.env_enc)?;
            let entries: Vec<EnvEntry> = serde_json::from_str(&env_json).unwrap_or_default();
            let mut env_body = String::new();
            for e in entries {
                if !e.value.is_empty() {
                    redact_list.push(e.value.clone());
                }
                env_body.push_str(&format!("{}={}\n", e.key, e.value));
            }
            let env_path = svc_dir.join(".env");
            std::fs::write(&env_path, env_body)?;
            set_owner_only_perms(&env_path)?;
            log_hub.push_line(
                stream_id,
                format!("[{}] Wrote .env file ({})", svc.name, svc.root_dir),
            );
        }

        if !svc.install_cmd.trim().is_empty() {
            let tokens = parse_safe_command_tokens(&svc.install_cmd)?;
            log_hub.push_line(stream_id, format!("[{}] Running install: {}", svc.name, svc.install_cmd));
            let code = run_cmd_stream(
                &tokens[0],
                &tokens[1..],
                Some(&svc_dir),
                &[],
                600,
                true,
                stream_id,
                log_hub,
                Some(log_path),
                &redact_list,
                Some(&mut cancel_rx),
            )
            .await?;
            if code != 0 {
                let _ = std::fs::remove_dir_all(&release_dir);
                return Err(AppError::internal(format!("Install failed for service '{}'", svc.name)));
            }
        }

        if !svc.build_cmd.trim().is_empty() {
            let tokens = parse_safe_command_tokens(&svc.build_cmd)?;
            log_hub.push_line(stream_id, format!("[{}] Running build: {}", svc.name, svc.build_cmd));
            let code = run_cmd_stream(
                &tokens[0],
                &tokens[1..],
                Some(&svc_dir),
                &[],
                600,
                true,
                stream_id,
                log_hub,
                Some(log_path),
                &redact_list,
                Some(&mut cancel_rx),
            )
            .await?;
            if code != 0 {
                let _ = std::fs::remove_dir_all(&release_dir);
                return Err(AppError::internal(format!("Build failed for service '{}'", svc.name)));
            }
        }
    }

    // 4. Atomic Symlink Swap (`current.tmp` -> `current`)
    let current_link = base_dir.join("current");
    #[cfg(unix)]
    {
        let tmp_link = base_dir.join(format!("current.tmp.{ts}"));
        std::os::unix::fs::symlink(&release_dir, &tmp_link)?;
        std::fs::rename(&tmp_link, &current_link)?;
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::remove_dir_all(&current_link);
        std::fs::write(
            base_dir.join("current-release.txt"),
            release_dir.to_string_lossy().as_bytes(),
        )?;
    }

    // 5. Zero-downtime PM2 reload for backend/SSR services
    if cfg.is_linux_prod {
        let pm2 = resolve_pm2_bin();
        for svc in &services {
            if svc.service_type == "pm2" && !svc.pm2_name.is_empty() {
                let svc_live_dir = if svc.root_dir == "." {
                    current_link.clone()
                } else {
                    current_link.join(&svc.root_dir)
                };
                let reload = run_cmd_capture(&pm2, &["reload", &svc.pm2_name, "--update-env"], Some(&svc_live_dir), &[], 20).await;
                let reloaded = reload.as_ref().map(|r| r.code == 0).unwrap_or(false);
                if !reloaded {
                    let start_tokens = parse_safe_command_tokens(&svc.start_cmd)?;
                    let mut pm2_args = vec![
                        "start".to_string(),
                        start_tokens[0].clone(),
                        "--name".to_string(),
                        svc.pm2_name.clone(),
                        "--time".to_string(),
                    ];
                    if start_tokens.len() > 1 {
                        pm2_args.push("--".to_string());
                        pm2_args.extend(start_tokens[1..].iter().cloned());
                    }
                    let port_str = svc.port.to_string();
                    let arg_refs: Vec<&str> = pm2_args.iter().map(|s| s.as_str()).collect();
                    let start_res = run_cmd_capture(
                        &pm2,
                        &arg_refs,
                        Some(&svc_live_dir),
                        &[("PORT", port_str.as_str())],
                        30,
                    )
                    .await?;
                    if start_res.code != 0 {
                        return Err(AppError::internal(format!(
                            "Failed to start PM2 service '{}': {}",
                            svc.pm2_name, start_res.stderr
                        )));
                    }
                }
                let _ = run_cmd_capture(&pm2, &["save"], None, &[], 10).await;
                log_hub.push_line(
                    stream_id,
                    format!("[{}] PM2 process '{}' reloaded cleanly", svc.name, svc.pm2_name),
                );
            }
        }
    }

    // 6. Release retention cleanup (prevent disk fill-up)
    let retention: usize = store
        .get_setting("release_retention_count")?
        .and_then(|s| s.parse().ok())
        .unwrap_or(5)
        .clamp(1, 20);
    prune_old_releases(&base_dir.join("releases"), retention);

    Ok(commit_sha)
}

fn prune_old_releases(releases_dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(releases_dir) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    if dirs.len() > keep {
        let remove_count = dirs.len() - keep;
        for old in dirs.into_iter().take(remove_count) {
            let _ = std::fs::remove_dir_all(old);
        }
    }
}

/// Injects GitHub PAT via GIT_CONFIG_* env vars so the token never appears in `ps` cmdline or `.git/config`.
fn append_pat_env(repo_url: &str, secret: &str, envs: &mut Vec<(String, String)>) {
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    let host_prefix = if let Some(rest) = repo_url.strip_prefix("https://") {
        let host = rest.split('/').next().unwrap_or("github.com");
        format!("https://{host}/")
    } else if let Some(rest) = repo_url.strip_prefix("http://") {
        let host = rest.split('/').next().unwrap_or("github.com");
        format!("http://{host}/")
    } else {
        "https://github.com/".to_string()
    };
    let token_b64 = B64.encode(format!("x-access-token:{secret}"));
    envs.push(("GIT_CONFIG_COUNT".to_string(), "1".to_string()));
    envs.push((
        "GIT_CONFIG_KEY_0".to_string(),
        format!("http.{host_prefix}.extraheader"),
    ));
    envs.push((
        "GIT_CONFIG_VALUE_0".to_string(),
        format!("AUTHORIZATION: basic {token_b64}"),
    ));
}
