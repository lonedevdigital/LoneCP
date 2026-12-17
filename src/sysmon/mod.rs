use serde::Serialize;
use std::sync::Mutex;
use sysinfo::{Disks, Networks, System};

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::exec::run_cmd_capture;

#[derive(Debug, Clone, Serialize)]
pub struct SystemMetrics {
    pub timestamp: String,
    pub cpu_percent: f32,
    pub cpu_cores: usize,
    pub load_avg: [f64; 3],
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub ram_percent: f32,
    pub swap_used_bytes: u64,
    pub swap_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub disk_percent: f32,
    pub disk_alert: bool,
    pub net_rx_bytes_sec: u64,
    pub net_tx_bytes_sec: u64,
    pub uptime_secs: u64,
    pub hostname: String,
    pub os_name: String,
    pub kernel: String,
    pub local_ip: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatus {
    pub name: String,
    pub unit: String,
    pub active: bool,
    pub installed: bool,
    pub status_text: String,
}

pub struct SysMon {
    sys: Mutex<System>,
    networks: Mutex<Networks>,
    disks: Mutex<Disks>,
    local_ip: String,
}

impl SysMon {
    pub fn new() -> Self {
        let mut sys = System::new_all();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let networks = Networks::new_with_refreshed_list();
        let disks = Disks::new_with_refreshed_list();
        let local_ip = crate::config::detect_local_ipv4()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".to_string());

        Self {
            sys: Mutex::new(sys),
            networks: Mutex::new(networks),
            disks: Mutex::new(disks),
            local_ip,
        }
    }

    pub fn snapshot(&self) -> SystemMetrics {
        let mut sys = self.sys.lock().expect("sys lock");
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let cpu_percent = sys.global_cpu_usage();
        let cpu_cores = sys.cpus().len().max(1);
        let load = System::load_average();
        let ram_total = sys.total_memory();
        let ram_used = sys.used_memory();
        let ram_percent = if ram_total > 0 {
            (ram_used as f32 / ram_total as f32) * 100.0
        } else {
            0.0
        };
        let swap_total = sys.total_swap();
        let swap_used = sys.used_swap();

        let mut disks = self.disks.lock().expect("disks lock");
        disks.refresh(true);
        let (mut disk_used, mut disk_total) = (0u64, 0u64);
        // Prefer root mount '/' on Linux, or largest/primary disk
        if let Some(root) = disks
            .iter()
            .find(|d| d.mount_point().to_string_lossy() == "/")
            .or_else(|| disks.iter().next())
        {
            disk_total = root.total_space();
            disk_used = disk_total.saturating_sub(root.available_space());
        }
        let disk_percent = if disk_total > 0 {
            (disk_used as f32 / disk_total as f32) * 100.0
        } else {
            0.0
        };

        let mut nets = self.networks.lock().expect("nets lock");
        nets.refresh(true);
        let mut rx_sec = 0u64;
        let mut tx_sec = 0u64;
        for (name, data) in nets.iter() {
            if name == "lo" {
                continue;
            }
            rx_sec = rx_sec.saturating_add(data.received());
            tx_sec = tx_sec.saturating_add(data.transmitted());
        }

        let hostname = System::host_name().unwrap_or_else(|| "lone-server".to_string());
        let os_name = System::long_os_version().unwrap_or_else(|| std::env::consts::OS.to_string());
        let kernel = System::kernel_version().unwrap_or_else(|| "unknown".to_string());

        SystemMetrics {
            timestamp: chrono::Utc::now().to_rfc3339(),
            cpu_percent: (cpu_percent * 10.0).round() / 10.0,
            cpu_cores,
            load_avg: [
                (load.one * 100.0).round() / 100.0,
                (load.five * 100.0).round() / 100.0,
                (load.fifteen * 100.0).round() / 100.0,
            ],
            ram_used_bytes: ram_used,
            ram_total_bytes: ram_total,
            ram_percent: (ram_percent * 10.0).round() / 10.0,
            swap_used_bytes: swap_used,
            swap_total_bytes: swap_total,
            disk_used_bytes: disk_used,
            disk_total_bytes: disk_total,
            disk_percent: (disk_percent * 10.0).round() / 10.0,
            disk_alert: disk_percent >= 85.0,
            net_rx_bytes_sec: rx_sec,
            net_tx_bytes_sec: tx_sec,
            uptime_secs: System::uptime(),
            hostname,
            os_name,
            kernel,
            local_ip: self.local_ip.clone(),
        }
    }

