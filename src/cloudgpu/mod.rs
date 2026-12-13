//! Managed Cloud GPU SSH tunnel lifecycle, health probe, and session-bound chat target.

pub mod key;
pub mod process;
pub mod profile;

pub use profile::{default_profile, normalize_profile, parse_ssh_command, ssh_args, ssh_error, validate_profile, Profile, Snapshot};

use chrono::{Duration as ChronoDuration, Utc};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{broadcast, Mutex, RwLock};
use tokio::time::Instant;

struct Inner {
    profile: Profile,
    connected: bool,
    active: bool,
    state: String,
    session: String,
    error: String,
    model: String,
    context: i32,
    connected_at: Option<Instant>,
    retry_at: Option<i64>,
    generation: u64,
}

pub struct Manager {
    data_dir: String,
    config_path: PathBuf,
    known_hosts: PathBuf,
    inner: RwLock<Inner>,
    active_guard: Mutex<Option<process::ProcessGuard>>,
    tx: broadcast::Sender<Snapshot>,
}

impl Manager {
    pub fn new(data_dir: &str) -> Arc<Self> {
        let mut prof = default_profile();
        let config_path = Path::new(data_dir).join("cloud-gpu.json");
        let known_hosts = Path::new(data_dir).join("cloud-gpu-known-hosts");

        if let Ok(raw) = std::fs::read_to_string(&config_path) {
            let clean = raw.trim_start_matches('\u{feff}').trim();
            if !clean.is_empty() {
                if let Ok(mut parsed) = serde_json::from_str::<Profile>(clean) {
                    normalize_profile(&mut parsed);
                    if validate_profile(&parsed, false).is_ok() {
                        prof = parsed;
                    }
                }
            }
        }

        let (tx, _) = broadcast::channel(64);
        Arc::new(Self {
            data_dir: data_dir.to_string(),
            config_path,
            known_hosts,
            inner: RwLock::new(Inner {
                profile: prof,
                connected: false,
                active: false,
                state: "off".to_string(),
                session: String::new(),
                error: String::new(),
                model: String::new(),
                context: 0,
                connected_at: None,
                retry_at: None,
                generation: 0,
            }),
            active_guard: Mutex::new(None),
            tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Snapshot> {
        self.tx.subscribe()
    }

    fn persist_profile(&self, p: &Profile) -> Result<(), String> {
        if let Some(parent) = self.config_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let body = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
        let tmp = self.config_path.with_extension("json.tmp");
        std::fs::write(&tmp, format!("{}\n", body)).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if std::fs::rename(&tmp, &self.config_path).is_err() {
            std::fs::write(&self.config_path, format!("{}\n", body)).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(())
    }

    pub async fn snapshot(&self) -> Snapshot {
        let g = self.inner.read().await;
        self.build_snapshot(&g)
    }

    fn build_snapshot(&self, g: &Inner) -> Snapshot {
        let seconds = if g.connected {
            g.connected_at
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let (cost, reminder) = profile::estimate(
            g.profile.hourly_rate,
            g.profile.reminder_hours,
            seconds,
        );
        Snapshot {
            profile: g.profile.clone(),
            active: g.active,
            session: g.session.clone(),
            state: g.state.clone(),
            error: g.error.clone(),
            model: g.model.clone(),
            context: g.context,
            seconds,
            cost,
            reminder,
            retry_at: g.retry_at,
        }
    }

    async fn emit(&self) {
        let snap = self.snapshot().await;
        let _ = self.tx.send(snap);
    }

    pub async fn public_key(&self) -> Result<String, String> {
        let key_path = { self.inner.read().await.profile.key_path.clone() };
        tokio::task::spawn_blocking(move || key::public_key(&key_path))
            .await
            .map_err(|e| e.to_string())?
    }

    #[allow(dead_code)]
    pub async fn set_profile(&self, mut p: Profile) -> Result<Snapshot, String> {
        normalize_profile(&mut p);
        validate_profile(&p, false)?;
        self.persist_profile(&p)?;
        {
            let mut g = self.inner.write().await;
            g.profile = p;
        }
        self.emit().await;
        Ok(self.snapshot().await)
    }

    pub async fn connect(self: &Arc<Self>, raw_profile: Option<Profile>) -> Result<Snapshot, String> {
        let prof = match raw_profile {
            Some(mut p) => {
                normalize_profile(&mut p);
                validate_profile(&p, true)?;
                self.persist_profile(&p)?;
                p
            }
            None => {
                let p = self.inner.read().await.profile.clone();
                validate_profile(&p, true)?;
                p
            }
        };

        // Ensure SSH keypair exists before spawning tunnel
        let kp = prof.key_path.clone();
        tokio::task::spawn_blocking(move || key::public_key(&kp))
            .await
            .map_err(|e| e.to_string())??;

        let gen_id = {
            let mut g = self.inner.write().await;
            g.generation += 1;
            g.profile = prof.clone();
            g.connected = true;
            g.active = true;
            g.state = "connecting".to_string();
            g.session = generate_session_id();
            g.error.clear();
            g.model.clear();
            g.context = 0;
            g.connected_at = None;
            g.retry_at = None;
            g.generation
        };
        if let Some(mut old) = self.active_guard.lock().await.take() {
            old.kill_group();
        }
        self.emit().await;

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            mgr.supervise_loop(gen_id).await;
        });

        Ok(self.snapshot().await)
    }

    pub async fn select(&self, cloud: bool) -> Result<Snapshot, String> {
        {
            let mut g = self.inner.write().await;
            if cloud && g.state != "ready" {
                return Err("Connect a Cloud GPU tunnel before selecting it for chat.".to_string());
            }
            g.active = cloud && g.connected && g.state == "ready";
        }
        self.emit().await;
        Ok(self.snapshot().await)
    }

    pub async fn disconnect(&self) -> Snapshot {
        {
            let mut g = self.inner.write().await;
            g.generation += 1;
            g.connected = false;
            g.active = false;
            g.state = "off".to_string();
            g.session.clear();
            g.error.clear();
            g.model.clear();
            g.context = 0;
            g.connected_at = None;
            g.retry_at = None;
        }
        if let Some(mut guard) = self.active_guard.lock().await.take() {
            guard.kill_group();
        }
        self.emit().await;
        self.snapshot().await
    }

    pub async fn chat_target(&self, session_header: &str) -> Result<String, (u16, String)> {
        let g = self.inner.read().await;
        if !g.connected || !g.active || g.state != "ready" {
            return Err((
                409,
                "Cloud GPU tunnel is not connected and ready.".to_string(),
            ));
        }
        let sh = session_header.trim();
        if sh.is_empty()
            || g.session.is_empty()
            || !bool::from(sh.as_bytes().ct_eq(g.session.as_bytes()))
        {
            return Err((
                403,
                "Invalid or expired Cloud GPU chat session token.".to_string(),
            ));
        }
        Ok(format!("http://127.0.0.1:{}", g.profile.local_port))
    }

    async fn is_current(&self, gen_id: u64) -> bool {
        let g = self.inner.read().await;
        g.connected && g.generation == gen_id
    }

    async fn supervise_loop(self: Arc<Self>, gen_id: u64) {
        let mut backoff_secs = 2u64;
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(1500))
            .build()
            .unwrap_or_default();

        while self.is_current(gen_id).await {
            let prof = { self.inner.read().await.profile.clone() };
            let _ = std::fs::create_dir_all(&self.data_dir);
            let args = ssh_args(&prof, &self.known_hosts);

            {
                let mut g = self.inner.write().await;
                if !g.connected || g.generation != gen_id {
                    break;
                }
                g.state = "connecting".to_string();
                g.retry_at = None;
            }
            self.emit().await;

            let mut cmd = Command::new("ssh");
            cmd.args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            process::configure_command(&mut cmd);

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    {
                        let mut g = self.inner.write().await;
                        if g.generation == gen_id && g.connected {
                            g.state = "error".to_string();
                            g.error = format!("Failed to start ssh: {}", e);
                            g.retry_at = Some(
                                (Utc::now() + ChronoDuration::seconds(backoff_secs as i64)).timestamp(),
                            );
                        }
                    }
                    self.emit().await;
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(60);
                    continue;
                }
            };

            let guard = process::ProcessGuard::attach(&child);
            *self.active_guard.lock().await = Some(guard);

            let mut stderr_pipe = child.stderr.take();
            let stderr_buf = Arc::new(tokio::sync::Mutex::new(String::new()));
            let stderr_buf_bg = Arc::clone(&stderr_buf);
            let reader_handle = tokio::spawn(async move {
                if let Some(mut err) = stderr_pipe.take() {
                    let mut tmp = [0u8; 4096];
                    loop {
                        match err.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let mut s = stderr_buf_bg.lock().await;
                                if s.len() < 16384 {
                                    s.push_str(&String::from_utf8_lossy(&tmp[..n]));
                                }
                            }
                        }
                    }
                }
            });

