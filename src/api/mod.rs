use axum::{
    body::Body,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, DefaultBodyLimit, Multipart, Path as AxumPath, Query, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::time::{interval, Duration};

use crate::auth::{extract_client_ip, extract_cookie, AuthService, AuthUser, SESSION_COOKIE_NAME};
use crate::config::AppConfig;
use crate::crypto::{
    decrypt_secret, encrypt_secret, generate_totp_secret, totp_otpauth_uri, totp_qr_svg,
    verify_totp_code,
};
use crate::database::{
    backup_database, create_database, create_db_user, delete_backup, delete_database,
    delete_db_user, get_redis_info, list_backups, list_databases, list_db_tables, list_db_users,
    redis_flush_all, resolve_backup_file, restore_database, restore_uploaded_sql,
    BackupRestoreReq, CreateDatabaseReq, CreateDbUserReq,
};
use crate::error::{AppError, AppResult};
use crate::exec::LogHub;
use crate::files::{
    chmod_entry, compress_to_zip, create_directory, delete_entry, extract_archive, list_directory,
    list_project_quick_jumps, read_text_file, rename_entry, resolve_safe_path, write_text_file,
    WriteFileReq,
};
use crate::firewall::{
    add_ufw_rule, create_cron_job, delete_cron_job, delete_ufw_rule, get_firewall_status,
    list_cron_jobs, toggle_cron_job, toggle_ufw, AddFirewallRuleReq, CreateCronReq,
};
use crate::github::{
    create_github_app, delete_app_service, delete_github_app, get_service_env,
    inspect_repo_versions, list_all_deployments, list_deployments, list_github_apps,
    save_service_env, trigger_deploy, upsert_app_service, CreateGithubAppReq, DeployManager,
    DeployReq, EnvEntry, UpsertServiceReq,
};
use crate::installer::{list_installer_jobs, list_software_catalog, InstallActionReq, InstallerQueue};
use crate::logs::query_logs;
use crate::nginx::{
    apply_nginx_config_atomic, bind_panel_domain, delete_domain, get_domain_by_id, issue_ssl_cert,
    list_domains, read_domain_raw_config, unbind_panel_domain, upsert_domain, IssueSslReq,
    UpsertDomainReq,
};
use crate::pm2::{
    assign_pm2_section, control_pm2, control_pm2_section, create_pm2_process, list_pm2_processes,
    read_pm2_logs, CreatePm2Req, SetPm2SectionReq,
};
use crate::self_update::{export_encrypted_config, import_encrypted_config};
use crate::store::Store;
use crate::sysmon::{configure_swapfile, control_service, get_services_status, SysMon};
use crate::terminal::handle_terminal_ws;

#[derive(RustEmbed)]
#[folder = "web/dist/"]
struct FrontendAssets;

#[derive(Clone)]
pub struct AppState {
    pub cfg: AppConfig,
    pub store: Store,
    pub auth: Arc<AuthService>,
    pub sysmon: Arc<SysMon>,
    pub log_hub: LogHub,
    pub installer: InstallerQueue,
    pub deploy_mgr: DeployManager,
}

pub fn build_router(state: AppState) -> Router {
    let protected = Router::new()
        // Auth account endpoints
        .route("/auth/me", get(me_handler))
        .route("/auth/ws-ticket", post(ws_ticket_handler))
        .route("/auth/change-password", post(change_password_handler))
        .route("/auth/revoke-all", post(revoke_all_handler))
        .route("/auth/totp/setup", post(totp_setup_handler))
        .route("/auth/totp/enable", post(totp_enable_handler))
        .route("/auth/totp/disable", post(totp_disable_handler))
        // System monitor & services
        .route("/system/metrics", get(metrics_snapshot_handler))
        .route("/system/services", get(services_status_handler))
        .route("/system/services/{unit}/{action}", post(control_service_handler))
        .route("/system/swap", post(configure_swap_handler))
        // GitHub Apps
        .route("/github/apps", get(list_github_apps_handler).post(create_github_app_handler))
        .route("/github/apps/{id}", delete(delete_github_app_handler))
        .route("/github/apps/{id}/inspect", get(inspect_github_app_handler))
        .route("/github/apps/{id}/services", post(upsert_app_service_handler))
        .route("/github/services/{id}", delete(delete_app_service_handler))
        .route("/github/services/{id}/env", get(get_service_env_handler).put(save_service_env_handler))
        .route("/github/apps/{id}/deploy", post(deploy_github_app_handler))
        .route("/github/apps/{id}/deployments", get(list_deployments_handler))
        .route("/github/deployments", get(list_all_deployments_handler))
        .route("/github/deployments/{id}/cancel", post(cancel_deployment_handler))
        // PM2
        .route("/pm2/processes", get(list_pm2_handler).post(create_pm2_handler))
        .route("/pm2/processes/{name}/section", put(set_pm2_section_handler))
        .route("/pm2/processes/{name}/{action}", post(control_pm2_handler))
        .route("/pm2/processes/{name}/logs", get(pm2_logs_handler))
        .route("/pm2/sections/{section}/{action}", post(control_pm2_section_handler))
        // Domains & SSL
        .route("/domains", get(list_domains_handler).post(upsert_domain_handler))
        .route("/domains/{id}", delete(delete_domain_handler))
        .route("/domains/{id}/config", get(get_domain_config_handler).put(save_domain_config_handler))
        .route("/domains/{id}/ssl", post(issue_ssl_handler))
        // Databases
        .route("/databases", get(list_databases_handler).post(create_database_handler))
        .route("/databases/{engine}/{name}", delete(delete_database_handler))
        .route("/databases/{engine}/{name}/tables", get(list_db_tables_handler))
        .route("/databases/users", get(list_db_users_handler).post(create_db_user_handler).delete(delete_db_user_handler))
        .route("/databases/backups", get(list_backups_handler))
        .route("/databases/backup", post(backup_database_handler))
        .route("/databases/restore", post(restore_database_handler))
        .route("/databases/restore-upload", post(restore_upload_handler))
        .route("/databases/backups/{filename}", get(download_backup_handler).delete(delete_backup_handler))
        .route("/databases/redis/info", get(redis_info_handler))
        .route("/databases/redis/flush", post(redis_flush_handler))
        // File Manager
        .route("/files/list", get(list_files_handler))
        .route("/files/projects", get(list_project_folders_handler))
        .route("/files/read", get(read_file_handler))
        .route("/files/write", put(write_file_handler))
        .route("/files/mkdir", post(mkdir_handler))
        .route("/files/rename", post(rename_file_handler))
        .route("/files/chmod", post(chmod_file_handler))
        .route("/files/delete", delete(delete_file_handler))
        .route("/files/upload", post(upload_file_handler))
        .route("/files/download", get(download_file_handler))
        .route("/files/compress", post(compress_handler))
        .route("/files/extract", post(extract_handler))
        // Installer
        .route("/installer/catalog", get(installer_catalog_handler))
        .route("/installer/jobs", get(installer_jobs_handler))
        .route("/installer/run", post(installer_run_handler))
        // Firewall & Cron
        .route("/firewall/status", get(firewall_status_handler))
        .route("/firewall/toggle", post(firewall_toggle_handler))
        .route("/firewall/rules", post(firewall_add_rule_handler))
        .route("/firewall/rules/{num}", delete(firewall_delete_rule_handler))
        .route("/cron", get(list_cron_handler).post(create_cron_handler))
        .route("/cron/{id}/toggle", post(toggle_cron_handler))
        .route("/cron/{id}", delete(delete_cron_handler))
        // Logs & Audit
        .route("/logs", get(query_logs_handler))
        .route("/audit", get(list_audit_handler))
        // Settings & Backup
        .route("/settings", get(get_settings_handler).put(update_settings_handler))
        .route("/settings/bind-domain", post(bind_panel_domain_handler))
        .route("/settings/unbind-domain", post(unbind_panel_domain_handler))
        .route("/settings/export", get(export_config_handler))
        .route("/settings/import", post(import_config_handler))
        .layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let public_api = Router::new()
        .route("/auth/login", post(login_handler))
        .route("/auth/logout", post(logout_handler));

    Router::new()
        .nest(
            "/api/v1",
            public_api
                .merge(protected)
                .layer(middleware::from_fn_with_state(state.clone(), global_rate_limit_mw)),
        )
        .route("/ws/metrics", get(ws_metrics_handler))
        .route("/ws/terminal", get(ws_terminal_handler))
        .route("/ws/logs", get(ws_logs_handler))
        .fallback(serve_embedded_ui)
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), security_headers_mw))
        .with_state(state)
}

