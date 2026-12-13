pub mod netinfo;
pub mod tunnel;

use crate::config;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::Response;
use axum::Router;
use chrono::Utc;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tunnel::{
    extract_tunnel_token, normalize_public_url, run_tunnel_loop, TunnelController, TunnelStatus,
};

pub const DEFAULT_GATEWAY_PORT: u16 = 9940;
const MAX_RECENT_TRAFFIC: usize = 30;
const MAX_AUTH_FAILURES_MIN: usize = 12;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct APIKey {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub secret: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub last_used_at: String,
    #[serde(rename = "lastClientIP", skip_serializing_if = "String::is_empty", default)]
    pub last_client_ip: String,
    pub total_requests: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConfig {
    pub enabled: bool,
    pub port: u16,
    pub bind_lan: bool,
    pub auto_wake_server: bool,
    pub prevent_sleep: bool,
    pub rate_limit_rpm: usize,
    pub tunnel_mode: String,
    pub tunnel_token: String,
    pub custom_hostname: String,
    pub auto_tunnel: bool,
    pub keys: Vec<APIKey>,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: DEFAULT_GATEWAY_PORT,
            bind_lan: false,
            auto_wake_server: true,
            prevent_sleep: true,
            rate_limit_rpm: 60,
            tunnel_mode: "quick".into(),
            tunnel_token: String::new(),
            custom_hostname: String::new(),
            auto_tunnel: false,
            keys: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestRecord {
    pub timestamp: String,
    pub key_name: String,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub tokens: i64,
    pub duration_ms: i64,
    #[serde(rename = "clientIP")]
    pub client_ip: String,
}

#[derive(Debug, Clone, Default)]
pub struct ModelRuntimeInfo {
    pub llama_port: u16,
    pub model_id: String,
    pub ready: bool,
    pub cloud: bool,
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub struct Callbacks {
    pub model_info: Arc<dyn Fn() -> BoxFuture<'static, ModelRuntimeInfo> + Send + Sync>,
    pub ensure_server_ready: Arc<dyn Fn() -> BoxFuture<'static, Result<(), String>> + Send + Sync>,
    pub on_state_change: Arc<dyn Fn(bool) + Send + Sync>,
    pub remote_chat_html: &'static [u8],
    pub logo_png: &'static [u8],
    pub logo_ico: &'static [u8],
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactSummary {
    pub enabled: bool,
    pub listening: bool,
    pub port: u16,
    pub bind_lan: bool,
    pub auto_wake: bool,
    pub prevent_sleep: bool,
    pub tunnel_state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tunnel_stage: String,
    #[serde(skip_serializing_if = "is_zero_f64")]
    pub tunnel_pct: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub public_url: String,
    #[serde(rename = "activeBaseUrl")]
    pub active_base_url: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lan_urls: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tailscale_urls: Vec<String>,
    pub key_count: usize,
    pub total_requests: i64,
    pub total_tokens: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub listen_error: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailedStatus {
    pub enabled: bool,
    pub listening: bool,
    pub port: u16,
    pub bind_lan: bool,
    pub auto_wake_server: bool,
    pub prevent_sleep: bool,
    pub rate_limit_rpm: usize,
    pub tunnel_mode: String,
    pub has_tunnel_token: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tunnel_token_masked: String,
    pub custom_hostname: String,
    pub auto_tunnel: bool,
    pub tunnel: TunnelStatus,
    pub local_url: String,
    #[serde(rename = "activeBaseUrl")]
    pub active_base_url: String,
    pub lan_urls: Vec<String>,
    pub tailscale_urls: Vec<String>,
    pub keys: Vec<APIKey>,
    pub recent_requests: Vec<RequestRecord>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub listen_error: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPatch {
    pub enabled: Option<bool>,
    pub port: Option<u16>,
    pub bind_lan: Option<bool>,
    pub auto_wake_server: Option<bool>,
    pub prevent_sleep: Option<bool>,
    pub rate_limit_rpm: Option<usize>,
    pub tunnel_mode: Option<String>,
    pub tunnel_token: Option<String>,
    pub custom_hostname: Option<String>,
    pub auto_tunnel: Option<bool>,
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

fn is_reserved_port(p: u16) -> bool {
    p == 9931 || p == 18434 || p == 18765
}

fn new_api_key(name: &str) -> APIKey {
    let trimmed = if name.trim().is_empty() {
        "Personal API Key"
    } else {
        name.trim()
    };
    let secret = format!("sk-forge-{}", random_alpha_num(32));
    let id = format!("key-{}", random_alpha_num(10));
    let prefix = mask_secret(&secret);
    APIKey {
        id,
        name: trimmed.to_string(),
        prefix,
        secret,
        created_at: Utc::now().to_rfc3339(),
        ..Default::default()
    }
}

fn mask_secret(sec: &str) -> String {
    if sec.len() <= 16 {
        sec.to_string()
    } else {
        format!("{}...{}", &sec[..13], &sec[sec.len() - 4..])
    }
}

fn random_alpha_num(n: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rb = vec![0u8; n];
    if getrandom::fill(&mut rb).is_err() {
        let mut ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678_9ABC_DEF0);
        for slot in &mut rb {
            ns ^= ns << 13;
            ns ^= ns >> 7;
            ns ^= ns << 17;
            *slot = (ns & 0xFF) as u8;
        }
    }
    rb.into_iter()
        .map(|b| ALPHABET[(b as usize) % ALPHABET.len()] as char)
        .collect()
}

struct NetCache {
    checked_at: Option<Instant>,
    lan: Vec<String>,
    ts: Vec<String>,
}

struct StateInner {
    cfg: GatewayConfig,
    server_stop_tx: Option<watch::Sender<bool>>,
    listening: bool,
    active_port: u16,
    active_bind: String,
    listen_err: String,
    traffic: Vec<RequestRecord>,
    auth_fails: HashMap<String, Vec<Instant>>,
    key_req_times: HashMap<String, Vec<Instant>>,
    last_save_at: Option<Instant>,
}

pub struct Manager {
    data_dir: String,
    cb: Callbacks,
    inner: RwLock<StateInner>,
    net_cache: Mutex<NetCache>,
    tunnel: Arc<TunnelController>,
    upstream_client: reqwest::Client,
}

impl Manager {
    pub fn new(data_dir: &str, cb: Callbacks) -> Arc<Self> {
        let upstream_client = reqwest::Client::builder()
            .no_gzip()
            .no_deflate()
            .connect_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(16)
            .build()
            .unwrap();
        let mgr = Arc::new(Self {
            data_dir: data_dir.to_string(),
            cb,
            inner: RwLock::new(StateInner {
                cfg: GatewayConfig::default(),
                server_stop_tx: None,
                listening: false,
                active_port: 0,
                active_bind: String::new(),
                listen_err: String::new(),
                traffic: Vec::new(),
                auth_fails: HashMap::new(),
                key_req_times: HashMap::new(),
                last_save_at: None,
            }),
            net_cache: Mutex::new(NetCache {
                checked_at: None,
                lan: Vec::new(),
                ts: Vec::new(),
            }),
            tunnel: Arc::new(TunnelController::new()),
            upstream_client,
        });
        mgr.load_config();
        mgr
    }

    fn config_path(&self) -> String {
        Path::new(&self.data_dir)
            .join("gateway.json")
            .to_string_lossy()
            .into_owned()
    }

    fn load_config(&self) {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let mut cfg = GatewayConfig::default();
        let path = self.config_path();
        let read_res = std::fs::read(&path);
        if let Ok(ref raw) = read_res {
            if let Ok(loaded) = serde_json::from_slice::<GatewayConfig>(config::trim_bom(raw)) {
                cfg = loaded;
            }
        }
        if cfg.port == 0 || is_reserved_port(cfg.port) {
            cfg.port = DEFAULT_GATEWAY_PORT;
        }
        if cfg.tunnel_mode != "token" {
            cfg.tunnel_mode = "quick".into();
        }
        let mut created_key = false;
        if cfg.keys.is_empty() {
            cfg.keys.push(new_api_key("Personal Master Key"));
            created_key = true;
        }
        guard.cfg = cfg;
        if read_res.is_err() || created_key {
            let _ = self.save_locked(&mut guard);
        }
    }

    fn save_locked(&self, guard: &mut StateInner) -> Result<(), String> {
        if self.data_dir.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.data_dir).map_err(|e| e.to_string())?;
        let data = serde_json::to_vec_pretty(&guard.cfg).map_err(|e| e.to_string())?;
        let p = Path::new(&self.config_path()).to_path_buf();
        let tmp = Path::new(&format!("{}.tmp", p.to_string_lossy())).to_path_buf();
        config::write_private_file(&tmp, &data).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&p);
        if std::fs::rename(&tmp, &p).is_err() {
            config::write_private_file(&p, &data).map_err(|e| e.to_string())?;
        }
        guard.last_save_at = Some(Instant::now());
        Ok(())
    }

    pub async fn start(self: &Arc<Self>) {
        let (enabled, auto_tunnel) = {
            let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
            (g.cfg.enabled, g.cfg.auto_tunnel)
        };
        if enabled {
            let _ = self.ensure_listening().await;
        }
        if auto_tunnel {
            let me = Arc::clone(self);
            tokio::spawn(async move {
                let _ = me.start_tunnel().await;
            });
        }
        self.notify_state_change();
    }

    pub fn stop(&self) {
        self.stop_tunnel();
        self.stop_listener();
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let _ = self.save_locked(&mut g);
        drop(g);
        (self.cb.on_state_change)(false);
    }

    pub fn active_port(&self) -> u16 {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .active_port
    }

    fn cfg_port(&self) -> u16 {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .cfg
            .port
    }

    fn get_tunnel_mode(&self) -> String {
        let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if g.cfg.tunnel_mode == "token" {
            "token".into()
        } else {
            "quick".into()
        }
    }

    pub fn should_prevent_sleep(&self) -> bool {
        let (prevent, lan_active) = {
            let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
            (g.cfg.prevent_sleep, g.cfg.enabled && g.cfg.bind_lan && g.listening)
        };
        if !prevent {
            return false;
        }
        let ts = self.tunnel.get_status(&self.data_dir, &self.get_tunnel_mode());
        let tunnel_active =
            ts.state == "online" || ts.state == "starting" || ts.state == "downloading";
        lan_active || tunnel_active
    }

    fn notify_state_change(&self) {
        (self.cb.on_state_change)(self.should_prevent_sleep());
    }

    pub async fn ensure_listening(self: &Arc<Self>) -> Result<(), String> {
        let (want_port, bind_host) = {
            let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
            if !g.cfg.enabled {
                drop(g);
                self.stop_listener();
                return Ok(());
            }
            let bh = if g.cfg.bind_lan {
                "0.0.0.0"
            } else {
                "127.0.0.1"
            };
            let wp = g.cfg.port;
            if g.listening && g.active_bind == bh && (g.active_port == wp || wp == 0) {
                return Ok(());
            }
            (wp, bh.to_string())
        };

        self.stop_listener();

        let mut candidates = vec![want_port];
        if want_port != 0 {
            for p in (want_port + 1)..=(want_port.saturating_add(8)) {
                if !is_reserved_port(p) {
                    candidates.push(p);
                }
            }
        }

        let mut bound: Option<TcpListener> = None;
        let mut last_err = String::new();
        for p in candidates {
            match TcpListener::bind(format!("{bind_host}:{p}")).await {
                Ok(ln) => {
                    bound = Some(ln);
                    break;
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        let Some(listener) = bound else {
            let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
            g.listen_err = last_err.clone();
            return Err(last_err);
        };

        let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(want_port);
        let (stop_tx, mut stop_rx) = watch::channel(false);
        {
            let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
            g.server_stop_tx = Some(stop_tx);
            g.listening = true;
            g.active_port = actual_port;
            g.active_bind = bind_host;
            g.listen_err.clear();
        }

        let app = self
            .router()
            .into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.changed().await;
                })
                .await;
        });
        self.notify_state_change();
        Ok(())
    }

    fn stop_listener(&self) {
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = g.server_stop_tx.take() {
            let _ = tx.send(true);
        }
        g.listening = false;
        g.active_port = 0;
        g.active_bind.clear();
    }

    pub async fn update_config(
        self: &Arc<Self>,
        patch: ConfigPatch,
    ) -> Result<DetailedStatus, DetailedStatus> {
        let mut need_rebind = false;
        let mut stop_tun = false;
        let save_res = {
            let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
            if let Some(en) = patch.enabled {
                if en != g.cfg.enabled {
                    g.cfg.enabled = en;
                    need_rebind = true;
                    if !en {
                        stop_tun = true;
                    }
                }
            }
            if let Some(p) = patch.port {
                if p > 0 && !is_reserved_port(p) && p != g.cfg.port {
                    g.cfg.port = p;
                    need_rebind = true;
                }
            }
            if let Some(bl) = patch.bind_lan {
                if bl != g.cfg.bind_lan {
                    g.cfg.bind_lan = bl;
                    need_rebind = true;
                }
            }
            if let Some(aw) = patch.auto_wake_server {
                g.cfg.auto_wake_server = aw;
            }
            if let Some(ps) = patch.prevent_sleep {
                g.cfg.prevent_sleep = ps;
            }
            if let Some(rpm) = patch.rate_limit_rpm {
                g.cfg.rate_limit_rpm = rpm;
            }
            if let Some(ref tm) = patch.tunnel_mode {
                let m = tm.trim();
                if m == "token" || m == "quick" {
                    g.cfg.tunnel_mode = m.to_string();
                }
            }
            if let Some(ref tt) = patch.tunnel_token {
                g.cfg.tunnel_token = extract_tunnel_token(tt);
            }
            if let Some(ref ch) = patch.custom_hostname {
                g.cfg.custom_hostname = normalize_public_url(ch);
            }
            if let Some(at) = patch.auto_tunnel {
                g.cfg.auto_tunnel = at;
            }
            self.save_locked(&mut g)
        };

        if save_res.is_err() {
            return Err(self.get_detailed_status());
        }
        if stop_tun {
            self.stop_tunnel();
        }
        if need_rebind && self.ensure_listening().await.is_err() {
            return Err(self.get_detailed_status());
        }
        self.notify_state_change();
        Ok(self.get_detailed_status())
    }

    pub fn create_key(&self, name: &str) -> Result<APIKey, String> {
        let k = new_api_key(name);
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        g.cfg.keys.insert(0, k.clone());
        self.save_locked(&mut g)?;
        Ok(k)
    }

    pub fn revoke_key(&self, id: &str) -> Result<bool, String> {
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let Some(idx) = g.cfg.keys.iter().position(|k| k.id == id) else {
            return Ok(false);
        };
        g.cfg.keys.remove(idx);
        self.save_locked(&mut g)?;
        Ok(true)
    }

    pub async fn start_tunnel(self: &Arc<Self>) -> Result<(), String> {
        let (mode, token, custom_host) = {
            let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
            if !g.cfg.enabled {
                g.cfg.enabled = true;
                let _ = self.save_locked(&mut g);
            }
            let mode = if g.cfg.tunnel_mode == "token" {
                "token".to_string()
            } else {
                "quick".to_string()
            };
            let token = extract_tunnel_token(&g.cfg.tunnel_token);
            let custom = normalize_public_url(&g.cfg.custom_hostname);
            if mode == "token" && token.is_empty() {
                return Err(
                    "paste your Cloudflare Tunnel token first (or switch to Instant Quick Tunnel)"
                        .into(),
                );
            }
            (mode, token, custom)
        };

        self.ensure_listening().await?;
        self.stop_tunnel();

        let (cancel_tx, cancel_rx) = watch::channel(false);
        *self
            .tunnel
            .cancel_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(cancel_tx);
        let bin_ok = !tunnel::resolve_cloudflared_path(&self.data_dir).is_empty();
        self.tunnel.set_state(|ts| {
            *ts = TunnelStatus {
                state: "starting".into(),
                mode: mode.clone(),
                stage: "Initializing encrypted HTTPS tunnel…".into(),
                binary_installed: bin_ok,
                ..Default::default()
            };
        });
        self.notify_state_change();

        let port = {
            let p = self.active_port();
            if p > 0 { p } else { self.cfg_port() }
        };
        let me = Arc::clone(self);
        let ctrl = Arc::clone(&self.tunnel);
        let data_dir = self.data_dir.clone();
        tokio::spawn(async move {
            run_tunnel_loop(data_dir, ctrl, cancel_rx, mode, token, custom_host, port, move || {
                me.notify_state_change();
            })
            .await;
        });
        Ok(())
    }

    pub fn stop_tunnel(&self) {
        self.tunnel.stop(&self.data_dir, &self.get_tunnel_mode());
        self.notify_state_change();
    }

    fn cached_network_urls(&self, port: u16) -> (Vec<String>, Vec<String>) {
        let mut nc = self.net_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = nc.checked_at {
            if at.elapsed() < Duration::from_secs(15) {
                return (nc.lan.clone(), nc.ts.clone());
            }
        }
        let (lan, ts) = netinfo::discover_network_endpoints(port);
        nc.lan = lan.clone();
        nc.ts = ts.clone();
        nc.checked_at = Some(Instant::now());
        (lan, ts)
    }

    fn active_port_or_cfg(&self) -> u16 {
        let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if g.active_port > 0 {
            g.active_port
        } else if g.cfg.port > 0 {
            g.cfg.port
        } else {
            DEFAULT_GATEWAY_PORT
        }
    }

    pub fn summary(&self) -> CompactSummary {
        let port = self.active_port_or_cfg();
        let (lan_urls, ts_urls) = self.cached_network_urls(port);
        let ts = self.tunnel.get_status(&self.data_dir, &self.get_tunnel_mode());

        let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let mut total_req = 0i64;
        let mut total_tok = 0i64;
        for k in &g.cfg.keys {
            total_req += k.total_requests;
            total_tok += k.prompt_tokens + k.completion_tokens;
        }
        let active_base = if ts.state == "online" && !ts.public_url.is_empty() {
            format!("{}/v1", ts.public_url.trim_end_matches('/'))
        } else if g.cfg.bind_lan && !ts_urls.is_empty() {
            format!("{}/v1", ts_urls[0])
        } else if g.cfg.bind_lan && !lan_urls.is_empty() {
            format!("{}/v1", lan_urls[0])
        } else {
            format!("http://127.0.0.1:{port}/v1")
        };

        CompactSummary {
            enabled: g.cfg.enabled,
            listening: g.listening,
            port,
            bind_lan: g.cfg.bind_lan,
            auto_wake: g.cfg.auto_wake_server,
            prevent_sleep: g.cfg.prevent_sleep,
            tunnel_state: ts.state,
            tunnel_stage: ts.stage,
            tunnel_pct: ts.download_pct,
            public_url: ts.public_url,
            active_base_url: active_base,
            lan_urls,
            tailscale_urls: ts_urls,
            key_count: g.cfg.keys.len(),
            total_requests: total_req,
            total_tokens: total_tok,
            listen_error: g.listen_err.clone(),
        }
    }

    pub fn get_detailed_status(&self) -> DetailedStatus {
        let port = self.active_port_or_cfg();
        let (lan_urls, ts_urls) = self.cached_network_urls(port);
        let ts = self.tunnel.get_status(&self.data_dir, &self.get_tunnel_mode());

        let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let local_url = format!("http://127.0.0.1:{port}");
        let active_base = if ts.state == "online" && !ts.public_url.is_empty() {
            format!("{}/v1", ts.public_url.trim_end_matches('/'))
        } else if g.cfg.bind_lan && !ts_urls.is_empty() {
            format!("{}/v1", ts_urls[0])
        } else if g.cfg.bind_lan && !lan_urls.is_empty() {
            format!("{}/v1", lan_urls[0])
        } else {
            format!("{local_url}/v1")
        };

        let tok_masked = if g.cfg.tunnel_token.is_empty() {
            String::new()
        } else if g.cfg.tunnel_token.len() > 14 {
            let t = &g.cfg.tunnel_token;
            format!("{}...{}", &t[..8], &t[t.len() - 6..])
        } else {
            "********".into()
        };

        DetailedStatus {
            enabled: g.cfg.enabled,
            listening: g.listening,
            port,
            bind_lan: g.cfg.bind_lan,
            auto_wake_server: g.cfg.auto_wake_server,
            prevent_sleep: g.cfg.prevent_sleep,
            rate_limit_rpm: g.cfg.rate_limit_rpm,
            tunnel_mode: g.cfg.tunnel_mode.clone(),
            has_tunnel_token: !g.cfg.tunnel_token.is_empty(),
            tunnel_token_masked: tok_masked,
            custom_hostname: g.cfg.custom_hostname.clone(),
            auto_tunnel: g.cfg.auto_tunnel,
            tunnel: ts,
            local_url,
            active_base_url: active_base,
            lan_urls,
            tailscale_urls: ts_urls,
            keys: g.cfg.keys.clone(),
            recent_requests: g.traffic.clone(),
            listen_error: g.listen_err.clone(),
        }
    }

    pub fn router(self: &Arc<Self>) -> Router {
        Router::new()
            .fallback(handle_gateway_request)
            .with_state(Arc::clone(self))
    }

    fn authenticate_key(&self, token: &str) -> Option<APIKey> {
        if token.is_empty() {
            return None;
        }
        let tok_bytes = token.as_bytes();
        let g = self.inner.read().unwrap_or_else(|e| e.into_inner());
        for k in &g.cfg.keys {
            if !k.secret.is_empty() && k.secret.as_bytes().ct_eq(tok_bytes).into() {
                return Some(k.clone());
            }
        }
        None
    }

    fn is_auth_rate_limited(&self, ip: &str) -> bool {
        let now = Instant::now();
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if let Some(times) = g.auth_fails.get_mut(ip) {
            times.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
            if times.is_empty() {
                g.auth_fails.remove(ip);
                false
            } else {
                times.len() >= MAX_AUTH_FAILURES_MIN
            }
        } else {
            false
        }
    }

    fn record_auth_failure(&self, ip: &str) {
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        g.auth_fails
            .entry(ip.to_string())
            .or_default()
            .push(Instant::now());
    }

    fn is_key_rate_limited(&self, key_id: &str) -> bool {
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let limit = g.cfg.rate_limit_rpm;
        if limit == 0 {
            return false;
        }
        let now = Instant::now();
        let times = g.key_req_times.entry(key_id.to_string()).or_default();
        times.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if times.len() >= limit {
            return true;
        }
        times.push(now);
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn record_usage(
        &self,
        key_id: &str,
        key_name: &str,
        method: &str,
        path: &str,
        status: u16,
        prompt_tok: i64,
        comp_tok: i64,
        dur: Duration,
        client_ip: &str,
    ) {
        let now = Utc::now();
        let rec = RequestRecord {
            timestamp: now.format("%H:%M:%S").to_string(),
            key_name: key_name.to_string(),
            method: method.to_string(),
            path: path.to_string(),
            status,
            tokens: prompt_tok + comp_tok,
            duration_ms: dur.as_millis() as i64,
            client_ip: client_ip.to_string(),
        };
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        g.traffic.insert(0, rec);
        if g.traffic.len() > MAX_RECENT_TRAFFIC {
            g.traffic.truncate(MAX_RECENT_TRAFFIC);
        }
        for k in &mut g.cfg.keys {
            if k.id == key_id {
                k.total_requests += 1;
                k.prompt_tokens += prompt_tok;
                k.completion_tokens += comp_tok;
                k.last_used_at = now.to_rfc3339();
                k.last_client_ip = client_ip.to_string();
                break;
            }
        }
        let should_save = g
            .last_save_at
            .map(|at| at.elapsed() >= Duration::from_secs(5))
            .unwrap_or(true);
        if should_save {
            let _ = self.save_locked(&mut g);
        }
    }
}

async fn handle_gateway_request(
    State(mgr): State<Arc<Manager>>,
    req: Request,
) -> Response {
    let cors = |mut resp: Response| -> Response {
        let h = resp.headers_mut();
        h.insert("Access-Control-Allow-Origin", HeaderValue::from_static("*"));
        h.insert(
            "Access-Control-Allow-Methods",
            HeaderValue::from_static("GET, POST, OPTIONS"),
        );
        h.insert(
            "Access-Control-Allow-Headers",
            HeaderValue::from_static(
                "Authorization, Content-Type, X-Api-Key, x-api-key, anthropic-version, anthropic-beta, OpenAI-Beta",
            ),
        );
        h.insert("Access-Control-Max-Age", HeaderValue::from_static("86400"));
        h.insert("X-Content-Type-Options", HeaderValue::from_static("nosniff"));
        h.insert("Referrer-Policy", HeaderValue::from_static("no-referrer"));
        resp
    };

    if req.method() == Method::OPTIONS {
        return cors(
            Response::builder()
                .status(StatusCode::NO_CONTENT)
                .body(Body::empty())
                .unwrap(),
        );
    }

    let path = req.uri().path().to_string();
    let method = req.method().clone();

    if (path == "/" || path == "/chat" || path == "/index.html") && method == Method::GET {
        return cors(
            Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Cache-Control", "no-store")
                .body(Body::from(mgr.cb.remote_chat_html))
                .unwrap(),
        );
    }
    if path == "/assets/forgellama.png" && method == Method::GET && !mgr.cb.logo_png.is_empty() {
        return cors(
            Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", "image/png")
                .header("Cache-Control", "public, max-age=86400")
                .body(Body::from(mgr.cb.logo_png))
                .unwrap(),
        );
    }
    if (path == "/assets/forgellama.ico" || path == "/favicon.ico")
        && method == Method::GET
        && !mgr.cb.logo_ico.is_empty()
    {
        return cors(
            Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", "image/x-icon")
                .header("Cache-Control", "public, max-age=86400")
                .body(Body::from(mgr.cb.logo_ico))
                .unwrap(),
        );
    }

    if path == "/health" && method == Method::GET {
        let info = (mgr.cb.model_info)().await;
        let auto_wake = mgr
            .inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .cfg
            .auto_wake_server;
        return cors(gateway_json(
            StatusCode::OK,
            serde_json::json!({
                "ok": true,
                "service": "forgellama-gateway",
                "modelReady": info.ready,
                "autoWake": auto_wake,
                "model": info.model_id,
            }),
        ));
    }

    if !is_allowed_v1_path(&path) {
        return cors(openai_error(
            StatusCode::NOT_FOUND,
            "invalid_request_error",
            "Endpoint not exposed on ForgeLlama API Gateway",
        ));
    }

    let peer_addr = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let client_ip = extract_client_ip(peer_addr, req.headers());
    if mgr.is_auth_rate_limited(&client_ip) {
        return cors(openai_error(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limit_error",
            "Too many invalid API key attempts. Please wait 60 seconds.",
        ));
    }

    let token = extract_bearer_or_api_key(req.headers());
    let Some(key) = mgr.authenticate_key(&token) else {
        mgr.record_auth_failure(&client_ip);
        let mut resp = openai_error(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "Invalid or missing ForgeLlama API key. Create a key in ForgeLlama Studio -> Cloud & API.",
        );
        resp.headers_mut().insert(
            "WWW-Authenticate",
            HeaderValue::from_static(r#"Bearer realm="ForgeLlama Gateway""#),
        );
        return cors(resp);
    };

    if mgr.is_key_rate_limited(&key.id) {
        return cors(openai_error(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limit_error",
            "API key rate limit exceeded. Adjust Requests/Min in ForgeLlama Studio -> Cloud & API.",
        ));
    }

    let start = Instant::now();
    let mut info = (mgr.cb.model_info)().await;
    if info.cloud && !info.ready {
        mgr.record_usage(
            &key.id,
            &key.name,
            method.as_str(),
            &path,
            503,
            0,
            0,
            start.elapsed(),
            &client_ip,
        );
        return cors(openai_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "server_error",
            "Cloud GPU is not ready. Check the SSH tunnel in ForgeLlama Studio.",
        ));
    }

    if path == "/v1/models" && method == Method::GET && !info.ready {
        let auto_wake = mgr
            .inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .cfg
            .auto_wake_server;
        if auto_wake {
            let model_id = if info.model_id.is_empty() {
                "local-model".to_string()
            } else {
                info.model_id.clone()
            };
            let created = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            mgr.record_usage(
                &key.id,
                &key.name,
                method.as_str(),
                &path,
                200,
                0,
                0,
                start.elapsed(),
                &client_ip,
            );
            return cors(gateway_json(
                StatusCode::OK,
                serde_json::json!({
                    "object": "list",
                    "data": [{
                        "id": model_id,
                        "object": "model",
                        "created": created,
                        "owned_by": "forgellama-studio",
                    }]
                }),
            ));
        }
    }

    if !info.ready {
        let auto_wake = mgr
            .inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .cfg
            .auto_wake_server;
        if auto_wake {
            if let Err(e) = (mgr.cb.ensure_server_ready)().await {
                mgr.record_usage(
                    &key.id,
                    &key.name,
                    method.as_str(),
                    &path,
                    503,
                    0,
                    0,
                    start.elapsed(),
                    &client_ip,
                );
                return cors(openai_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "server_error",
                    &format!("Could not auto-wake local AI server: {e}"),
                ));
            }
            info = (mgr.cb.model_info)().await;
        }
    }

    if !info.ready || info.llama_port == 0 {
        mgr.record_usage(
            &key.id,
            &key.name,
            method.as_str(),
            &path,
            503,
            0,
            0,
            start.elapsed(),
            &client_ip,
        );
        return cors(openai_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "server_error",
            "Local AI server is currently stopped. Start it in ForgeLlama Studio or enable Auto-Wake.",
        ));
    }

    cors(
        proxy_to_llama(mgr, key, method, path, client_ip, start, req, info.llama_port).await,
    )
}

async fn proxy_to_llama(
    mgr: Arc<Manager>,
    key: APIKey,
    method: Method,
    path: String,
    client_ip: String,
    start: Instant,
    req: Request,
    llama_port: u16,
) -> Response {
    let path_q = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or(&path);
    let target_url = format!("http://127.0.0.1:{llama_port}{path_q}");

    let (parts, body) = req.into_parts();
    let req_method = match reqwest::Method::from_bytes(method.as_str().as_bytes()) {
        Ok(m) => m,
        Err(_) => {
            return openai_error(
                StatusCode::BAD_GATEWAY,
                "server_error",
                "Failed to build upstream request",
            );
        }
    };
    let mut up_req = mgr.upstream_client.request(req_method, &target_url);
    for h_name in [
        "content-type",
        "accept",
        "anthropic-version",
        "anthropic-beta",
        "openai-beta",
    ] {
        for v in parts.headers.get_all(h_name) {
            up_req = up_req.header(h_name, v.as_bytes());
        }
    }
    let body_stream = body
        .into_data_stream()
        .map(|res| res.map_err(std::io::Error::other));
    up_req = up_req.body(reqwest::Body::wrap_stream(body_stream));

    let resp = match up_req.send().await {
        Ok(r) => r,
        Err(e) => {
            mgr.record_usage(
                &key.id,
                &key.name,
                method.as_str(),
                &path,
                502,
                0,
                0,
                start.elapsed(),
                &client_ip,
            );
            return openai_error(
                StatusCode::BAD_GATEWAY,
                "server_error",
                &format!("llama-server is unreachable: {e}"),
            );
        }
    };

    let status_code = resp.status().as_u16();
    let mut builder = Response::builder().status(status_code);
    let mut is_sse = false;
    for (k, v) in resp.headers() {
        let lk = k.as_str().to_lowercase();
        if lk == "connection"
            || lk == "keep-alive"
            || lk == "transfer-encoding"
            || lk.starts_with("access-control-")
        {
            continue;
        }
        if lk == "content-type" {
            if let Ok(s) = v.to_str() {
                if s.to_lowercase().contains("text/event-stream") {
                    is_sse = true;
                }
            }
        }
        builder = builder.header(k.as_str(), v.as_bytes());
    }
    if is_sse {
        builder = builder
            .header("Cache-Control", "no-cache")
            .header("X-Accel-Buffering", "no");
    }

    let sniffer = Arc::new(Mutex::new(UsageSniffer::new(is_sse)));
    let snif_stream = Arc::clone(&sniffer);
    let mgr_done = Arc::clone(&mgr);
    let kid = key.id.clone();
    let kname = key.name.clone();
    let meth_s = method.as_str().to_string();
    let path_c = path.clone();
    let ip_c = client_ip.clone();

    struct RecordOnDrop {
        mgr: Arc<Manager>,
        sniffer: Arc<Mutex<UsageSniffer>>,
        kid: String,
        kname: String,
        method: String,
        path: String,
        status: u16,
        client_ip: String,
        start: Instant,
    }
    impl Drop for RecordOnDrop {
        fn drop(&mut self) {
            let (pt, ct) = self.sniffer.lock().unwrap_or_else(|e| e.into_inner()).totals();
            self.mgr.record_usage(
                &self.kid,
                &self.kname,
                &self.method,
                &self.path,
                self.status,
                pt,
                ct,
                self.start.elapsed(),
                &self.client_ip,
            );
        }
    }

    let guard = RecordOnDrop {
        mgr: mgr_done,
        sniffer,
        kid,
        kname,
        method: meth_s,
        path: path_c,
        status: status_code,
        client_ip: ip_c,
        start,
    };

    let out_stream = futures_util::stream::unfold(
        (resp.bytes_stream(), snif_stream, guard),
        |(mut upstream, snif, guard)| async move {
            match upstream.next().await {
                Some(Ok(chunk)) => {
                    snif.lock().unwrap_or_else(|e| e.into_inner()).feed(&chunk);
                    Some((Ok::<bytes::Bytes, std::io::Error>(chunk), (upstream, snif, guard)))
                }
                Some(Err(e)) => Some((Err(std::io::Error::other(e)), (upstream, snif, guard))),
                None => None,
            }
        },
    );

    builder.body(Body::from_stream(out_stream)).unwrap()
}

struct UsageSniffer {
    is_sse: bool,
    line_buf: Vec<u8>,
    json_buf: Vec<u8>,
    prompt_tok: i64,
    comp_tok: i64,
    sse_delta_cnt: i64,
}

impl UsageSniffer {
    fn new(is_sse: bool) -> Self {
        Self {
            is_sse,
            line_buf: Vec::new(),
            json_buf: Vec::new(),
            prompt_tok: 0,
            comp_tok: 0,
            sse_delta_cnt: 0,
        }
    }

    fn feed(&mut self, chunk: &[u8]) {
        if !self.is_sse {
            if self.json_buf.len() < 256 * 1024 {
                self.json_buf.extend_from_slice(chunk);
            }
            return;
        }
        self.line_buf.extend_from_slice(chunk);
        while let Some(idx) = self.line_buf.iter().position(|&b| b == b'\n') {
            let line = self.line_buf[..idx].to_vec();
            self.line_buf.drain(..=idx);
            let trimmed = String::from_utf8_lossy(&line);
            let trimmed = trimmed.trim();
            let Some(rest) = trimmed.strip_prefix("data:") else {
                continue;
            };
            let payload = rest.trim();
            if payload.is_empty() || payload == "[DONE]" {
                continue;
            }
            if payload.contains("\"usage\"") || payload.contains("\"timings\"") {
                self.parse_usage_json(payload.as_bytes());
            } else if payload.contains("\"delta\"") {
                self.sse_delta_cnt += 1;
            }
        }
        if self.line_buf.len() > 128 * 1024 {
            let keep = self.line_buf.len() - 4096;
            self.line_buf.drain(..keep);
        }
    }

    fn parse_usage_json(&mut self, raw: &[u8]) {
        #[derive(Deserialize)]
        struct Usage {
            #[serde(default)]
            prompt_tokens: i64,
            #[serde(default)]
            completion_tokens: i64,
            #[serde(default)]
            input_tokens: i64,
            #[serde(default)]
            output_tokens: i64,
        }
        #[derive(Deserialize)]
        struct Timings {
            #[serde(default)]
            prompt_n: i64,
            #[serde(default)]
            predicted_n: i64,
        }
        #[derive(Deserialize)]
        struct Parsed {
            usage: Option<Usage>,
            timings: Option<Timings>,
        }
        let Ok(parsed) = serde_json::from_slice::<Parsed>(raw) else {
            return;
        };
        if let Some(u) = parsed.usage {
            if u.prompt_tokens > 0 {
                self.prompt_tok = u.prompt_tokens;
            } else if u.input_tokens > 0 {
                self.prompt_tok = u.input_tokens;
            }
            if u.completion_tokens > 0 {
                self.comp_tok = u.completion_tokens;
            } else if u.output_tokens > 0 {
                self.comp_tok = u.output_tokens;
            }
        }
        if let Some(t) = parsed.timings {
            if self.prompt_tok == 0 && t.prompt_n > 0 {
                self.prompt_tok = t.prompt_n;
            }
            if self.comp_tok == 0 && t.predicted_n > 0 {
                self.comp_tok = t.predicted_n;
            }
        }
    }

    fn totals(&mut self) -> (i64, i64) {
        if !self.is_sse && !self.json_buf.is_empty() {
            let buf = std::mem::take(&mut self.json_buf);
            self.parse_usage_json(&buf);
        }
        if self.comp_tok == 0 && self.sse_delta_cnt > 0 {
            self.comp_tok = self.sse_delta_cnt;
        }
        (self.prompt_tok, self.comp_tok)
    }
}

fn is_allowed_v1_path(p: &str) -> bool {
    matches!(
        p,
        "/v1/models"
            | "/v1/chat/completions"
            | "/v1/completions"
            | "/v1/messages"
            | "/v1/messages/count_tokens"
            | "/v1/embeddings"
            | "/v1/rerank"
            | "/v1/responses"
            | "/v1/tokenize"
            | "/v1/detokenize"
    )
}

fn extract_bearer_or_api_key(headers: &HeaderMap) -> String {
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        let trimmed = auth.trim();
        if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
            return trimmed[7..].trim().to_string();
        }
    }
    if let Some(xk) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        let trimmed = xk.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    String::new()
}