    /// Pre-flight OOM check before running heavy build tasks (npm run build, etc.)
    pub fn available_memory_mb(&self) -> u64 {
        let mut sys = self.sys.lock().expect("sys lock");
        sys.refresh_memory();
        let free_ram = sys.available_memory();
        let free_swap = sys.free_swap();
        (free_ram.saturating_add(free_swap)) / (1024 * 1024)
    }
}

const MANAGED_SERVICES: &[(&str, &str)] = &[
    ("Nginx", "nginx"),
    ("MariaDB", "mariadb"),
    ("PostgreSQL", "postgresql"),
    ("Redis", "redis-server"),
    ("PHP 8.3 FPM", "php8.3-fpm"),
    ("PHP 8.2 FPM", "php8.2-fpm"),
    ("UFW Firewall", "ufw"),
];

pub async fn get_services_status(_cfg: &AppConfig) -> Vec<ServiceStatus> {
    if !cfg!(target_os = "linux") {
        return MANAGED_SERVICES
            .iter()
            .map(|(name, unit)| ServiceStatus {
                name: (*name).to_string(),
                unit: (*unit).to_string(),
                active: false,
                installed: false,
                status_text: "linux systemd required".to_string(),
            })
            .collect();
    }

    let mut out = Vec::with_capacity(MANAGED_SERVICES.len());
    for (name, unit) in MANAGED_SERVICES {
        let (active, status_text) = if *unit == "ufw" {
            match run_cmd_capture("ufw", &["status"], None, &[], 5).await {
                Ok(o) if o.code == 0 => {
                    let is_act = o.stdout.lines().any(|l| l.contains("Status: active"));
                    (is_act, if is_act { "active".to_string() } else { "inactive".to_string() })
                }
                _ => (false, "inactive".to_string()),
            }
        } else {
            let active_res = run_cmd_capture("systemctl", &["is-active", unit], None, &[], 5).await;
            match active_res {
                Ok(o) => {
                    let txt = o.stdout.trim().to_string();
                    let is_act = o.code == 0 && txt == "active";
                    (is_act, if txt.is_empty() { "inactive".to_string() } else { txt })
                }
                Err(_) => (false, "unknown".to_string()),
            }
        };

        let unit_file = format!("/lib/systemd/system/{unit}.service");
        let etc_unit = format!("/etc/systemd/system/{unit}.service");
        let installed = std::path::Path::new(&unit_file).exists()
            || std::path::Path::new(&etc_unit).exists()
            || active;

        out.push(ServiceStatus {
            name: (*name).to_string(),
            unit: (*unit).to_string(),
            active,
            installed,
            status_text,
        });
    }
    out
}

pub async fn control_service(cfg: &AppConfig, unit: &str, action: &str) -> AppResult<String> {
    let allowed_unit = MANAGED_SERVICES.iter().any(|(_, u)| *u == unit);
    if !allowed_unit {
        return Err(AppError::bad_request("Unsupported service unit"));
    }
    if !matches!(action, "start" | "stop" | "restart" | "reload") {
        return Err(AppError::bad_request("Invalid service action"));
    }
    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("Systemd service control requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to control systemd services"));
    }

    // Validate Nginx config before reload/restart so live sites never go down
    if unit == "nginx" && matches!(action, "restart" | "reload") {
        let test = run_cmd_capture("nginx", &["-t"], None, &[], 10).await?;
        if test.code != 0 {
            return Err(AppError::bad_request(format!(
                "nginx -t failed, aborting {action}: {}",
                test.stderr.trim()
            )));
        }
    }

    let out = run_cmd_capture("systemctl", &[action, unit], None, &[], 20).await?;
    if out.code != 0 {
        return Err(AppError::internal(format!(
            "systemctl {action} {unit} failed: {}",
            out.stderr.trim()
        )));
    }
    Ok(format!("Service {unit} {action}ed successfully"))
}

pub async fn configure_swapfile(cfg: &AppConfig, size_mb: u64) -> AppResult<String> {
    if !(256..=16384).contains(&size_mb) {
        return Err(AppError::bad_request("Swap size must be between 256 MB and 16384 MB"));
    }
    if !cfg!(target_os = "linux") {
        return Err(AppError::bad_request("Swapfile management requires Ubuntu/Debian Linux"));
    }
    if !cfg.is_linux_prod {
        return Err(AppError::forbidden("Root privileges are required to configure swapfile"));
    }

    let swap_path = "/swapfile-lonecp";
    let _ = run_cmd_capture("swapoff", &[swap_path], None, &[], 15).await;
    let _ = tokio::fs::remove_file(swap_path).await;

    let count_arg = format!("count={size_mb}");
    let of_arg = format!("of={swap_path}");
    let dd = run_cmd_capture(
        "dd",
        &["if=/dev/zero", &of_arg, "bs=1M", &count_arg, "status=none"],
        None,
        &[],
        120,
    )
    .await?;
    if dd.code != 0 {
        return Err(AppError::internal(format!("Failed to allocate swapfile: {}", dd.stderr)));
    }

    crate::crypto::set_owner_only_perms(std::path::Path::new(swap_path))?;

    let mk = run_cmd_capture("mkswap", &[swap_path], None, &[], 20).await?;
    if mk.code != 0 {
        return Err(AppError::internal(format!("mkswap failed: {}", mk.stderr)));
    }

    let on = run_cmd_capture("swapon", &[swap_path], None, &[], 20).await?;
    if on.code != 0 {
        return Err(AppError::internal(format!("swapon failed: {}", on.stderr)));
    }

    // Persist in /etc/fstab if not present
    if let Ok(fstab) = tokio::fs::read_to_string("/etc/fstab").await {
        if !fstab.contains(swap_path) {
            let new_fstab = format!("{fstab}\n{swap_path} none swap sw 0 0\n");
            let _ = tokio::fs::write("/etc/fstab", new_fstab).await;
        }
    }

    Ok(format!("Configured {size_mb} MB swapfile at {swap_path}"))
}
