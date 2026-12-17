use axum::extract::ws::{Message, WebSocket};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde::Deserialize;
use std::io::{Read, Write};
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio::time::{Duration, Instant};

use crate::config::AppConfig;
use crate::files::resolve_safe_path;

const IDLE_TIMEOUT_SECS: u64 = 1800; // 30 minutes

#[derive(Deserialize)]
struct ControlMsg {
    #[serde(rename = "type")]
    msg_type: String,
    cols: Option<u16>,
    rows: Option<u16>,
}

pub async fn handle_terminal_ws(mut socket: WebSocket, cfg: AppConfig, cwd_raw: Option<String>) {
    let start_dir: PathBuf = match cwd_raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => resolve_safe_path(&cfg, raw, true).unwrap_or_else(|_| default_shell_dir(&cfg)),
        None => default_shell_dir(&cfg),
    };

    let pty_system = native_pty_system();
    let pair = match pty_system.openpty(PtySize {
        rows: 28,
        cols: 100,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(p) => p,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("\r\n[loneCP] Failed to allocate PTY: {e}\r\n").into()))
                .await;
            return;
        }
    };

    let mut cmd = if cfg!(unix) {
        let shell = if std::path::Path::new("/bin/bash").exists() {
            "/bin/bash"
        } else {
            "/bin/sh"
        };
        let mut c = CommandBuilder::new(shell);
        c.arg("-l");
        c.env("TERM", "xterm-256color");
        c.env("COLORTERM", "truecolor");
        c
    } else {
        let mut c = CommandBuilder::new("powershell.exe");
        c.arg("-NoLogo");
        c
    };
    cmd.cwd(&start_dir);

    let mut child = match pair.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("\r\n[loneCP] Failed to spawn shell: {e}\r\n").into()))
                .await;
            return;
        }
    };
    drop(pair.slave);

    let mut reader = match pair.master.try_clone_reader() {
        Ok(r) => r,
        Err(_) => return,
    };
    let mut writer = match pair.master.take_writer() {
        Ok(w) => w,
        Err(_) => return,
    };

    let (tx_out, mut rx_out) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx_out.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut last_activity = Instant::now();
    let mut idle_tick = tokio::time::interval(Duration::from_secs(15));

    loop {
        tokio::select! {
            maybe_bytes = rx_out.recv() => {
                match maybe_bytes {
                    Some(bytes) => {
                        last_activity = Instant::now();
                        if socket.send(Message::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
            maybe_ws = socket.recv() => {
                match maybe_ws {
                    Some(Ok(Message::Text(txt))) => {
                        last_activity = Instant::now();
                        if txt.starts_with('{') {
                            if let Ok(ctrl) = serde_json::from_str::<ControlMsg>(&txt) {
                                if ctrl.msg_type == "resize" {
                                    let cols = ctrl.cols.unwrap_or(100).clamp(20, 400);
                                    let rows = ctrl.rows.unwrap_or(28).clamp(5, 160);
                                    let _ = pair.master.resize(PtySize {
                                        rows,
                                        cols,
                                        pixel_width: 0,
                                        pixel_height: 0,
                                    });
                                    continue;
                                }
                            }
                        }
                        if writer.write_all(txt.as_bytes()).is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(bin))) => {
                        last_activity = Instant::now();
                        if writer.write_all(&bin).is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
            _ = idle_tick.tick() => {
                if last_activity.elapsed() > Duration::from_secs(IDLE_TIMEOUT_SECS) {
                    let _ = socket
                        .send(Message::Text("\r\n[loneCP] Terminal session closed due to inactivity.\r\n".into()))
                        .await;
                    break;
                }
            }
        }
    }

    // Guaranteed cleanup: kill shell child so zero zombie shells stay behind
    let _ = child.kill();
    let _ = child.wait();
}

fn default_shell_dir(cfg: &AppConfig) -> PathBuf {
    if cfg.is_linux_prod {
        PathBuf::from("/root")
    } else {
        cfg.apps_dir.clone()
    }
}