async fn security_headers_mw(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        header::HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ws: wss:; frame-ancestors 'none';",
        ),
    );
    if state.cfg.tls_enabled {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    res
}

fn client_ip_from_headers(addr: SocketAddr, headers: &HeaderMap) -> std::net::IpAddr {
    let real_ip = headers.get("x-real-ip").and_then(|v| v.to_str().ok());
    let xff = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok());
    extract_client_ip(addr.ip(), real_ip, xff)
}

async fn global_rate_limit_mw(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request<Body>,
    next: Next,
) -> Result<Response, AppError> {
    let ip = client_ip_from_headers(addr, req.headers());
    state.auth.check_global_rate_limit(ip)?;
    Ok(next.run(req).await)
}

async fn require_auth(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    mut req: Request<Body>,
    next: Next,
) -> Result<Response, AppError> {
    let ip = client_ip_from_headers(addr, req.headers());
    let cookie_hdr = req
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok());
    let token = extract_cookie(cookie_hdr, SESSION_COOKIE_NAME)
        .ok_or_else(|| AppError::unauthorized("Authentication required"))?;

    let claims = state.auth.verify_session_token(&token, &state.store)?;
    req.extensions_mut().insert(AuthUser {
        id: claims.uid,
        username: claims.usr,
        ip: ip.to_string(),
    });
    Ok(next.run(req).await)
}

fn verify_ws_origin(headers: &HeaderMap) -> AppResult<()> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let origin_host = origin
            .strip_prefix("https://")
            .or_else(|| origin.strip_prefix("http://"))
            .unwrap_or(origin);
        if !host.is_empty() && !origin_host.eq_ignore_ascii_case(host) {
            return Err(AppError::forbidden("WebSocket Origin mismatch"));
        }
    }
    Ok(())
}

// --- Auth Handlers ---

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
    totp_code: Option<String>,
}

#[derive(Serialize)]
struct LoginResp {
    requires_2fa: bool,
    username: String,
}

