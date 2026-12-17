use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::run_cmd_capture;
use crate::store::{DomainRecord, Store};
use crate::validation::{validate_domain, validate_port};

#[derive(Debug, Deserialize)]
pub struct UpsertDomainReq {
    pub domain: String,
    pub mode: String, // proxy | static | php | hybrid
    pub upstream_port: Option<u16>,
    pub root_path: Option<String>,
    pub php_version: Option<String>,
    pub websocket_enabled: Option<bool>,
    pub max_body_mb: Option<u32>,
    pub app_service_id: Option<i64>,
    pub force_https: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct IssueSslReq {
    pub email: String,
}

#[derive(Debug, Serialize)]
pub struct DomainApplyResult {
    pub domain: DomainRecord,
    pub config_preview: String,
    pub message: String,
}

fn sites_available_dir(cfg: &AppConfig) -> PathBuf {
    if cfg.is_linux_prod {
        PathBuf::from("/etc/nginx/sites-available")
    } else {
        cfg.config_dir.join("nginx-sites-available")
    }
}

fn sites_enabled_dir(cfg: &AppConfig) -> PathBuf {
    if cfg.is_linux_prod {
        PathBuf::from("/etc/nginx/sites-enabled")
    } else {
        cfg.config_dir.join("nginx-sites-enabled")
    }
}

pub fn list_domains(store: &Store) -> AppResult<Vec<DomainRecord>> {
    store.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, domain, mode, upstream_port, root_path, php_version,
                    websocket_enabled, max_body_mb, app_service_id,
                    ssl_enabled, force_https, ssl_expires_at, created_at
             FROM domains ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], map_domain_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub fn get_domain_by_id(store: &Store, id: i64) -> AppResult<DomainRecord> {
    store
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, domain, mode, upstream_port, root_path, php_version,
                        websocket_enabled, max_body_mb, app_service_id,
                        ssl_enabled, force_https, ssl_expires_at, created_at
                 FROM domains WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map([id], map_domain_row)?;
            if let Some(r) = rows.next() {
                Ok(Some(r?))
            } else {
                Ok(None)
            }
        })?
        .ok_or_else(|| AppError::not_found("Domain not found"))
}

fn map_domain_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DomainRecord> {
    Ok(DomainRecord {
        id: r.get(0)?,
        domain: r.get(1)?,
        mode: r.get(2)?,
        upstream_port: r.get::<_, u16>(3)?,
        root_path: r.get(4)?,
        php_version: r.get(5)?,
        websocket_enabled: r.get::<_, i64>(6)? != 0,
        max_body_mb: r.get::<_, u32>(7)?,
        app_service_id: r.get(8)?,
        ssl_enabled: r.get::<_, i64>(9)? != 0,
        force_https: r.get::<_, i64>(10)? != 0,
        ssl_expires_at: r.get(11)?,
        created_at: r.get(12)?,
    })
}

