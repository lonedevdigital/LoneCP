use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use crate::config::AppConfig;
use crate::crypto::{decrypt_secret, encrypt_secret, sha256_hex};
use crate::error::{AppError, AppResult};
use crate::exec::run_cmd_capture;
use crate::store::Store;

#[derive(Serialize, Deserialize)]
pub struct ExportBundle {
    pub version: String,
    pub exported_at: String,
    pub settings: BTreeMap<String, String>,
    pub domains: Vec<crate::store::DomainRecord>,
    pub cron_jobs: Vec<crate::store::CronJobRecord>,
}

pub fn export_encrypted_config(cfg: &AppConfig, store: &Store) -> AppResult<String> {
    let settings = store.get_all_settings()?;
    let domains = crate::nginx::list_domains(store)?;
    let cron_jobs = crate::firewall::list_cron_jobs(store)?;

    let bundle = ExportBundle {
        version: env!("CARGO_PKG_VERSION").to_string(),
        exported_at: chrono::Utc::now().to_rfc3339(),
        settings,
        domains,
        cron_jobs,
    };

    let json = serde_json::to_string_pretty(&bundle)
        .map_err(|_| AppError::internal("Failed to serialize config bundle"))?;
    encrypt_secret(&cfg.master_key, &json)
}

pub fn import_encrypted_config(cfg: &AppConfig, store: &Store, encrypted_blob: &str) -> AppResult<usize> {
    let json = decrypt_secret(&cfg.master_key, encrypted_blob)?;
    let bundle: ExportBundle = serde_json::from_str(&json)
        .map_err(|_| AppError::bad_request("Invalid or corrupted backup bundle"))?;

    let mut restored = 0usize;
    for (k, v) in bundle.settings {
        store.set_setting(&k, &v)?;
        restored += 1;
    }
    Ok(restored)
}

/// Zero-impact self-update for loneCP binary:
/// 1. Validates ELF header & SHA-256 (if supplied) on staged file `/opt/lonecp/lonecp.new`
/// 2. Verifies `--version` executes cleanly
/// 3. Atomically `rename()`s over current binary path (Linux keeps old inode mapped in RAM until restart)
/// 4. Restarts ONLY `lonecp.service` via systemd — Nginx, PM2, MariaDB, PostgreSQL, Redis stay 100% untouched!
pub async fn atomic_self_update(new_binary: &Path, expected_sha256: Option<&str>) -> AppResult<String> {
    if !new_binary.exists() {
        return Err(AppError::not_found("Staged binary not found"));
    }

    let bytes = std::fs::read(new_binary)?;
    if cfg!(target_os = "linux") && (bytes.len() < 4 || &bytes[0..4] != b"\x7fELF") {
        return Err(AppError::bad_request("Staged file is not a valid Linux ELF binary"));
    }

    if let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(AppError::bad_request(format!(
                "SHA-256 mismatch: expected {expected}, got {actual}"
            )));
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new_binary, std::fs::Permissions::from_mode(0o755))?;
    }

    // Smoke-test staged binary before swapping
    let check = run_cmd_capture(
        &new_binary.to_string_lossy(),
        &["version"],
        None,
        &[],
        5,
    )
    .await?;
    if check.code != 0 {
        return Err(AppError::bad_request(format!(
            "Staged binary failed '--version' check: {}",
            check.stderr
        )));
    }

    let current_exe = std::env::current_exe()?;
    std::fs::rename(new_binary, &current_exe)?;

    if cfg!(target_os = "linux") {
        // Detached restart of ONLY lonecp.service; live user apps are never touched
        let _ = run_cmd_capture("systemctl", &["restart", "--no-block", "lonecp"], None, &[], 10).await;
    }

    Ok(format!("loneCP updated cleanly to: {}", check.stdout.trim()))
}