async fn login_handler(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginReq>,
) -> AppResult<Response> {
    let ip = client_ip_from_headers(addr, &headers);
    state.auth.check_rate_limit(ip)?;

    let user = state.store.get_user_by_username(req.username.trim())?;
    let Some(u) = user else {
        state.auth.record_failure(ip);
        state.store.write_audit(req.username.trim(), &ip.to_string(), "login", "panel", "failed", "Unknown user");
        return Err(AppError::unauthorized("Invalid username or password"));
    };

    if !AuthService::verify_password(&req.password, &u.password_hash) {
        state.auth.record_failure(ip);
        state.store.write_audit(&u.username, &ip.to_string(), "login", "panel", "failed", "Wrong password");
        return Err(AppError::unauthorized("Invalid username or password"));
    }

    if u.totp_enabled {
        let Some(ref code) = req.totp_code.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Json(LoginResp {
                requires_2fa: true,
                username: u.username,
            })
            .into_response());
        };
        let secret = decrypt_secret(&state.cfg.master_key, &u.totp_secret_enc)?;
        if !verify_totp_code(&secret, code)? {
            state.auth.record_failure(ip);
            state.store.write_audit(&u.username, &ip.to_string(), "login", "2fa", "failed", "Invalid TOTP");
            return Err(AppError::unauthorized("Invalid 2FA verification code"));
        }
    }

    state.auth.clear_failures(ip);
    let token = state
        .auth
        .issue_session_token(u.id, &u.username, u.token_version)?;
    let cookie = state.auth.build_session_cookie(&token, state.cfg.tls_enabled);
    state
        .store
        .write_audit(&u.username, &ip.to_string(), "login", "panel", "success", "Authenticated");

    let mut resp = Json(LoginResp {
        requires_2fa: false,
        username: u.username,
    })
    .into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|_| AppError::internal("Cookie header error"))?,
    );
    Ok(resp)
}

async fn logout_handler(State(state): State<AppState>) -> Response {
    let cookie = state.auth.clear_session_cookie(state.cfg.tls_enabled);
    let mut resp = Json(serde_json::json!({ "ok": true })).into_response();
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, v);
    }
    resp
}

async fn me_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
) -> AppResult<Json<serde_json::Value>> {
    let rec = state
        .store
        .get_user_by_id(user.id)?
        .ok_or_else(|| AppError::unauthorized("User not found"))?;
    let settings = state.store.get_all_settings()?;
    Ok(Json(serde_json::json!({
        "username": rec.username,
        "totp_enabled": rec.totp_enabled,
        "version": env!("CARGO_PKG_VERSION"),
        "is_linux_prod": state.cfg.is_linux_prod,
        "platform_label": state.cfg.platform_label,
        "access_mode": settings.get("access_mode").cloned().unwrap_or_else(|| "ip".into()),
        "panel_domain": settings.get("panel_domain").cloned().unwrap_or_default(),
        "panel_port": settings.get("panel_port").cloned().unwrap_or_else(|| state.cfg.port.to_string()),
    })))
}

async fn ws_ticket_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
) -> AppResult<Json<serde_json::Value>> {
    let ticket = state.auth.issue_ws_ticket(&user)?;
    Ok(Json(serde_json::json!({ "ticket": ticket })))
}

#[derive(Deserialize)]
struct ChangePasswordReq {
    current_password: String,
    new_password: String,
}

async fn change_password_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<ChangePasswordReq>,
) -> AppResult<Json<serde_json::Value>> {
    let ip: std::net::IpAddr = user.ip.parse().unwrap_or_else(|_| "127.0.0.1".parse().unwrap());
    state.auth.check_rate_limit(ip)?;
    let rec = state
        .store
        .get_user_by_id(user.id)?
        .ok_or_else(|| AppError::unauthorized("User not found"))?;
    if !AuthService::verify_password(&req.current_password, &rec.password_hash) {
        state.auth.record_failure(ip);
        state.store.write_audit(&user.username, &user.ip, "change_password", "account", "failed", "Incorrect current password");
        return Err(AppError::unauthorized("Current password is incorrect"));
    }
    state.auth.clear_failures(ip);
    let new_hash = AuthService::hash_password(&req.new_password)?;
    state.store.with_conn(|conn| {
        conn.execute(
            "UPDATE users SET password_hash = ?1, token_version = token_version + 1 WHERE id = ?2",
            rusqlite::params![new_hash, user.id],
        )?;
        Ok(())
    })?;
    state.store.write_audit(&user.username, &user.ip, "change_password", "account", "success", "Password updated & sessions rotated");
    Ok(Json(serde_json::json!({ "message": "Password updated. Please sign in again." })))
}

async fn revoke_all_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
) -> AppResult<Json<serde_json::Value>> {
    state.store.with_conn(|conn| {
        conn.execute(
            "UPDATE users SET token_version = token_version + 1 WHERE id = ?1",
            [user.id],
        )?;
        Ok(())
    })?;
    state.store.write_audit(&user.username, &user.ip, "revoke_sessions", "account", "success", "All sessions revoked");
    Ok(Json(serde_json::json!({ "message": "All active sessions revoked" })))
}

async fn totp_setup_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
) -> AppResult<Json<serde_json::Value>> {
    let secret = generate_totp_secret();
    let enc = encrypt_secret(&state.cfg.master_key, &secret)?;
    state.store.with_conn(|conn| {
        conn.execute(
            "UPDATE users SET totp_secret_enc = ?1, totp_enabled = 0 WHERE id = ?2",
            rusqlite::params![enc, user.id],
        )?;
        Ok(())
    })?;
    let uri = totp_otpauth_uri(&user.username, &secret);
    let svg = totp_qr_svg(&uri)?;
    Ok(Json(serde_json::json!({
        "secret": secret,
        "otpauth_uri": uri,
        "qr_svg": svg,
    })))
}

#[derive(Deserialize)]
struct TotpVerifyReq {
    code: String,
}

async fn totp_enable_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<TotpVerifyReq>,
) -> AppResult<Json<serde_json::Value>> {
    let ip: std::net::IpAddr = user.ip.parse().unwrap_or_else(|_| "127.0.0.1".parse().unwrap());
    state.auth.check_rate_limit(ip)?;
    let rec = state
        .store
        .get_user_by_id(user.id)?
        .ok_or_else(|| AppError::unauthorized("User not found"))?;
    if rec.totp_secret_enc.is_empty() {
        return Err(AppError::bad_request("Generate 2FA setup secret first"));
    }
    let secret = decrypt_secret(&state.cfg.master_key, &rec.totp_secret_enc)?;
    if !verify_totp_code(&secret, &req.code)? {
        state.auth.record_failure(ip);
        return Err(AppError::bad_request("Invalid 6-digit verification code"));
    }
    state.auth.clear_failures(ip);
    state.store.with_conn(|conn| {
        conn.execute("UPDATE users SET totp_enabled = 1 WHERE id = ?1", [user.id])?;
        Ok(())
    })?;
    state.store.write_audit(&user.username, &user.ip, "enable_2fa", "account", "success", "TOTP 2FA enabled");
    Ok(Json(serde_json::json!({ "enabled": true })))
}