            let base_url = format!("http://127.0.0.1:{}", prof.local_port);
            let mut marked_ready = false;

            loop {
                if !self.is_current(gen_id).await {
                    if let Some(mut g_kill) = self.active_guard.lock().await.take() {
                        g_kill.kill_group();
                    }
                    let _ = child.kill().await;
                    break;
                }

                // Check if ssh process exited
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let _ = reader_handle.await;
                        let stderr_str = stderr_buf.lock().await.clone();
                        let exit_desc = status.code().map(|c| format!("ssh exited with code {}", c));
                        let msg = ssh_error(&stderr_str, exit_desc.as_deref());
                        {
                            let mut g = self.inner.write().await;
                            if g.generation == gen_id && g.connected {
                                g.state = "error".to_string();
                                g.error = msg;
                                g.model.clear();
                                g.context = 0;
                                g.connected_at = None;
                                g.retry_at = Some(
                                    (Utc::now() + ChronoDuration::seconds(backoff_secs as i64)).timestamp(),
                                );
                            }
                        }
                        if let Some(mut old) = self.active_guard.lock().await.take() {
                            old.kill_group();
                        }
                        self.emit().await;
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }

                // Probe /v1/models
                let probe_ok = probe_remote(&client, &base_url).await;
                if let Some((model_id, ctx)) = probe_ok {
                    backoff_secs = 2;
                    let changed = {
                        let mut g = self.inner.write().await;
                        if g.generation != gen_id || !g.connected {
                            false
                        } else {
                            let prev_state = g.state.clone();
                            let prev_model = g.model.clone();
                            let prev_ctx = g.context;
                            g.state = "ready".to_string();
                            g.error.clear();
                            if g.connected_at.is_none() {
                                g.connected_at = Some(Instant::now());
                            }
                            if !model_id.is_empty() {
                                g.model = model_id;
                            }
                            if ctx > 0 {
                                g.context = ctx;
                            }
                            !marked_ready
                                || prev_state != "ready"
                                || prev_model != g.model
                                || prev_ctx != g.context
                        }
                    };
                    marked_ready = true;
                    if changed {
                        self.emit().await;
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                } else {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }

            if !self.is_current(gen_id).await {
                break;
            }
            tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
            backoff_secs = (backoff_secs * 2).min(60);
        }
    }
}