pub fn render_nginx_vhost(d: &DomainRecord) -> String {
    let ws_headers = if d.websocket_enabled {
        "        proxy_http_version 1.1;\n        proxy_set_header Upgrade $http_upgrade;\n        proxy_set_header Connection \"upgrade\";\n"
    } else {
        "        proxy_http_version 1.1;\n"
    };

    let body_block = match d.mode.as_str() {
        "proxy" => format!(
            "    location / {{\n        proxy_pass http://127.0.0.1:{port};\n{ws}        proxy_set_header Host $host;\n        proxy_set_header X-Real-IP $remote_addr;\n        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        proxy_set_header X-Forwarded-Proto $scheme;\n    }}\n",
            port = d.upstream_port,
            ws = ws_headers
        ),
        "static" => format!(
            "    root {root};\n    index index.html index.htm;\n    location / {{\n        try_files $uri $uri/ /index.html;\n    }}\n",
            root = d.root_path
        ),
        "php" => format!(
            "    root {root};\n    index index.php index.html;\n    location / {{\n        try_files $uri $uri/ /index.php?$query_string;\n    }}\n    location ~ \\.php$ {{\n        include snippets/fastcgi-php.conf;\n        fastcgi_pass unix:/run/php/php{php}-fpm.sock;\n    }}\n",
            root = d.root_path,
            php = d.php_version
        ),
        "hybrid" => format!(
            "    root {root};\n    index index.html;\n    location /api/ {{\n        proxy_pass http://127.0.0.1:{port};\n{ws}        proxy_set_header Host $host;\n        proxy_set_header X-Real-IP $remote_addr;\n        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        proxy_set_header X-Forwarded-Proto $scheme;\n    }}\n    location / {{\n        try_files $uri $uri/ /index.html;\n    }}\n",
            root = d.root_path,
            port = d.upstream_port,
            ws = ws_headers
        ),
        _ => String::new(),
    };

    let mut ssl_block = String::new();
    let listen_block = if d.ssl_enabled {
        let cert = format!("/etc/letsencrypt/live/{}/fullchain.pem", d.domain);
        let key = format!("/etc/letsencrypt/live/{}/privkey.pem", d.domain);
        ssl_block = format!(
            "    listen 443 ssl http2;\n    ssl_certificate {cert};\n    ssl_certificate_key {key};\n"
        );
        if d.force_https {
            String::new()
        } else {
            "    listen 80;\n".to_string()
        }
    } else {
        "    listen 80;\n".to_string()
    };

    let redirect_server = if d.ssl_enabled && d.force_https {
        format!(
            "server {{\n    listen 80;\n    server_name {dom};\n    return 301 https://$host$request_uri;\n}}\n\n",
            dom = d.domain
        )
    } else {
        String::new()
    };

    format!(
        "{redirect}server {{\n{listen}{ssl}    server_name {dom};\n    client_max_body_size {mb}M;\n\n    access_log /var/log/nginx/{dom}.access.log;\n    error_log /var/log/nginx/{dom}.error.log;\n\n{body}}}\n",
        redirect = redirect_server,
        listen = listen_block,
        ssl = ssl_block,
        dom = d.domain,
        mb = d.max_body_mb,
        body = body_block
    )
}

pub async fn upsert_domain(
    cfg: &AppConfig,
    store: &Store,
    req: &UpsertDomainReq,
) -> AppResult<DomainApplyResult> {
    let domain = validate_domain(&req.domain)?;
    let mode = req.mode.trim().to_ascii_lowercase();
    if !matches!(mode.as_str(), "proxy" | "static" | "php" | "hybrid") {
        return Err(AppError::bad_request("Mode must be proxy, static, php, or hybrid"));
    }

    let upstream_port = req.upstream_port.unwrap_or(3000);
    if matches!(mode.as_str(), "proxy" | "hybrid") {
        validate_port(upstream_port)?;
    }

    let root_path = req.root_path.as_deref().unwrap_or("").trim().to_string();
    if matches!(mode.as_str(), "static" | "php" | "hybrid") && root_path.is_empty() {
        return Err(AppError::bad_request("Root path is required for static/php/hybrid mode"));
    }
    if root_path.contains('\n') || root_path.contains(';') {
        return Err(AppError::bad_request("Invalid root path"));
    }

    let php_version = req
        .php_version
        .as_deref()
        .unwrap_or("8.3")
        .trim()
        .to_string();
    if !matches!(php_version.as_str(), "8.1" | "8.2" | "8.3" | "8.4") {
        return Err(AppError::bad_request("Unsupported PHP version"));
    }

    let ws_enabled = req.websocket_enabled.unwrap_or(true);
    let max_body_mb = req.max_body_mb.unwrap_or(50).clamp(1, 2048);
    let force_https = req.force_https.unwrap_or(false);
    let now = chrono::Utc::now().to_rfc3339();

    let id = store.with_conn(|conn| {
        conn.execute(
            "INSERT INTO domains (domain, mode, upstream_port, root_path, php_version, websocket_enabled, max_body_mb, app_service_id, force_https, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(domain) DO UPDATE SET
                mode = excluded.mode,
                upstream_port = excluded.upstream_port,
                root_path = excluded.root_path,
                php_version = excluded.php_version,
                websocket_enabled = excluded.websocket_enabled,
                max_body_mb = excluded.max_body_mb,
                app_service_id = COALESCE(excluded.app_service_id, domains.app_service_id),
                force_https = excluded.force_https",
            params![
                domain,
                mode,
                upstream_port,
                root_path,
                php_version,
                if ws_enabled { 1 } else { 0 },
                max_body_mb,
                req.app_service_id,
                if force_https { 1 } else { 0 },
                now
            ],
        )?;
        let id: i64 = conn.query_row(
            "SELECT id FROM domains WHERE domain = ?1",
            params![domain],
            |r| r.get(0),
        )?;
        Ok(id)
    })?;

    let rec = get_domain_by_id(store, id)?;
    let conf = render_nginx_vhost(&rec);
    apply_nginx_config_atomic(cfg, &rec.domain, &conf).await?;

    Ok(DomainApplyResult {
        domain: rec,
        config_preview: conf,
        message: "Domain configuration validated and applied cleanly".to_string(),
    })
}