async fn totp_disable_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
) -> AppResult<Json<serde_json::Value>> {
    state.store.with_conn(|conn| {
        conn.execute("UPDATE users SET totp_enabled = 0, totp_secret_enc = '' WHERE id = ?1", [user.id])?;
        Ok(())
    })?;
    state.store.write_audit(&user.username, &user.ip, "disable_2fa", "account", "success", "TOTP 2FA disabled");
    Ok(Json(serde_json::json!({ "enabled": false })))
}

// --- System Handlers ---

async fn metrics_snapshot_handler(State(state): State<AppState>) -> Json<crate::sysmon::SystemMetrics> {
    Json(state.sysmon.snapshot())
}

async fn services_status_handler(State(state): State<AppState>) -> Json<Vec<crate::sysmon::ServiceStatus>> {
    Json(get_services_status(&state.cfg).await)
}

async fn control_service_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath((unit, action)): AxumPath<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = control_service(&state.cfg, &unit, &action).await?;
    state.store.write_audit(&user.username, &user.ip, &format!("service_{action}"), &unit, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

#[derive(Deserialize)]
struct SwapReq {
    size_mb: u64,
}

async fn configure_swap_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<SwapReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = configure_swapfile(&state.cfg, req.size_mb).await?;
    state.store.write_audit(&user.username, &user.ip, "configure_swap", "swapfile", "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

// --- GitHub Apps Handlers ---

async fn list_github_apps_handler(State(state): State<AppState>) -> AppResult<Json<Vec<crate::github::GithubAppView>>> {
    Ok(Json(list_github_apps(&state.store)?))
}

async fn create_github_app_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<CreateGithubAppReq>,
) -> AppResult<Json<crate::github::GithubAppView>> {
    let app = create_github_app(&state.cfg, &state.store, &req)?;
    state.store.write_audit(&user.username, &user.ip, "create_github_app", &app.name, "success", &app.repo_url);
    Ok(Json(app))
}

async fn delete_github_app_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(id): AxumPath<i64>,
) -> AppResult<Json<serde_json::Value>> {
    delete_github_app(&state.cfg, &state.store, id)?;
    state.store.write_audit(&user.username, &user.ip, "delete_github_app", &id.to_string(), "success", "Removed app");
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn inspect_github_app_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> AppResult<Json<crate::github::RepoInspectResult>> {
    Ok(Json(inspect_repo_versions(&state.cfg, &state.store, id).await?))
}

async fn upsert_app_service_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(app_id): AxumPath<i64>,
    Json(req): Json<UpsertServiceReq>,
) -> AppResult<Json<crate::github::AppServiceView>> {
    let svc = upsert_app_service(&state.cfg, &state.store, app_id, &req)?;
    state.store.write_audit(&user.username, &user.ip, "upsert_app_service", &svc.name, "success", &svc.root_dir);
    Ok(Json(svc))
}

#[derive(Deserialize)]
struct EnvQuery {
    unmask: Option<bool>,
}

async fn get_service_env_handler(
    State(state): State<AppState>,
    AxumPath(service_id): AxumPath<i64>,
    Query(q): Query<EnvQuery>,
) -> AppResult<Json<Vec<EnvEntry>>> {
    Ok(Json(get_service_env(&state.cfg, &state.store, service_id, q.unmask.unwrap_or(false))?))
}

async fn save_service_env_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(service_id): AxumPath<i64>,
    Json(entries): Json<Vec<EnvEntry>>,
) -> AppResult<Json<serde_json::Value>> {
    save_service_env(&state.cfg, &state.store, service_id, &entries)?;
    state.store.write_audit(&user.username, &user.ip, "update_env", &format!("service:{service_id}"), "success", "Updated encrypted .env");
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn deploy_github_app_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(app_id): AxumPath<i64>,
    Json(req): Json<DeployReq>,
) -> AppResult<Json<crate::store::DeploymentRecord>> {
    let rec = trigger_deploy(
        state.cfg.clone(),
        state.store.clone(),
        state.sysmon.clone(),
        state.log_hub.clone(),
        state.deploy_mgr.clone(),
        app_id,
        req.target_ref,
    )
    .await?;
    state.store.write_audit(&user.username, &user.ip, "deploy_app", &format!("app:{app_id}"), "started", &rec.ref_name);
    Ok(Json(rec))
}

async fn delete_app_service_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(id): AxumPath<i64>,
) -> AppResult<Json<serde_json::Value>> {
    delete_app_service(&state.store, id)?;
    state.store.write_audit(&user.username, &user.ip, "delete_app_service", &format!("service:{id}"), "success", "Removed sub-service");
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn list_deployments_handler(
    State(state): State<AppState>,
    AxumPath(app_id): AxumPath<i64>,
) -> AppResult<Json<Vec<crate::store::DeploymentRecord>>> {
    Ok(Json(list_deployments(&state.store, app_id)?))
}

async fn list_all_deployments_handler(
    State(state): State<AppState>,
) -> AppResult<Json<Vec<crate::github::GlobalDeploymentItem>>> {
    Ok(Json(list_all_deployments(&state.store)?))
}

async fn cancel_deployment_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(deployment_id): AxumPath<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let cancelled = state.deploy_mgr.cancel_deployment(deployment_id);
    state.store.write_audit(&user.username, &user.ip, "cancel_deploy", &format!("deploy:{deployment_id}"), "ok", &cancelled.to_string());
    Ok(Json(serde_json::json!({ "cancelled": cancelled })))
}