fn extract_client_ip(addr: Option<SocketAddr>, headers: &HeaderMap) -> String {
    let host = addr.map(|a| a.ip().to_string()).unwrap_or_default();
    if host == "127.0.0.1" || host == "::1" {
        if let Some(cf) = headers.get("cf-connecting-ip").and_then(|v| v.to_str().ok()) {
            let t = cf.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    host
}

fn gateway_json(status: StatusCode, val: serde_json::Value) -> Response {
    let bytes = serde_json::to_vec(&val).unwrap_or_default();
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(Body::from(bytes))
        .unwrap()
}

fn openai_error(status: StatusCode, err_type: &str, msg: &str) -> Response {
    gateway_json(
        status,
        serde_json::json!({
            "error": {
                "message": msg,
                "type": err_type,
                "code": status.as_u16(),
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_gateway_auth_proxy_streaming_usage_and_isolation() {
        let seen_upstream_auth = Arc::new(AtomicBool::new(false));
        let seen_clone = Arc::clone(&seen_upstream_auth);

        let up_router = Router::new()
            .route(
                "/v1/chat/completions",
                post({
                    let sa = Arc::clone(&seen_clone);
                    move |headers: HeaderMap| {
                        let sa2 = Arc::clone(&sa);
                        async move {
                            if headers.get("authorization").is_some()
                                || headers.get("x-api-key").is_some()
                            {
                                sa2.store(true, Ordering::SeqCst);
                            }
                            let stream = futures_util::stream::iter(vec![
                                Ok::<_, std::io::Error>(bytes::Bytes::from(
                                    "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n",
                                )),
                                Ok(bytes::Bytes::from(
                                    "data: {\"choices\":[{\"delta\":{\"content\":\"world\"}}],\"usage\":{\"prompt_tokens\":14,\"completion_tokens\":9}}\n\n",
                                )),
                                Ok(bytes::Bytes::from("data: [DONE]\n\n")),
                            ]);
                            Response::builder()
                                .status(200)
                                .header("Content-Type", "text/event-stream")
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                    }
                }),
            )
            .route(
                "/v1/messages",
                post({
                    let sa = Arc::clone(&seen_clone);
                    move |headers: HeaderMap| {
                        let sa2 = Arc::clone(&sa);
                        async move {
                            if headers.get("authorization").is_some()
                                || headers.get("x-api-key").is_some()
                            {
                                sa2.store(true, Ordering::SeqCst);
                            }
                            Response::builder()
                                .status(200)
                                .header("Content-Type", "application/json")
                                .body(Body::from(
                                    r#"{"id":"msg_1","type":"message","usage":{"input_tokens":20,"output_tokens":12}}"#,
                                ))
                                .unwrap()
                        }
                    }
                }),
            )
            .route(
                "/props",
                get(|| async { r#"{"model_path":"C:\\secret\\model.gguf"}"# }),
            );

        let up_ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_port = up_ln.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(up_ln, up_router).await;
        });

        let server_ready = Arc::new(AtomicBool::new(false));
        let wake_calls = Arc::new(AtomicI32::new(0));
        let sr1 = Arc::clone(&server_ready);
        let sr2 = Arc::clone(&server_ready);
        let wc = Arc::clone(&wake_calls);

        let td = tempdir().unwrap();
        let mgr = Manager::new(
            td.path().to_str().unwrap(),
            Callbacks {
                model_info: Arc::new(move || {
                    let ready = sr1.load(Ordering::SeqCst);
                    Box::pin(async move {
                        ModelRuntimeInfo {
                            llama_port: up_port,
                            model_id: "qwen4".into(),
                            ready,
                            cloud: false,
                        }
                    })
                }),
                ensure_server_ready: Arc::new(move || {
                    let sr = Arc::clone(&sr2);
                    let wc2 = Arc::clone(&wc);
                    Box::pin(async move {
                        wc2.fetch_add(1, Ordering::SeqCst);
                        sr.store(true, Ordering::SeqCst);
                        Ok(())
                    })
                }),
                on_state_change: Arc::new(|_| {}),
                remote_chat_html: b"<html><body>ForgeLlama Pocket Chat</body></html>",
                logo_png: b"",
                logo_ico: b"",
            },
        );

        let gw_ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gw_addr = gw_ln.local_addr().unwrap();
        let gw_url = format!("http://{gw_addr}");
        let app = mgr
            .router()
            .into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move {
            let _ = axum::serve(gw_ln, app).await;
        });

        let cli = reqwest::Client::new();

        // 1. Default Personal Master Key was auto-created
        let st = mgr.get_detailed_status();
        assert_eq!(st.keys.len(), 1);
        assert!(st.keys[0].secret.starts_with("sk-forge-"));
        let master_key = st.keys[0].clone();

        // 2. Root serves Remote Chat HTML
        let r_root = cli.get(format!("{gw_url}/")).send().await.unwrap();
        assert_eq!(r_root.status(), 200);
        let body = r_root.text().await.unwrap();
        assert!(body.contains("ForgeLlama Pocket Chat"));

        // 3. Admin/internal endpoints MUST be 404
        for forbidden in ["/props", "/slots", "/metrics", "/api/config", "/api/models/delete"] {
            let r = cli
                .get(format!("{gw_url}{forbidden}"))
                .bearer_auth(&master_key.secret)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 404, "expected 404 for {forbidden}");
        }

        // 4. Missing key gets 401
        let r_unauth = cli.get(format!("{gw_url}/v1/models")).send().await.unwrap();
        assert_eq!(r_unauth.status(), 401);

        // 5. Standby GET /v1/models without waking GPU
        let r_mod = cli
            .get(format!("{gw_url}/v1/models"))
            .bearer_auth(&master_key.secret)
            .send()
            .await
            .unwrap();
        assert_eq!(r_mod.status(), 200);
        let mod_json: serde_json::Value = r_mod.json().await.unwrap();
        assert_eq!(mod_json["data"][0]["id"], "qwen4");
        assert_eq!(wake_calls.load(Ordering::SeqCst), 0);

        // 6. Streaming POST /v1/chat/completions triggers AutoWake, strips auth, accounts tokens
        let r_chat = cli
            .post(format!("{gw_url}/v1/chat/completions"))
            .bearer_auth(&master_key.secret)
            .header("Content-Type", "application/json")
            .body(r#"{"model":"qwen4","stream":true}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_chat.status(), 200);
        let sse = r_chat.text().await.unwrap();
        assert!(sse.contains("Hello ") && sse.contains("[DONE]"));
        assert_eq!(wake_calls.load(Ordering::SeqCst), 1);
        assert!(!seen_upstream_auth.load(Ordering::SeqCst));

        // 7. Create second key, call /v1/messages, verify token accounting, revoke
        let phone_key = mgr.create_key("Claude Code Laptop").unwrap();
        let r_msg = cli
            .post(format!("{gw_url}/v1/messages"))
            .header("x-api-key", &phone_key.secret)
            .header("anthropic-version", "2023-06-01")
            .body(r#"{"model":"qwen4"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(r_msg.status(), 200);
        let _ = r_msg.text().await.unwrap();

        tokio::time::sleep(Duration::from_millis(50)).await;
        let st_after = mgr.get_detailed_status();
        let fm = st_after.keys.iter().find(|k| k.id == master_key.id).unwrap();
        let fp = st_after.keys.iter().find(|k| k.id == phone_key.id).unwrap();
        assert_eq!(fm.prompt_tokens, 14);
        assert_eq!(fm.completion_tokens, 9);
        assert_eq!(fp.prompt_tokens, 20);
        assert_eq!(fp.completion_tokens, 12);

        assert!(mgr.revoke_key(&phone_key.id).unwrap());
        let r_rev = cli
            .get(format!("{gw_url}/v1/models"))
            .header("x-api-key", &phone_key.secret)
            .send()
            .await
            .unwrap();
        assert_eq!(r_rev.status(), 401);

        // 8. Brute-force lockout returns 429
        let mut got_429 = false;
        for _ in 0..15 {
            let r_bad = cli
                .get(format!("{gw_url}/v1/models"))
                .bearer_auth("sk-forge-wrong-key")
                .send()
                .await
                .unwrap();
            if r_bad.status() == 429 {
                got_429 = true;
                break;
            }
        }
        assert!(got_429);
        mgr.stop();
    }

    #[test]
    fn test_extract_tunnel_token() {
        let tok = "eyJhIjoiMTIzNDU2Nzg5MDEyMzQ1Njc4OTAiLCJ0IjoiYWJjZGVmIn0";
        let got = extract_tunnel_token(&format!("cloudflared.exe service install {tok}  "));
        assert_eq!(got, tok);
    }
}