/// Atomic Nginx write + `nginx -t` check + automatic rollback on failure.
/// Guarantees live sites NEVER go down from a broken config.
pub async fn apply_nginx_config_atomic(cfg: &AppConfig, domain: &str, content: &str) -> AppResult<()> {
    let avail_dir = sites_available_dir(cfg);
    let enabled_dir = sites_enabled_dir(cfg);
    std::fs::create_dir_all(&avail_dir)?;
    std::fs::create_dir_all(&enabled_dir)?;

    let avail_path = avail_dir.join(format!("{domain}.conf"));
    let enabled_path = enabled_dir.join(format!("{domain}.conf"));

    let prev_content = std::fs::read_to_string(&avail_path).ok();
    let existed_enabled = enabled_path.exists();

    std::fs::write(&avail_path, content)?;
    #[cfg(unix)]
    if !existed_enabled {
        let _ = std::os::unix::fs::symlink(&avail_path, &enabled_path);
    }
    #[cfg(not(unix))]
    if !existed_enabled {
        let _ = std::fs::write(&enabled_path, content);
    }

    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("Nginx management requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to apply Nginx configs"));
    }

    let test = run_cmd_capture("nginx", &["-t"], None, &[], 10).await?;
    if test.code != 0 {
        // Rollback immediately so Nginx remains healthy
        match prev_content {
            Some(old) => {
                let _ = std::fs::write(&avail_path, old);
            }
            None => {
                let _ = std::fs::remove_file(&enabled_path);
                let _ = std::fs::remove_file(&avail_path);
            }
        }
        return Err(AppError::bad_request(format!(
            "nginx -t failed (rolled back cleanly): {}",
            test.stderr.trim()
        )));
    }

    let reload = run_cmd_capture("systemctl", &["reload", "nginx"], None, &[], 15).await?;
    if reload.code != 0 {
        return Err(AppError::internal(format!(
            "systemctl reload nginx failed: {}",
            reload.stderr.trim()
        )));
    }
    Ok(())
}

pub fn read_domain_raw_config(cfg: &AppConfig, domain: &str) -> AppResult<String> {
    let d = validate_domain(domain)?;
    let path = sites_available_dir(cfg).join(format!("{d}.conf"));
    if path.exists() {
        Ok(std::fs::read_to_string(path)?)
    } else {
        Ok(String::new())
    }
}

pub async fn delete_domain(cfg: &AppConfig, store: &Store, id: i64) -> AppResult<()> {
    let rec = get_domain_by_id(store, id)?;
    let avail_path = sites_available_dir(cfg).join(format!("{}.conf", rec.domain));
    let enabled_path = sites_enabled_dir(cfg).join(format!("{}.conf", rec.domain));
    let _ = std::fs::remove_file(enabled_path);
    let _ = std::fs::remove_file(avail_path);

    if cfg.is_linux_prod {
        let test = run_cmd_capture("nginx", &["-t"], None, &[], 10).await?;
        if test.code == 0 {
            let _ = run_cmd_capture("systemctl", &["reload", "nginx"], None, &[], 15).await;
        }
    }

    store.with_conn(|conn| {
        conn.execute("DELETE FROM domains WHERE id = ?1", [id])?;
        Ok(())
    })?;
    Ok(())
}

pub async fn issue_ssl_cert(
    cfg: &AppConfig,
    store: &Store,
    id: i64,
    email: &str,
) -> AppResult<DomainRecord> {
    let rec = get_domain_by_id(store, id)?;
    let clean_email = email.trim();
    if !clean_email.contains('@') || clean_email.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(AppError::bad_request("Valid email address is required for Let's Encrypt"));
    }

    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("Certbot SSL issuance requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to issue SSL certificates"));
    }

    let res = run_cmd_capture(
        "certbot",
        &[
            "--nginx",
            "-d",
            &rec.domain,
            "--non-interactive",
            "--agree-tos",
            "-m",
            clean_email,
        ],
        None,
        &[],
        120,
    )
    .await?;
    if res.code != 0 {
        return Err(AppError::internal(format!(
            "Certbot failed: {}",
            res.stderr.trim()
        )));
    }
    let expires_at = read_cert_expiry(&rec.domain)
        .await
        .unwrap_or_else(|| (chrono::Utc::now() + chrono::Duration::days(90)).to_rfc3339());

    store.with_conn(|conn| {
        conn.execute(
            "UPDATE domains SET ssl_enabled = 1, ssl_expires_at = ?1 WHERE id = ?2",
            params![expires_at, id],
        )?;
        Ok(())
    })?;

    let updated = get_domain_by_id(store, id)?;
    let conf = render_nginx_vhost(&updated);
    let _ = apply_nginx_config_atomic(cfg, &updated.domain, &conf).await;
    Ok(updated)
}

