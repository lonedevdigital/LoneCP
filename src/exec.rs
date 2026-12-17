use chrono::Utc;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::broadcast;
use tokio::time::{timeout, Duration};

use crate::crypto::redact_secrets;
use crate::error::{AppError, AppResult};

const MAX_BUFFER_LINES: usize = 500;
const MAX_STREAMS: usize = 64;

#[derive(Clone)]
pub struct LogHub {
    streams: Arc<Mutex<HashMap<String, StreamChannel>>>,
}

struct StreamChannel {
    sender: broadcast::Sender<String>,
    recent: VecDeque<String>,
}

impl LogHub {
    pub fn new() -> Self {
        Self {
            streams: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn push_line(&self, stream_id: &str, line: String) {
        let stamped = if line.starts_with('[') && line.len() > 21 && line.as_bytes()[20] == b']' {
            line
        } else {
            format!("[{}] {}", Utc::now().format("%Y-%m-%d %H:%M:%S"), line)
        };

        if let Ok(mut guard) = self.streams.lock() {
            if guard.len() >= MAX_STREAMS && !guard.contains_key(stream_id) {
                if let Some(first_key) = guard.keys().next().cloned() {
                    guard.remove(&first_key);
                }
            }
            let entry = guard.entry(stream_id.to_string()).or_insert_with(|| {
                let (sender, _) = broadcast::channel(256);
                StreamChannel {
                    sender,
                    recent: VecDeque::with_capacity(MAX_BUFFER_LINES),
                }
            });
            if entry.recent.len() >= MAX_BUFFER_LINES {
                entry.recent.pop_front();
            }
            entry.recent.push_back(stamped.clone());
            let _ = entry.sender.send(stamped);
        }
    }

    pub fn subscribe(&self, stream_id: &str) -> (Vec<String>, broadcast::Receiver<String>) {
        let mut guard = self.streams.lock().expect("LogHub lock");
        let entry = guard.entry(stream_id.to_string()).or_insert_with(|| {
            let (sender, _) = broadcast::channel(256);
            StreamChannel {
                sender,
                recent: VecDeque::with_capacity(MAX_BUFFER_LINES),
            }
        });
        (entry.recent.iter().cloned().collect(), entry.sender.subscribe())
    }
}

pub struct CmdOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub async fn run_cmd_capture(
    bin: &str,
    args: &[&str],
    cwd: Option<&Path>,
    envs: &[(&str, &str)],
    timeout_secs: u64,
) -> AppResult<CmdOutput> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if bin == "git" {
        cmd.env("GIT_TERMINAL_PROMPT", "0");
    }

    let child = cmd
        .spawn()
        .map_err(|e| AppError::internal(format!("Failed to execute {bin}: {e}")))?;

    let output = timeout(Duration::from_secs(timeout_secs), child.wait_with_output())
        .await
        .map_err(|_| AppError::internal(format!("Command '{bin}' timed out after {timeout_secs}s")))?
        .map_err(|e| AppError::internal(format!("Command '{bin}' wait error: {e}")))?;

    Ok(CmdOutput {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    })
}

/// Runs a build/install command safely with low CPU priority (`nice -n 10` on Unix)
/// and process-group isolation so cancellation/timeout kills the full process tree
/// without ever affecting running Nginx/PM2/DB workloads.
pub async fn run_cmd_stream(
    bin: &str,
    args: &[String],
    cwd: Option<&Path>,
    envs: &[(String, String)],
    timeout_secs: u64,
    low_priority: bool,
    stream_id: &str,
    log_hub: &LogHub,
    log_file: Option<&Path>,
    secrets_to_redact: &[String],
    mut cancel_rx: Option<&mut tokio::sync::watch::Receiver<bool>>,
) -> AppResult<i32> {
    let mut cmd = if low_priority && cfg!(unix) {
        let mut c = Command::new("nice");
        c.arg("-n").arg("10").arg(bin).args(args);
        c
    } else {
        let mut c = Command::new(bin);
        c.args(args);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if bin == "git" {
        cmd.env("GIT_TERMINAL_PROMPT", "0");
    }

    #[cfg(unix)]
    unsafe {
        cmd.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::internal(format!("Failed to start {bin}: {e}")))?;

    let child_pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(128);

    if let Some(out) = stdout {
        let tx_out = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    let _ = tx_out.send(line).await;
                }
            }
        });
    }
    if let Some(err) = stderr {
        let tx_err = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    let _ = tx_err.send(line).await;
                }
            }
        });
    }
    drop(tx);

    let mut file_handle = if let Some(p) = log_file {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .ok()
    } else {
        None
    };

    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    let mut cancelled = false;
    let mut timed_out = false;

    loop {
        tokio::select! {
            maybe_line = rx.recv() => {
                match maybe_line {
                    Some(raw) => {
                        let clean = redact_secrets(&raw, secrets_to_redact);
                        let stamped = format!("[{}] {}", Utc::now().format("%Y-%m-%d %H:%M:%S"), clean);
                        log_hub.push_line(stream_id, stamped.clone());
                        if let Some(ref mut f) = file_handle {
                            use std::io::Write;
                            let _ = writeln!(f, "{stamped}");
                        }
                    }
                    None => break,
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                timed_out = true;
                break;
            }
            _ = async {
                if let Some(ref mut rx_c) = cancel_rx {
                    let _ = rx_c.changed().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                if cancel_rx.as_ref().map(|r| *r.borrow()).unwrap_or(false) {
                    cancelled = true;
                    break;
                }
            }
        }
    }

    if cancelled || timed_out {
        kill_process_tree(child_pid, &mut child).await;
        let msg = if cancelled {
            "Process cancelled by user"
        } else {
            "Process timed out and was terminated"
        };
        let stamped = format!("[{}] [ERR] {msg}", Utc::now().format("%Y-%m-%d %H:%M:%S"));
        log_hub.push_line(stream_id, stamped.clone());
        if let Some(ref mut f) = file_handle {
            use std::io::Write;
            let _ = writeln!(f, "{stamped}");
        }
        return Err(AppError::internal(msg));
    }

    let status = child.wait().await?;
    Ok(status.code().unwrap_or(-1))
}

async fn kill_process_tree(pid: Option<u32>, child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(p) = pid {
        unsafe {
            libc::killpg(p as libc::pid_t, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
    let _ = child.kill().await;
}

/// Safely split simple command lines without spawning `sh -c`
pub fn parse_safe_command_tokens(cmd_line: &str) -> AppResult<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;

    for ch in cmd_line.chars() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            ';' | '|' | '&' | '`' | '$' | '>' | '<' if !in_single && !in_double => {
                return Err(AppError::bad_request(
                    "Shell metacharacters (;, |, &, `, $, >, <) are not allowed in commands",
                ));
            }
            c => current.push(c),
        }
    }
    if in_single || in_double {
        return Err(AppError::bad_request("Unclosed quote in command"));
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    if tokens.is_empty() {
        return Err(AppError::bad_request("Command cannot be empty"));
    }
    if tokens[0].contains('=') {
        return Err(AppError::bad_request(
            "Do not put inline VAR=value in command; use the .env Manager instead",
        ));
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_tokenizer_blocks_shell_injection_and_inline_env() {
        assert_eq!(
            parse_safe_command_tokens("node dist/index.js --port 3000").unwrap(),
            vec!["node", "dist/index.js", "--port", "3000"]
        );
        assert!(parse_safe_command_tokens("npm start; rm -rf /").is_err());
        assert!(parse_safe_command_tokens("npm start && whoami").is_err());
        assert!(parse_safe_command_tokens("PORT=3001 node app.js").is_err());
    }
}