// --- PM2 Handlers ---

async fn list_pm2_handler(State(state): State<AppState>) -> AppResult<Json<Vec<crate::pm2::Pm2Process>>> {
    Ok(Json(list_pm2_processes(&state.cfg, &state.store).await?))
}

async fn create_pm2_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<CreatePm2Req>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = create_pm2_process(&state.cfg, &state.store, &req).await?;
    state.store.write_audit(&user.username, &user.ip, "pm2_create", &req.name, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn control_pm2_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath((name, action)): AxumPath<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = control_pm2(&state.cfg, &state.store, &name, &action).await?;
    state.store.write_audit(&user.username, &user.ip, &format!("pm2_{action}"), &name, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn set_pm2_section_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(name): AxumPath<String>,
    Json(req): Json<SetPm2SectionReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = assign_pm2_section(&state.store, &name, &req.section)?;
    state.store.write_audit(&user.username, &user.ip, "pm2_set_section", &name, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn control_pm2_section_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath((section, action)): AxumPath<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = control_pm2_section(&state.cfg, &state.store, &section, &action).await?;
    state.store.write_audit(&user.username, &user.ip, &format!("pm2_section_{action}"), &section, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

#[derive(Deserialize)]
struct Pm2LogQuery {
    stream: Option<String>,
    lines: Option<usize>,
}

async fn pm2_logs_handler(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    Query(q): Query<Pm2LogQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let stream = q.stream.as_deref().unwrap_or("stdout");
    let lines = read_pm2_logs(&state.cfg, &name, stream, q.lines.unwrap_or(200)).await?;
    Ok(Json(serde_json::json!({ "lines": lines })))
}

// --- Domains & SSL Handlers ---

async fn list_domains_handler(State(state): State<AppState>) -> AppResult<Json<Vec<crate::store::DomainRecord>>> {
    Ok(Json(list_domains(&state.store)?))
}

async fn upsert_domain_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<UpsertDomainReq>,
) -> AppResult<Json<crate::nginx::DomainApplyResult>> {
    let res = upsert_domain(&state.cfg, &state.store, &req).await?;
    state.store.write_audit(&user.username, &user.ip, "upsert_domain", &res.domain.domain, "success", &res.domain.mode);
    Ok(Json(res))
}

async fn delete_domain_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(id): AxumPath<i64>,
) -> AppResult<Json<serde_json::Value>> {
    delete_domain(&state.cfg, &state.store, id).await?;
    state.store.write_audit(&user.username, &user.ip, "delete_domain", &id.to_string(), "success", "Domain removed");
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn get_domain_config_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> AppResult<Json<serde_json::Value>> {
    let dom = get_domain_by_id(&state.store, id)?;
    let content = read_domain_raw_config(&state.cfg, &dom.domain)?;
    Ok(Json(serde_json::json!({ "domain": dom.domain, "content": content })))
}

#[derive(Deserialize)]
struct SaveConfigReq {
    content: String,
}

async fn save_domain_config_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<SaveConfigReq>,
) -> AppResult<Json<serde_json::Value>> {
    let dom = get_domain_by_id(&state.store, id)?;
    apply_nginx_config_atomic(&state.cfg, &dom.domain, &req.content).await?;
    state.store.write_audit(&user.username, &user.ip, "edit_nginx_config", &dom.domain, "success", "Config tested and reloaded");
    Ok(Json(serde_json::json!({ "message": "Config validated via nginx -t and applied" })))
}

async fn issue_ssl_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<IssueSslReq>,
) -> AppResult<Json<crate::store::DomainRecord>> {
    let rec = issue_ssl_cert(&state.cfg, &state.store, id, &req.email).await?;
    state.store.write_audit(&user.username, &user.ip, "issue_ssl", &rec.domain, "success", "Let's Encrypt SSL enabled");
    Ok(Json(rec))
}

// --- Database Handlers ---

#[derive(Deserialize)]
struct DbListQuery {
    engine: Option<String>,
}

async fn list_databases_handler(
    State(state): State<AppState>,
    Query(q): Query<DbListQuery>,
) -> AppResult<Json<Vec<crate::database::DatabaseInfo>>> {
    let engine = q.engine.as_deref().unwrap_or("mariadb");
    Ok(Json(list_databases(&state.cfg, engine).await?))
}

async fn create_database_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<CreateDatabaseReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = create_database(&state.cfg, &req).await?;
    state.store.write_audit(&user.username, &user.ip, "create_database", &req.name, "success", &req.engine);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn delete_database_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath((engine, name)): AxumPath<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = delete_database(&state.cfg, &engine, &name).await?;
    state.store.write_audit(&user.username, &user.ip, "delete_database", &name, "success", &engine);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn create_db_user_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<CreateDbUserReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = create_db_user(&state.cfg, &req).await?;
    state.store.write_audit(&user.username, &user.ip, "create_db_user", &req.username, "success", &req.database);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn list_backups_handler(State(state): State<AppState>) -> AppResult<Json<Vec<crate::database::BackupFileInfo>>> {
    Ok(Json(list_backups(&state.cfg)?))
}

async fn backup_database_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<BackupRestoreReq>,
) -> AppResult<Json<crate::database::BackupFileInfo>> {
    let info = backup_database(&state.cfg, &req.engine, &req.database).await?;
    state.store.write_audit(&user.username, &user.ip, "backup_database", &req.database, "success", &info.filename);
    Ok(Json(info))
}