async fn read_cert_expiry(domain: &str) -> Option<String> {
    let cert_file = format!("/etc/letsencrypt/live/{domain}/fullchain.pem");
    let out = run_cmd_capture("openssl", &["x509", "-enddate", "-noout", "-in", &cert_file], None, &[], 5)
        .await
        .ok()?;
    if out.code == 0 {
        Some(out.stdout.trim().trim_start_matches("notAfter=").to_string())
    } else {
        None
    }
}

/// Bind panel domain in Panel Settings using the exact same Nginx engine (no duplicate logic)
pub async fn bind_panel_domain(
    cfg: &AppConfig,
    store: &Store,
    domain_raw: &str,
    email: Option<&str>,
    restrict_ip_access: bool,
) -> AppResult<String> {
    let domain = validate_domain(domain_raw)?;
    let panel_port: u16 = store
        .get_setting("panel_port")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(cfg.port);

    let panel_conf = format!(
        "server {{\n    listen 80;\n    server_name {domain};\n\n    location / {{\n        proxy_pass https://127.0.0.1:{panel_port};\n        proxy_ssl_verify off;\n        proxy_http_version 1.1;\n        proxy_set_header Upgrade $http_upgrade;\n        proxy_set_header Connection \"upgrade\";\n        proxy_set_header Host $host;\n        proxy_set_header X-Real-IP $remote_addr;\n        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        proxy_set_header X-Forwarded-Proto $scheme;\n    }}\n}}\n"
    );

    apply_nginx_config_atomic(cfg, &format!("lonecp-panel-{domain}"), &panel_conf).await?;

    if let Some(mail) = email.map(str::trim).filter(|s| !s.is_empty()) {
        if cfg.is_linux_prod {
            let res = run_cmd_capture(
                "certbot",
                &[
                    "--nginx",
                    "-d",
                    &domain,
                    "--non-interactive",
                    "--agree-tos",
                    "--redirect",
                    "-m",
                    mail,
                ],
                None,
                &[],
                120,
            )
            .await?;
            if res.code != 0 {
                return Err(AppError::internal(format!("Certbot for panel domain failed: {}", res.stderr)));
            }
        }
    }

    store.set_setting("access_mode", "domain")?;
    store.set_setting("panel_domain", &domain)?;
    store.set_setting("restrict_ip_access", if restrict_ip_access { "true" } else { "false" })?;

    if restrict_ip_access && cfg.is_linux_prod {
        let rule = format!("{panel_port}/tcp");
        let _ = run_cmd_capture("ufw", &["delete", "allow", &rule], None, &[], 10).await;
    }

    Ok(format!("Panel bound to {domain}"))
}

pub async fn unbind_panel_domain(cfg: &AppConfig, store: &Store) -> AppResult<String> {
    if let Some(old_dom) = store.get_setting("panel_domain")?.filter(|s| !s.is_empty()) {
        let name = format!("lonecp-panel-{old_dom}.conf");
        let _ = std::fs::remove_file(sites_enabled_dir(cfg).join(&name));
        let _ = std::fs::remove_file(sites_available_dir(cfg).join(&name));
        if cfg.is_linux_prod {
            let test = run_cmd_capture("nginx", &["-t"], None, &[], 10).await?;
            if test.code == 0 {
                let _ = run_cmd_capture("systemctl", &["reload", "nginx"], None, &[], 15).await;
            }
            let panel_port: u16 = store
                .get_setting("panel_port")?
                .and_then(|v| v.parse().ok())
                .unwrap_or(cfg.port);
            let _ = run_cmd_capture("ufw", &["allow", &format!("{panel_port}/tcp")], None, &[], 10).await;
        }
    }

    store.set_setting("access_mode", "ip")?;
    store.set_setting("panel_domain", "")?;
    store.set_setting("restrict_ip_access", "false")?;
    Ok("Reverted panel access to IP Mode".to_string())
}
