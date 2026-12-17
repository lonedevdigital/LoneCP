use rcgen::{CertificateParams, DnType, KeyPair, SanType};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use crate::crypto::{load_or_create_master_key, set_owner_only_perms};
use crate::error::AppResult;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub log_dir: PathBuf,
    pub apps_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub db_path: PathBuf,
    pub master_key: [u8; 32],
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
    pub bind_ip: String,
    pub port: u16,
    pub tls_enabled: bool,
    pub is_linux_prod: bool,
    pub platform_label: String,
}

impl AppConfig {
    pub fn load(port_override: Option<u16>, bind_override: Option<String>, disable_tls: bool) -> AppResult<Self> {
        let is_linux = cfg!(target_os = "linux");
        let is_root = is_effective_root();
        let is_linux_prod = is_linux && is_root;
        let platform_label = if is_linux_prod {
            "Ubuntu/Debian Native".to_string()
        } else if is_linux {
            "Linux (Non-Root)".to_string()
        } else {
            format!("{} Host", std::env::consts::OS)
        };

        let (config_dir, data_dir, log_dir, apps_dir) = if let Ok(custom) = std::env::var("LONECP_DATA_DIR") {
            let base = PathBuf::from(custom);
            (base.join("etc"), base.join("lib"), base.join("log"), base.join("apps"))
        } else if is_linux_prod {
            (
                PathBuf::from("/etc/lonecp"),
                PathBuf::from("/var/lib/lonecp"),
                PathBuf::from("/var/log/lonecp"),
                PathBuf::from("/var/www/lonecp-apps"),
            )
        } else {
            let base = PathBuf::from("./lonecp-data");
            (base.join("etc"), base.join("lib"), base.join("log"), base.join("apps"))
        };

        let backups_dir = data_dir.join("backups");
        std::fs::create_dir_all(&config_dir)?;
        std::fs::create_dir_all(&data_dir)?;
        std::fs::create_dir_all(&log_dir)?;
        std::fs::create_dir_all(&apps_dir)?;
        std::fs::create_dir_all(&backups_dir)?;

        let master_key_path = config_dir.join("master.key");
        let master_key = load_or_create_master_key(&master_key_path)?;

        let cert_dir = config_dir.join("certs");
        std::fs::create_dir_all(&cert_dir)?;
        let cert_path = cert_dir.join("server.crt");
        let key_path = cert_dir.join("server.key");

        let tls_enabled = !disable_tls
            && std::env::var("LONECP_NO_TLS").map(|v| v != "1").unwrap_or(true);

        if tls_enabled && (!cert_path.exists() || !key_path.exists()) {
            generate_self_signed_cert(&cert_path, &key_path)?;
        }

        let port = port_override
            .or_else(|| std::env::var("LONECP_PORT").ok().and_then(|s| s.parse().ok()))
            .unwrap_or(8443);

        let bind_ip = bind_override
            .or_else(|| std::env::var("LONECP_BIND").ok())
            .unwrap_or_else(|| "0.0.0.0".to_string());

        Ok(Self {
            db_path: data_dir.join("lonecp.db"),
            data_dir,
            config_dir,
            log_dir,
            apps_dir,
            backups_dir,
            master_key,
            cert_path,
            key_path,
            bind_ip,
            port,
            tls_enabled,
            is_linux_prod,
            platform_label,
        })
    }
}

fn is_effective_root() -> bool {
    #[cfg(unix)]
    {
        // Avoid libc dependency by reading /proc/self/status Uid line on Linux
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    if let Some(euid) = rest.split_whitespace().nth(1) {
                        return euid == "0";
                    }
                }
            }
        }
        false
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub fn generate_self_signed_cert(cert_path: &Path, key_path: &Path) -> AppResult<()> {
    let mut params = CertificateParams::new(vec!["localhost".to_string()])
        .map_err(|e| crate::error::AppError::internal(format!("Cert params error: {e}")))?;

    params.distinguished_name.push(DnType::CommonName, "loneCP Self-Signed");
    params.distinguished_name.push(DnType::OrganizationName, "loneCP");
    params.subject_alt_names.push(SanType::IpAddress(IpAddr::from([127, 0, 0, 1])));

    // Include detected primary IPv4 address if available so IP-first HTTPS matches
    if let Some(ip) = detect_local_ipv4() {
        params.subject_alt_names.push(SanType::IpAddress(ip));
    }

    let key_pair = KeyPair::generate()
        .map_err(|e| crate::error::AppError::internal(format!("Keypair error: {e}")))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| crate::error::AppError::internal(format!("Self-sign error: {e}")))?;

    std::fs::write(cert_path, cert.pem())?;
    std::fs::write(key_path, key_pair.serialize_pem())?;
    set_owner_only_perms(key_path)?;
    Ok(())
}

pub fn detect_local_ipv4() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    let addr = socket.local_addr().ok()?;
    Some(addr.ip())
}
