use crate::platform::{arch_name, hide_tokio_command, os_name};
use chrono::Utc;
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use regex::Regex;
use serde::Serialize;
use std::fs::{self, File};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tar::Archive;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio::sync::watch;

fn re_try_cloudflare() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"https://[a-zA-Z0-9-]+\.trycloudflare\.com").unwrap())
}

fn re_jwt_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"eyJ[A-Za-z0-9_-]{20,}").unwrap())
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatus {
    pub state: String,
    pub mode: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub public_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stage: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub download_pct: f64,
    pub binary_installed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub started_at: String,
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

pub fn extract_tunnel_token(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if let Some(m) = re_jwt_token().find(s) {
        return m.as_str().to_string();
    }
    s.to_string()
}

pub fn cloudflared_asset_url() -> (&'static str, bool, &'static str) {
    let base = "https://github.com/cloudflare/cloudflared/releases/latest/download/";
    match os_name() {
        "windows" => (
            "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe",
            false,
            "cloudflared.exe",
        ),
        "darwin" => {
            if arch_name() == "arm64" {
                (
                    "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-darwin-arm64.tgz",
                    true,
                    "cloudflared",
                )
            } else {
                (
                    "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-darwin-amd64.tgz",
                    true,
                    "cloudflared",
                )
            }
        }
        _ => {
            let _ = base;
            if arch_name() == "arm64" {
                (
                    "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm64",
                    false,
                    "cloudflared",
                )
            } else {
                (
                    "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64",
                    false,
                    "cloudflared",
                )
            }
        }
    }
}

pub fn normalize_public_url(raw: &str) -> String {
    let s = raw.trim().trim_end_matches('/');
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        s.to_string()
    } else {
        format!("https://{s}")
    }
}

pub fn resolve_cloudflared_path(data_dir: &str) -> String {
    let (_, _, bin_name) = cloudflared_asset_url();
    if !data_dir.is_empty() {
        let managed = Path::new(data_dir).join("tunnel").join(bin_name);
        if let Ok(m) = fs::metadata(&managed) {
            if !m.is_dir() && m.len() > 1_048_576 {
                return managed.to_string_lossy().into_owned();
            }
        }
    }
    if let Ok(found) = which::which("cloudflared") {
        return found.to_string_lossy().into_owned();
    }
    String::new()
}

pub struct TunnelController {
    pub status: Mutex<TunnelStatus>,
    pub cancel_tx: Mutex<Option<watch::Sender<bool>>>,
}

impl TunnelController {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(TunnelStatus::default()),
            cancel_tx: Mutex::new(None),
        }
    }

    pub fn set_state(&self, f: impl FnOnce(&mut TunnelStatus)) {
        let mut g = self.status.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g);
    }

    pub fn get_status(&self, data_dir: &str, mode: &str) -> TunnelStatus {
        let mut ts = self.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
        ts.binary_installed = !resolve_cloudflared_path(data_dir).is_empty();
        if ts.state.is_empty() {
            ts.state = "stopped".into();
        }
        if ts.mode.is_empty() {
            ts.mode = mode.into();
        }
        ts
    }

    pub fn stop(&self, data_dir: &str, mode: &str) {
        if let Some(tx) = self.cancel_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(true);
        }
        let bin_ok = !resolve_cloudflared_path(data_dir).is_empty();
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = TunnelStatus {
            state: "stopped".into(),
            mode: mode.into(),
            binary_installed: bin_ok,
            ..Default::default()
        };
    }
}