async fn probe_remote(client: &reqwest::Client, base_url: &str) -> Option<(String, i32)> {
    let models_url = format!("{}/v1/models", base_url);
    let resp = client.get(&models_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    let mut model_id = String::new();
    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        if let Some(first) = arr.first() {
            model_id = first
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
        }
    }

    let mut ctx = 0i32;
    let props_url = format!("{}/props", base_url);
    if let Ok(pr) = client.get(&props_url).send().await {
        if pr.status().is_success() {
            if let Ok(pv) = pr.json::<Value>().await {
                if let Some(c) = pv
                    .get("default_generation_settings")
                    .and_then(|v| v.get("n_ctx"))
                    .and_then(|v| v.as_i64())
                {
                    ctx = c as i32;
                }
            }
        }
    }
    Some((model_id, ctx))
}

fn generate_session_id() -> String {
    let mut raw = [0u8; 24];
    let _ = getrandom::fill(&mut raw);
    raw.iter().map(|b| format!("{:02x}", b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_chat_target_rejects_an_old_or_inactive_session() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::new(dir.path().to_str().unwrap());

        // Inactive rejects
        assert!(mgr.chat_target("anything").await.is_err());

        // Simulate ready state with current session token
        {
            let mut g = mgr.inner.write().await;
            g.connected = true;
            g.active = true;
            g.state = "ready".to_string();
            g.session = "current-session-token".to_string();
            g.profile.local_port = 9932;
        }
        assert!(mgr.chat_target("").await.is_err());
        assert!(mgr.chat_target("stale-session-token").await.is_err());
        let ok = mgr.chat_target("current-session-token").await.unwrap();
        assert_eq!(ok, "http://127.0.0.1:9932");
    }
}