async fn restore_database_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<BackupRestoreReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = restore_database(&state.cfg, &req).await?;
    state.store.write_audit(
        &user.username,
        &user.ip,
        "restore_database",
        &req.database,
        "success",
        req.filename.as_deref().unwrap_or(""),
    );
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn download_backup_handler(
    State(state): State<AppState>,
    AxumPath(filename): AxumPath<String>,
) -> AppResult<Response> {
    let path = resolve_backup_file(&state.cfg, &filename)?;
    let bytes = tokio::fs::read(&path).await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/gzip".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
        ],
        bytes,
    )
        .into_response())
}

async fn delete_backup_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(filename): AxumPath<String>,
) -> AppResult<Json<serde_json::Value>> {
    delete_backup(&state.cfg, &filename)?;
    state.store.write_audit(&user.username, &user.ip, "delete_backup", &filename, "success", "Deleted backup");
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct DbUserDeleteQuery {
    engine: String,
    username: String,
    host: Option<String>,
}

async fn list_db_users_handler(
    Query(q): Query<DbListQuery>,
) -> AppResult<Json<Vec<crate::database::DbUserInfo>>> {
    let engine = q.engine.as_deref().unwrap_or("mariadb");
    Ok(Json(list_db_users(engine).await?))
}

async fn delete_db_user_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Query(q): Query<DbUserDeleteQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = delete_db_user(&q.engine, &q.username, q.host.as_deref()).await?;
    state.store.write_audit(&user.username, &user.ip, "delete_db_user", &q.username, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn list_db_tables_handler(
    AxumPath((engine, name)): AxumPath<(String, String)>,
) -> AppResult<Json<Vec<crate::database::DbTableInfo>>> {
    Ok(Json(list_db_tables(&engine, &name).await?))
}

#[derive(Deserialize)]
struct RestoreUploadQuery {
    engine: String,
    database: String,
}

async fn restore_upload_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Query(q): Query<RestoreUploadQuery>,
    mut multipart: Multipart,
) -> AppResult<Json<serde_json::Value>> {
    let Some(field) = multipart.next_field().await.map_err(|e| AppError::bad_request(e.to_string()))? else {
        return Err(AppError::bad_request("SQL file upload is required"));
    };
    let fname = field.file_name().unwrap_or("upload.sql").to_ascii_lowercase();
    let is_gz = fname.ends_with(".gz");
    let bytes = field.bytes().await.map_err(|e| AppError::bad_request(e.to_string()))?;
    let msg = restore_uploaded_sql(&q.engine, &q.database, &bytes, is_gz).await?;
    state.store.write_audit(&user.username, &user.ip, "restore_upload", &q.database, "success", &fname);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn redis_info_handler() -> Json<crate::database::RedisInfo> {
    Json(get_redis_info().await)
}

async fn redis_flush_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = redis_flush_all().await?;
    state.store.write_audit(&user.username, &user.ip, "redis_flush", "redis", "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

// --- File Manager Handlers ---

#[derive(Deserialize)]
struct FileListQuery {
    path: Option<String>,
    search: Option<String>,
}

async fn list_files_handler(
    State(state): State<AppState>,
    Query(q): Query<FileListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let (current_path, entries) = list_directory(
        &state.cfg,
        q.path.as_deref().unwrap_or(""),
        q.search.as_deref(),
    )?;
    Ok(Json(serde_json::json!({ "path": current_path, "entries": entries })))
}

async fn list_project_folders_handler(
    State(state): State<AppState>,
) -> AppResult<Json<Vec<crate::files::ProjectQuickJump>>> {
    Ok(Json(list_project_quick_jumps(&state.cfg, &state.store)?))
}

#[derive(Deserialize)]
struct PathQuery {
    path: String,
}

async fn read_file_handler(
    State(state): State<AppState>,
    Query(q): Query<PathQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let content = read_text_file(&state.cfg, &q.path)?;
    Ok(Json(serde_json::json!({ "path": q.path, "content": content })))
}

async fn write_file_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<WriteFileReq>,
) -> AppResult<Json<serde_json::Value>> {
    write_text_file(&state.cfg, &req.path, &req.content)?;
    state.store.write_audit(&user.username, &user.ip, "edit_file", &req.path, "success", "Saved file");
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct MkdirReq {
    path: String,
}

async fn mkdir_handler(
    State(state): State<AppState>,
    Json(req): Json<MkdirReq>,
) -> AppResult<Json<serde_json::Value>> {
    create_directory(&state.cfg, &req.path)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct RenameReq {
    from: String,
    to: String,
}

async fn rename_file_handler(
    State(state): State<AppState>,
    Json(req): Json<RenameReq>,
) -> AppResult<Json<serde_json::Value>> {
    rename_entry(&state.cfg, &req.from, &req.to)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ChmodReq {
    path: String,
    mode: String,
}

async fn chmod_file_handler(
    State(state): State<AppState>,
    Json(req): Json<ChmodReq>,
) -> AppResult<Json<serde_json::Value>> {
    chmod_entry(&state.cfg, &req.path, &req.mode)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn delete_file_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Query(q): Query<PathQuery>,
) -> AppResult<Json<serde_json::Value>> {
    delete_entry(&state.cfg, &q.path)?;
    state.store.write_audit(&user.username, &user.ip, "delete_file", &q.path, "success", "Deleted");
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn upload_file_handler(
    State(state): State<AppState>,
    Query(q): Query<PathQuery>,
    mut multipart: Multipart,
) -> AppResult<Json<serde_json::Value>> {
    let dir = resolve_safe_path(&state.cfg, &q.path, true)?;
    if !dir.is_dir() {
        return Err(AppError::bad_request("Target upload path is not a directory"));
    }
    let mut uploaded = Vec::new();
    while let Some(field) = multipart.next_field().await.map_err(|e| AppError::bad_request(e.to_string()))? {
        let Some(fname) = field.file_name().map(|s| s.to_string()) else {
            continue;
        };
        let safe_name = std::path::Path::new(&fname)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| AppError::bad_request("Invalid upload filename"))?;
        let data = field.bytes().await.map_err(|e| AppError::bad_request(e.to_string()))?;
        let dest = dir.join(&safe_name);
        tokio::fs::write(&dest, &data).await?;
        uploaded.push(safe_name);
    }
    Ok(Json(serde_json::json!({ "uploaded": uploaded })))
}

async fn download_file_handler(
    State(state): State<AppState>,
    Query(q): Query<PathQuery>,
) -> AppResult<Response> {
    let path = resolve_safe_path(&state.cfg, &q.path, true)?;
    if path.is_dir() {
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "folder".into());
        let tmp_zip = state.cfg.data_dir.join(format!("dl-{name}-{}.zip", chrono::Utc::now().timestamp()));
        let zip_path = compress_to_zip(&state.cfg, &[path.to_string_lossy().to_string()], &tmp_zip.to_string_lossy())?;
        let bytes = tokio::fs::read(&zip_path).await?;
        let _ = tokio::fs::remove_file(&zip_path).await;
        return Ok((
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/zip".to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.zip\"")),
            ],
            bytes,
        )
            .into_response());
    }
    let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    let bytes = tokio::fs::read(&path).await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
struct CompressReq {
    sources: Vec<String>,
    dest_zip: String,
}

async fn compress_handler(
    State(state): State<AppState>,
    Json(req): Json<CompressReq>,
) -> AppResult<Json<serde_json::Value>> {
    let path = compress_to_zip(&state.cfg, &req.sources, &req.dest_zip)?;
    Ok(Json(serde_json::json!({ "archive": path })))
}

#[derive(Deserialize)]
struct ExtractReq {
    archive: String,
    dest: String,
}

async fn extract_handler(
    State(state): State<AppState>,
    Json(req): Json<ExtractReq>,
) -> AppResult<Json<serde_json::Value>> {
    let count = extract_archive(&state.cfg, &req.archive, &req.dest)?;
    Ok(Json(serde_json::json!({ "extracted_files": count })))
}

// --- Installer Handlers ---

async fn installer_catalog_handler(State(state): State<AppState>) -> Json<Vec<crate::installer::SoftwareItem>> {
    Json(list_software_catalog(&state.cfg).await)
}

async fn installer_jobs_handler(State(state): State<AppState>) -> AppResult<Json<Vec<crate::store::InstallerJobRecord>>> {
    Ok(Json(list_installer_jobs(&state.store)?))
}

async fn installer_run_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<InstallActionReq>,
) -> AppResult<Json<crate::store::InstallerJobRecord>> {
    let job = state.installer.enqueue(&state.cfg, &state.store, &req).await?;
    state.store.write_audit(&user.username, &user.ip, &format!("installer_{}", req.action), &req.package, "queued", &job.version);
    Ok(Json(job))
}

// --- Firewall & Cron Handlers ---

async fn firewall_status_handler(State(state): State<AppState>) -> AppResult<Json<crate::firewall::FirewallStatus>> {
    Ok(Json(get_firewall_status(&state.cfg, &state.store).await?))
}

#[derive(Deserialize)]
struct ToggleReq {
    enabled: bool,
}

async fn firewall_toggle_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<ToggleReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = toggle_ufw(&state.cfg, &state.store, req.enabled).await?;
    state.store.write_audit(&user.username, &user.ip, "ufw_toggle", "ufw", "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn firewall_add_rule_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<AddFirewallRuleReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = add_ufw_rule(&state.cfg, &req).await?;
    state.store.write_audit(&user.username, &user.ip, "ufw_add_rule", &req.port, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn firewall_delete_rule_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    AxumPath(num): AxumPath<u32>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = delete_ufw_rule(&state.cfg, &state.store, num).await?;
    state.store.write_audit(&user.username, &user.ip, "ufw_delete_rule", &num.to_string(), "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn list_cron_handler(State(state): State<AppState>) -> AppResult<Json<Vec<crate::store::CronJobRecord>>> {
    Ok(Json(list_cron_jobs(&state.store)?))
}

async fn create_cron_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<CreateCronReq>,
) -> AppResult<Json<crate::store::CronJobRecord>> {
    let rec = create_cron_job(&state.cfg, &state.store, &req)?;
    state.store.write_audit(&user.username, &user.ip, "create_cron", &rec.name, "success", &rec.schedule);
    Ok(Json(rec))
}

async fn toggle_cron_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
    Json(req): Json<ToggleReq>,
) -> AppResult<Json<serde_json::Value>> {
    toggle_cron_job(&state.cfg, &state.store, id, req.enabled)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn delete_cron_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<i64>,
) -> AppResult<Json<serde_json::Value>> {
    delete_cron_job(&state.cfg, &state.store, id)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// --- Logs & Audit Handlers ---

#[derive(Deserialize)]
struct LogQuery {
    source: String,
    target: Option<String>,
    stream: Option<String>,
    search: Option<String>,
    lines: Option<usize>,
}

async fn query_logs_handler(
    State(state): State<AppState>,
    Query(q): Query<LogQuery>,
) -> AppResult<Json<crate::logs::LogResponse>> {
    Ok(Json(
        query_logs(
            &state.cfg,
            &q.source,
            q.target.as_deref(),
            q.stream.as_deref(),
            q.search.as_deref(),
            q.lines.unwrap_or(200),
        )
        .await?,
    ))
}

#[derive(Deserialize)]
struct AuditQuery {
    search: Option<String>,
    limit: Option<usize>,
}

async fn list_audit_handler(
    State(state): State<AppState>,
    Query(q): Query<AuditQuery>,
) -> AppResult<Json<Vec<crate::store::AuditLogRecord>>> {
    Ok(Json(
        state
            .store
            .list_audit_logs(q.limit.unwrap_or(100), q.search.as_deref())?,
    ))
}

// --- Settings & Backup Handlers ---

async fn get_settings_handler(
    State(state): State<AppState>,
) -> AppResult<Json<std::collections::BTreeMap<String, String>>> {
    Ok(Json(state.store.get_all_settings()?))
}

async fn update_settings_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(updates): Json<std::collections::BTreeMap<String, String>>,
) -> AppResult<Json<serde_json::Value>> {
    let allowed = [
        "panel_port",
        "release_retention_count",
        "backup_retention_count",
        "swap_alert_mb",
        "timezone",
    ];
    for (k, v) in &updates {
        if !allowed.contains(&k.as_str()) {
            return Err(AppError::bad_request(format!("Setting '{k}' cannot be modified directly")));
        }
        state.store.set_setting(k, v.trim())?;
    }
    state.store.write_audit(&user.username, &user.ip, "update_settings", "panel", "success", "Updated settings");
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct BindDomainReq {
    domain: String,
    email: Option<String>,
    restrict_ip_access: bool,
}

async fn bind_panel_domain_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<BindDomainReq>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = bind_panel_domain(
        &state.cfg,
        &state.store,
        &req.domain,
        req.email.as_deref(),
        req.restrict_ip_access,
    )
    .await?;
    state.store.write_audit(&user.username, &user.ip, "bind_panel_domain", &req.domain, "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn unbind_panel_domain_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
) -> AppResult<Json<serde_json::Value>> {
    let msg = unbind_panel_domain(&state.cfg, &state.store).await?;
    state.store.write_audit(&user.username, &user.ip, "unbind_panel_domain", "ip_mode", "success", &msg);
    Ok(Json(serde_json::json!({ "message": msg })))
}

async fn export_config_handler(State(state): State<AppState>) -> AppResult<Json<serde_json::Value>> {
    let blob = export_encrypted_config(&state.cfg, &state.store)?;
    Ok(Json(serde_json::json!({ "encrypted_bundle": blob })))
}

#[derive(Deserialize)]
struct ImportReq {
    encrypted_bundle: String,
}

async fn import_config_handler(
    State(state): State<AppState>,
    axum::Extension(user): axum::Extension<AuthUser>,
    Json(req): Json<ImportReq>,
) -> AppResult<Json<serde_json::Value>> {
    let count = import_encrypted_config(&state.cfg, &state.store, &req.encrypted_bundle)?;
    state.store.write_audit(&user.username, &user.ip, "import_config", "panel", "success", &format!("Restored {count} settings"));
    Ok(Json(serde_json::json!({ "restored_settings": count })))
}

// --- WebSocket Handlers (Origin + One-Time Ticket Protected) ---

#[derive(Deserialize)]
struct WsAuthQuery {
    ticket: String,
    cwd: Option<String>,
    stream_id: Option<String>,
}

async fn ws_metrics_handler(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<WsAuthQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, AppError> {
    verify_ws_origin(&headers)?;
    let ip = client_ip_from_headers(addr, &headers);
    state.auth.consume_ws_ticket(&q.ticket, &ip.to_string())?;
    let sysmon = state.sysmon.clone();
    Ok(ws.on_upgrade(move |mut socket: WebSocket| async move {
        let mut ticker = interval(Duration::from_millis(1500));
        loop {
            ticker.tick().await;
            let snap = sysmon.snapshot();
            if let Ok(json) = serde_json::to_string(&snap) {
                if socket.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
            }
        }
    }))
}

async fn ws_terminal_handler(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<WsAuthQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, AppError> {
    verify_ws_origin(&headers)?;
    let ip = client_ip_from_headers(addr, &headers);
    let user = state.auth.consume_ws_ticket(&q.ticket, &ip.to_string())?;
    state.store.write_audit(
        &user.username,
        &user.ip,
        "open_terminal",
        q.cwd.as_deref().unwrap_or("default"),
        "success",
        "PTY WebSocket opened",
    );
    let cfg = state.cfg.clone();
    let cwd = q.cwd;
    Ok(ws.on_upgrade(move |socket| handle_terminal_ws(socket, cfg, cwd)))
}

async fn ws_logs_handler(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<WsAuthQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, AppError> {
    verify_ws_origin(&headers)?;
    let ip = client_ip_from_headers(addr, &headers);
    state.auth.consume_ws_ticket(&q.ticket, &ip.to_string())?;
    let stream_id = q
        .stream_id
        .ok_or_else(|| AppError::bad_request("stream_id is required"))?;
    let log_hub = state.log_hub.clone();
    Ok(ws.on_upgrade(move |mut socket: WebSocket| async move {
        let (history, mut rx) = log_hub.subscribe(&stream_id);
        for line in history {
            if socket.send(Message::Text(line.into())).await.is_err() {
                return;
            }
        }
        loop {
            match rx.recv().await {
                Ok(line) => {
                    if socket.send(Message::Text(line.into())).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    }))
}

// --- Embedded Static UI ---

async fn serve_embedded_ui(uri: axum::http::Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() { "index.html" } else { raw_path };

    if let Some(file) = FrontendAssets::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        let cache = if path.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, mime.as_ref().to_string()),
                (header::CACHE_CONTROL, cache.to_string()),
            ],
            file.data.into_owned(),
        )
            .into_response();
    }

    // SPA fallback to index.html for client-side routes
    if let Some(index) = FrontendAssets::get("index.html") {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()),
                (header::CACHE_CONTROL, "no-cache".to_string()),
            ],
            index.data.into_owned(),
        )
            .into_response();
    }

    (StatusCode::NOT_FOUND, "UI assets not embedded").into_response()
}