pub async fn ensure_cloudflared(
    data_dir: &str,
    ctrl: &TunnelController,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<String, String> {
    let existing = resolve_cloudflared_path(data_dir);
    if !existing.is_empty() {
        return Ok(existing);
    }

    let (asset_url, is_tgz, bin_name) = cloudflared_asset_url();
    let dir = Path::new(data_dir).join("tunnel");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(bin_name);

    ctrl.set_state(|ts| {
        ts.state = "downloading".into();
        ts.stage = "Downloading official Cloudflare Tunnel client (one-time ~35 MB)…".into();
        ts.download_pct = 1.0;
        ts.error.clear();
    });

    let cli = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap();
    let resp = cli
        .get(asset_url)
        .header("User-Agent", "ForgeLlama-Studio/2.0")
        .send()
        .await
        .map_err(|e| format!("failed to download cloudflared: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "cloudflared download returned HTTP {}",
            resp.status().as_u16()
        ));
    }

    let tmp_path = Path::new(data_dir)
        .join("tunnel")
        .join(format!("{bin_name}.download"));
    let _ = fs::remove_file(&tmp_path);
    let mut out = tokio::fs::File::create(&tmp_path)
        .await
        .map_err(|e| e.to_string())?;

    let total = resp.content_length().unwrap_or(0);
    let mut written: u64 = 0;
    let mut stream = resp.bytes_stream();
    let mut last_tick = Instant::now();
    while let Some(item) = stream.next().await {
        if *cancel_rx.borrow() {
            drop(out);
            let _ = fs::remove_file(&tmp_path);
            return Err("cancelled".into());
        }
        let chunk = item.map_err(|e| e.to_string())?;
        if let Err(e) = out.write_all(&chunk).await {
            drop(out);
            let _ = fs::remove_file(&tmp_path);
            return Err(e.to_string());
        }
        written += chunk.len() as u64;
        if total > 0 && last_tick.elapsed() >= Duration::from_millis(150) {
            last_tick = Instant::now();
            let pct = (written as f64 * 100.0) / (total as f64);
            ctrl.set_state(|ts| {
                ts.download_pct = pct;
                ts.stage = format!(
                    "Downloading Cloudflare Tunnel client ({:.1} / {:.1} MB)…",
                    written as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0
                );
            });
        }
    }
    out.flush().await.map_err(|e| e.to_string())?;
    drop(out);

    if is_tgz {
        ctrl.set_state(|ts| {
            ts.download_pct = 98.0;
            ts.stage = "Extracting Cloudflare Tunnel client…".into();
        });
        let tp_c = tmp_path.clone();
        let dp_c = dest.clone();
        let ext = tokio::task::spawn_blocking(move || extract_cloudflared_tgz(&tp_c, &dp_c))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let _ = fs::remove_file(&tmp_path);
        ext?;
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(m) = fs::metadata(&tmp_path) {
                let mut perm = m.permissions();
                perm.set_mode(0o755);
                let _ = fs::set_permissions(&tmp_path, perm);
            }
        }
        let _ = fs::remove_file(&dest);
        if let Err(e) = fs::rename(&tmp_path, &dest) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.to_string());
        }
    }

    ctrl.set_state(|ts| {
        ts.binary_installed = true;
        ts.download_pct = 100.0;
    });
    Ok(dest.to_string_lossy().into_owned())
}

fn extract_cloudflared_tgz(tgz_path: &Path, dest_path: &Path) -> Result<(), String> {
    let f = File::open(tgz_path).map_err(|e| e.to_string())?;
    let gz = GzDecoder::new(f);
    let mut tr = Archive::new(gz);
    for entry_res in tr.entries().map_err(|e| e.to_string())? {
        let mut entry = entry_res.map_err(|e| e.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let p = entry.path().map_err(|e| e.to_string())?.into_owned();
        let base = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if base == "cloudflared" || base == "cloudflared.exe" {
            let tmp = Path::new(&format!("{}.extract", dest_path.to_string_lossy())).to_path_buf();
            let mut out = File::create(&tmp).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            drop(out);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(m) = fs::metadata(&tmp) {
                    let mut perm = m.permissions();
                    perm.set_mode(0o755);
                    let _ = fs::set_permissions(&tmp, perm);
                }
            }
            let _ = fs::remove_file(dest_path);
            return fs::rename(&tmp, dest_path).map_err(|e| e.to_string());
        }
    }
    Err("cloudflared binary not found in archive".into())
}

pub async fn run_tunnel_loop<F>(
    data_dir: String,
    ctrl: Arc<TunnelController>,
    mut cancel_rx: watch::Receiver<bool>,
    mode: String,
    token: String,
    custom_host: String,
    port: u16,
    on_change: F,
) where
    F: Fn() + Send + Sync + 'static,
{
    let bin_path = match ensure_cloudflared(&data_dir, &ctrl, &cancel_rx).await {
        Ok(b) => b,
        Err(e) => {
            if *cancel_rx.borrow() {
                return;
            }
            ctrl.set_state(|ts| {
                ts.state = "error".into();
                ts.stage.clear();
                ts.error = e;
            });
            on_change();
            return;
        }
    };

    ctrl.set_state(|ts| {
        ts.state = "starting".into();
        ts.stage = "Connecting to Cloudflare global edge…".into();
        ts.error.clear();
        ts.binary_installed = true;
    });

    let mut cmd = TokioCommand::new(&bin_path);
    if mode == "token" {
        cmd.args(["tunnel", "--no-autoupdate", "run"])
            .env("TUNNEL_TOKEN", &token);
    } else {
        cmd.args([
            "tunnel",
            "--url",
            &format!("http://127.0.0.1:{port}"),
            "--no-autoupdate",
        ]);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_tokio_command(&mut cmd);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            ctrl.set_state(|ts| {
                ts.state = "error".into();
                ts.stage.clear();
                ts.error = format!("failed to launch cloudflared: {e}");
            });
            on_change();
            return;
        }
    };

    let last_err_line = Arc::new(Mutex::new(String::new()));
    let on_change_arc = Arc::new(on_change);

    let spawn_scanner = |pipe: Option<tokio::process::ChildStdout>| pipe;
    let _ = spawn_scanner;

    let stdout_task = child.stdout.take().map(|out| {
        let ctrl_c = Arc::clone(&ctrl);
        let err_c = Arc::clone(&last_err_line);
        let mode_c = mode.clone();
        let custom_c = custom_host.clone();
        let cb = Arc::clone(&on_change_arc);
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                handle_tunnel_line(&line, &mode_c, &custom_c, &ctrl_c, &err_c, &*cb);
            }
        })
    });

    let stderr_task = child.stderr.take().map(|err_pipe| {
        let ctrl_c = Arc::clone(&ctrl);
        let err_c = Arc::clone(&last_err_line);
        let mode_c = mode.clone();
        let custom_c = custom_host.clone();
        let cb = Arc::clone(&on_change_arc);
        tokio::spawn(async move {
            let mut lines = BufReader::new(err_pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                handle_tunnel_line(&line, &mode_c, &custom_c, &ctrl_c, &err_c, &*cb);
            }
        })
    });

    let wait_status = tokio::select! {
        _ = cancel_rx.changed() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            if let Some(t) = stdout_task { let _ = t.await; }
            if let Some(t) = stderr_task { let _ = t.await; }
            return;
        }
        res = child.wait() => res
    };

    if let Some(t) = stdout_task {
        let _ = t.await;
    }
    if let Some(t) = stderr_task {
        let _ = t.await;
    }
    if *cancel_rx.borrow() {
        return;
    }

    let detail = last_err_line
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let err_text = if !detail.is_empty() {
        detail
    } else if let Err(e) = wait_status {
        e.to_string()
    } else {
        "Cloudflare Tunnel exited unexpectedly".into()
    };

    ctrl.set_state(|ts| {
        ts.state = "error".into();
        ts.public_url.clear();
        ts.stage.clear();
        ts.error = err_text;
    });
    on_change_arc();
}

fn handle_tunnel_line(
    line: &str,
    mode: &str,
    custom_host: &str,
    ctrl: &TunnelController,
    last_err: &Mutex<String>,
    on_change: &dyn Fn(),
) {
    let low = line.to_lowercase();
    if low.contains("err") || low.contains("failed") {
        *last_err.lock().unwrap_or_else(|e| e.into_inner()) = line.trim().to_string();
    }
    if mode == "quick" {
        if let Some(m) = re_try_cloudflare().find(line) {
            let url = m.as_str().to_string();
            ctrl.set_state(|ts| {
                ts.state = "online".into();
                ts.public_url = url;
                ts.stage = "Encrypted HTTPS tunnel active".into();
                ts.error.clear();
                if ts.started_at.is_empty() {
                    ts.started_at = Utc::now().to_rfc3339();
                }
            });
            on_change();
        }
    } else if low.contains("registered tunnel connection")
        || low.contains("updated to new configuration")
    {
        ctrl.set_state(|ts| {
            ts.state = "online".into();
            if !custom_host.is_empty() {
                ts.public_url = custom_host.to_string();
            }
            ts.stage = "Permanent Cloudflare Named Tunnel connected".into();
            ts.error.clear();
            if ts.started_at.is_empty() {
                ts.started_at = Utc::now().to_rfc3339();
            }
        });
        on_change();
    }
}
