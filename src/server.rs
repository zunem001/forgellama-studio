//! Axum HTTP/SSE backend router and orchestration state for ForgeLlama Studio.

use crate::{
    advisor, assets, cloudgpu, config, engine, gateway, hf, models, optimizer, platform, qrcode,
    telemetry, updater, video,
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path as AxumPath, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response, Sse},
    routing::{get, post},
    Json, Router,
};
use bytes::Bytes;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::{broadcast, Mutex, RwLock};
use tower_http::compression::CompressionLayer;

pub const APP_VERSION: &str = "2.3.1";

pub struct App {
    pub data_dir: String,
    pub log_path: String,
    pub pid_path: String,
    pub icon_path: String,
    pub browser_profile_dir: String,
    pub listen_port: RwLock<u16>,
    pub port_explicit: RwLock<bool>,
    pub data_dir_explicit: RwLock<bool>,
    pub ui_url: RwLock<String>,
    pub config: RwLock<config::Config>,
    pub op_lock: Mutex<()>,
    pub base_specs: platform::SystemSpecs,
    pub telemetry: Arc<telemetry::Service>,
    pub downloads: Arc<hf::DownloadManager>,
    pub engine: Arc<engine::Installer>,
    pub video: Arc<video::VideoManager>,
    pub updater: Arc<updater::AppUpdater>,
    pub gateway: Arc<gateway::Manager>,
    pub cloud_gpu: Arc<cloudgpu::Manager>,
    pub sse_tx: broadcast::Sender<String>,
    pub http_client: reqwest::Client,
    last_saved_at: RwLock<String>,
    shutdown_tx: tokio::sync::Notify,
}

impl App {
    pub fn new(data_dir: String, initial_port: u16) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&data_dir);
        let cfg = config::load(&data_dir);
        let port = config::parse_port_from_flags(&cfg.flags, cfg.server_port);

        let log_path = Path::new(&data_dir)
            .join("llama-server.log")
            .to_string_lossy()
            .to_string();
        let pid_path = Path::new(&data_dir)
            .join("llama-server.pid")
            .to_string_lossy()
            .to_string();
        let icon_path = Path::new(&data_dir)
            .join("forgellama.ico")
            .to_string_lossy()
            .to_string();
        if !Path::new(&icon_path).exists() {
            let _ = std::fs::write(&icon_path, assets::LOGO_ICO);
        }
        let browser_profile_dir = Path::new(&data_dir)
            .join("browser-profile")
            .to_string_lossy()
            .to_string();

        let base_specs = platform::base_system_specs();
        let telem = Arc::new(telemetry::Service::new(
            port,
            log_path.clone(),
            pid_path.clone(),
            cfg.flags.clone(),
        ));
        let downloads = hf::DownloadManager::new(cfg.hf_token.clone());
        let eng = Arc::new(engine::Installer::new());
        let vid = video::VideoManager::new();
        let app_updater = updater::AppUpdater::new();
        let cloud_gpu = cloudgpu::Manager::new(&data_dir);
        let (sse_tx, _) = broadcast::channel(32);

        let http_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(300))
            .build()
            .unwrap_or_default();

        Arc::new_cyclic(|weak: &std::sync::Weak<App>| {
            let w_info = weak.clone();
            let w_wake = weak.clone();
            let w_state = weak.clone();
            let gw = gateway::Manager::new(
                &data_dir,
                gateway::Callbacks {
                    model_info: Arc::new(move || {
                        let w = w_info.clone();
                        Box::pin(async move {
                            let Some(a) = w.upgrade() else {
                                return gateway::ModelRuntimeInfo::default();
                            };
                            let cloud = a.cloud_gpu.snapshot().await;
                            if cloud.active {
                                return gateway::ModelRuntimeInfo {
                                    llama_port: cloud.profile.local_port as u16,
                                    model_id: cloud.model,
                                    ready: cloud.state == "ready",
                                    cloud: true,
                                };
                            }
                            let snap = a.telemetry.get_snapshot().await;
                            let port = if snap.port > 0 { snap.port } else { 9931 };
                            let ready = snap.status == "ready" || snap.status == "generating";
                            gateway::ModelRuntimeInfo {
                                llama_port: port,
                                model_id: snap.model,
                                ready,
                                cloud: false,
                            }
                        })
                    }),
                    ensure_server_ready: Arc::new(move || {
                        let w = w_wake.clone();
                        Box::pin(async move {
                            let Some(a) = w.upgrade() else {
                                return Err("Application shutting down".to_string());
                            };
                            a.ensure_server_ready().await
                        })
                    }),
                    on_state_change: Arc::new(move |prevent_sleep| {
                        platform::set_prevent_sleep(prevent_sleep);
                        if let Some(a) = w_state.upgrade() {
                            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                                handle.spawn(async move {
                                    a.emit_sse_if_subscribed().await;
                                });
                            }
                        }
                    }),
                    remote_chat_html: assets::REMOTE_HTML,
                    logo_png: assets::LOGO_PNG,
                    logo_ico: assets::LOGO_ICO,
                },
            );

            Self {
                data_dir,
                log_path,
                pid_path,
                icon_path,
                browser_profile_dir,
                listen_port: RwLock::new(initial_port),
                port_explicit: RwLock::new(false),
                data_dir_explicit: RwLock::new(false),
                ui_url: RwLock::new(String::new()),
                config: RwLock::new(cfg),
                op_lock: Mutex::new(()),
                base_specs,
                telemetry: telem,
                downloads,
                engine: eng,
                video: vid,
                updater: app_updater,
                gateway: gw,
                cloud_gpu,
                sse_tx,
                http_client,
                last_saved_at: RwLock::new(String::new()),
                shutdown_tx: tokio::sync::Notify::new(),
            }
        })
    }

    pub async fn start_services(self: &Arc<Self>) {
        self.engine.set_data_dir(&self.data_dir).await;
        self.video.set_data_dir(&self.data_dir).await;
        self.telemetry.query_gpu_once_sync().await;
        self.telemetry.poll_once().await;
        self.telemetry.start_background();
        self.gateway.clone().start().await;

        let sleep_guard = self.gateway.summary().prevent_sleep;
        platform::set_prevent_sleep(sleep_guard);

        let a = Arc::clone(self);
        tokio::spawn(async move {
            a.broadcast_loop().await;
        });

        let a_upd = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let _ = a_upd.updater.check_for_updates(false).await;
        });
    }

    pub fn shutdown_sync_parts(&self) {
        self.shutdown_tx.notify_waiters();
        self.telemetry.stop();
        self.downloads.stop();
        self.gateway.stop();
        platform::set_prevent_sleep(false);
    }

    pub async fn shutdown(self: &Arc<Self>) {
        self.shutdown_sync_parts();
        let _ = self.cloud_gpu.disconnect().await;
    }

    pub fn shutdown_notified(&self) -> impl std::future::Future<Output = ()> + '_ {
        self.shutdown_tx.notified()
    }

    pub fn trigger_shutdown(&self) {
        self.shutdown_tx.notify_waiters();
    }

    async fn broadcast_loop(self: Arc<Self>) {
        let mut rx_telem = self.telemetry.subscribe();
        let mut rx_cloud = self.cloud_gpu.subscribe();
        let mut rx_video = self.video.subscribe();
        let mut rx_updater = self.updater.subscribe();
        let mut ticker = tokio::time::interval(Duration::from_millis(1200));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = self.shutdown_tx.notified() => break,
                _ = rx_telem.recv() => {
                    self.emit_sse_if_subscribed().await;
                }
                _ = rx_cloud.recv() => {
                    self.emit_sse_if_subscribed().await;
                }
                _ = rx_video.recv() => {
                    self.emit_sse_if_subscribed().await;
                }
                _ = rx_updater.recv() => {
                    self.emit_sse_if_subscribed().await;
                }
                _ = ticker.tick() => {
                    self.emit_sse_if_subscribed().await;
                }
            }
        }
    }

    pub async fn emit_sse_if_subscribed(&self) {
        if self.sse_tx.receiver_count() == 0 {
            return;
        }
        if let Ok(json_str) = serde_json::to_string(&self.build_status_payload().await) {
            let _ = self.sse_tx.send(json_str);
        }
    }

    pub async fn live_specs(&self, snap: &telemetry::Snapshot) -> platform::SystemSpecs {
        if !snap.specs.cpu_name.is_empty() {
            snap.specs.clone()
        } else {
            self.base_specs.clone()
        }
    }

    pub async fn build_status_payload(&self) -> Value {
        let snap = self.telemetry.get_snapshot().await;
        let cfg = self.config.read().await.clone();
        let specs = self.live_specs(&snap).await;

        let mut pending_restart = false;
        if let Some(pid) = snap.pid {
            if pid > 0
                && (snap.status == "ready"
                    || snap.status == "generating"
                    || snap.status == "loading")
            {
                let run_norm = self.telemetry.get_running_normalized_flags(pid).await;
                let cfg_norm = config::normalize_flags(&cfg.flags);
                if !run_norm.is_empty() && !cfg_norm.is_empty() && run_norm != cfg_norm {
                    pending_restart = true;
                }
            }
        }

        let model_max_ctx = resolve_active_model_max_context(&cfg, &snap);
        let eng = self.engine.get_status(&cfg, &specs).await;
        let dl = self.downloads.summary();
        let gw = self.gateway.summary();
        let cloud = self.cloud_gpu.snapshot().await;
        let vid_summary = self.video.compact_summary().await;
        let upd_summary = self.updater.compact_summary().await;
        let ui_port = *self.listen_port.read().await;

        let mut val = serde_json::to_value(&snap).unwrap_or_else(|_| json!({}));
        if let Some(obj) = val.as_object_mut() {
            obj.insert("version".into(), json!(APP_VERSION));
            obj.insert("appVersion".into(), json!(APP_VERSION));
            obj.insert("port".into(), json!(cfg.server_port));
            obj.insert("modelMaxContext".into(), json!(model_max_ctx));
            obj.insert("pendingRestart".into(), json!(pending_restart));
            obj.insert("activePreset".into(), json!(cfg.active_preset));
            obj.insert(
                "endpoint".into(),
                json!(format!("http://127.0.0.1:{}/v1", cfg.server_port)),
            );
            obj.insert(
                "chatUrl".into(),
                json!(format!("http://127.0.0.1:{}", cfg.server_port)),
            );
            obj.insert("serverPath".into(), json!(cfg.llama_server));
            obj.insert("modelDir".into(), json!(cfg.model_dir));
            obj.insert("serverExists".into(), json!(config::file_exists(&cfg.llama_server)));
            obj.insert("modelDirExists".into(), json!(config::dir_exists(&cfg.model_dir)));
            obj.insert("uiPort".into(), json!(ui_port));
            obj.insert("downloads".into(), serde_json::to_value(&dl).unwrap_or_default());
            obj.insert("engine".into(), serde_json::to_value(&eng).unwrap_or_default());
            obj.insert("video".into(), serde_json::to_value(&vid_summary).unwrap_or_default());
            obj.insert("appUpdate".into(), serde_json::to_value(&upd_summary).unwrap_or_default());
            obj.insert("gateway".into(), serde_json::to_value(&gw).unwrap_or_default());
            obj.insert("cloudGPU".into(), serde_json::to_value(&cloud).unwrap_or_default());
        }
        val
    }

    pub async fn build_config_payload(&self) -> Value {
        let mut cfg = self.config.read().await.clone();
        let snap = self.telemetry.get_snapshot().await;
        let specs = self.live_specs(&snap).await;
        let caps = self.engine.probe_capabilities(&cfg.llama_server);
        let presets = models::build_presets(&cfg, &specs, &caps);
        if cfg.flags.trim().is_empty() {
            if let Some(active) = presets.iter().find(|p| p.id == cfg.active_preset) {
                cfg.flags = active.flags.clone();
            } else if let Some(first) = presets.first() {
                cfg.flags = first.flags.clone();
            }
        }
        let exe_ok = config::file_exists(&cfg.llama_server);
        let dir_ok = config::dir_exists(&cfg.model_dir);
        let saved_at = self.last_saved_at.read().await.clone();
        let mut val = serde_json::to_value(&cfg).unwrap_or_else(|_| json!({}));
        if let Some(obj) = val.as_object_mut() {
            obj.insert("presets".into(), serde_json::to_value(&presets).unwrap_or_default());
            obj.insert("llamaServerExists".into(), json!(exe_ok));
            obj.insert("modelDirExists".into(), json!(dir_ok));
            if !saved_at.is_empty() {
                obj.insert("savedAt".into(), json!(saved_at));
            }
        }
        val
    }

    pub async fn start_server(self: &Arc<Self>) -> Result<i32, String> {
        let _guard = self.op_lock.lock().await;
        self.start_server_locked().await
    }

    async fn start_server_locked(&self) -> Result<i32, String> {
        let cfg = self.config.read().await.clone();
        if !config::file_exists(&cfg.llama_server) {
            return Err(format!(
                "llama-server executable not found at: {}",
                cfg.llama_server
            ));
        }
        let port = config::parse_port_from_flags(&cfg.flags, cfg.server_port);

        let existing_pid = tokio::task::spawn_blocking(move || platform::get_tcp_port_pid(port))
            .await
            .unwrap_or(0);
        if existing_pid > 0 {
            let pname = tokio::task::spawn_blocking(move || platform::get_process_name(existing_pid))
                .await
                .unwrap_or_default()
                .to_ascii_lowercase();
            if pname.contains("llama-server") {
                return Ok(existing_pid);
            }
            return Err(format!(
                "Port {} is already in use by another process ({} PID {}). Pick another Local API Port.",
                port, pname, existing_pid
            ));
        }

        let mut args = split_cli_flags(&cfg.flags)?;
        if !args.iter().any(|a| a == "--port" || a == "-p") {
            args.push("--port".into());
            args.push(port.to_string());
        }
        if !args.iter().any(|a| a == "--host") {
            args.push("--host".into());
            args.push("127.0.0.1".into());
        }
        if !args.iter().any(|a| a == "--metrics") {
            args.push("--metrics".into());
        }

        if let Some(m_idx) = args.iter().position(|a| a == "-m" || a == "--model") {
            if let Some(m_arg) = args.get(m_idx + 1) {
                let raw_m = m_arg.trim_matches('"');
                let candidate = if Path::new(raw_m).is_absolute() {
                    Path::new(raw_m).to_path_buf()
                } else {
                    Path::new(&cfg.model_dir).join(raw_m)
                };
                if !candidate.is_file() {
                    return Err(format!(
                        "Model GGUF file not found: {}",
                        candidate.to_string_lossy()
                    ));
                }
                let full_s = candidate.to_string_lossy().to_string();
                let fn_name = candidate
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(raw_m)
                    .to_string();
                let meta = models::inspect_gguf_header(&full_s);
                match models::classify_gguf_kind(&fn_name, &full_s, &meta) {
                    "mmproj" => {
                        return Err(
                            "Selected file is a vision projector (mmproj), not a standalone language model. Pick a text/vision base model and attach mmproj via --mmproj."
                                .to_string(),
                        );
                    }
                    "auxiliary" => {
                        return Err(
                            "Selected GGUF is an auxiliary file (e.g., imatrix calibration or adapter data), not a runnable language model."
                                .to_string(),
                        );
                    }
                    _ => {}
                }
            }
        }
        if let Some(mm_idx) = args.iter().position(|a| a == "--mmproj") {
            if let Some(mm_arg) = args.get(mm_idx + 1) {
                let raw_mm = mm_arg.trim_matches('"');
                let candidate = if Path::new(raw_mm).is_absolute() {
                    Path::new(raw_mm).to_path_buf()
                } else {
                    Path::new(&cfg.model_dir).join(raw_mm)
                };
                if !candidate.is_file() {
                    return Err(format!(
                        "Vision projector (mmproj) file not found: {}. Remove --mmproj or re-download the projector.",
                        candidate.to_string_lossy()
                    ));
                }
            }
        }
        if let Some(dr_idx) = args.iter().position(|a| a == "--spec-draft-model" || a == "-md") {
            if let Some(dr_arg) = args.get(dr_idx + 1) {
                let raw_dr = dr_arg.trim_matches('"');
                let candidate = if Path::new(raw_dr).is_absolute() {
                    Path::new(raw_dr).to_path_buf()
                } else {
                    Path::new(&cfg.model_dir).join(raw_dr)
                };
                if !candidate.is_file() {
                    return Err(format!(
                        "Speculative draft model file not found: {}. Remove --spec-draft-model or re-download the draft GGUF.",
                        candidate.to_string_lossy()
                    ));
                }
            }
        }

        self.telemetry.update_config(port, cfg.flags.clone()).await;
        let exe = cfg.llama_server.clone();
        let args_str = join_quoted_args(&args);
        let work_dir = if config::dir_exists(&cfg.model_dir) {
            cfg.model_dir.clone()
        } else {
            self.data_dir.clone()
        };
        let log_path = self.log_path.clone();

        let pid = tokio::task::spawn_blocking(move || {
            platform::start_logged_process(&exe, &args_str, &work_dir, &log_path)
        })
        .await
        .map_err(|e| e.to_string())??;

        let _ = std::fs::write(&self.pid_path, pid.to_string());
        self.telemetry.notify_launched(pid).await;
        self.emit_sse_if_subscribed().await;
        Ok(pid)
    }

    pub async fn stop_server(self: &Arc<Self>) -> Result<(), String> {
        let _guard = self.op_lock.lock().await;
        self.stop_server_locked().await
    }

    async fn stop_server_locked(&self) -> Result<(), String> {
        let snap = self.telemetry.get_snapshot().await;
        let cfg = self.config.read().await.clone();
        let port = config::parse_port_from_flags(&cfg.flags, cfg.server_port);

        let mut pid = snap.pid.unwrap_or(0);
        if pid <= 0 {
            if let Ok(raw) = std::fs::read_to_string(&self.pid_path) {
                pid = raw.trim().parse::<i32>().unwrap_or(0);
            }
        }
        if pid <= 0 {
            let p = tokio::task::spawn_blocking(move || platform::get_tcp_port_pid(port))
                .await
                .unwrap_or(0);
            if p > 0 {
                let pname = tokio::task::spawn_blocking(move || platform::get_process_name(p))
                    .await
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if pname.contains("llama-server") {
                    pid = p;
                }
            }
        }

        if pid <= 0 {
            self.telemetry.notify_stopping().await;
            let _ = std::fs::remove_file(&self.pid_path);
            self.telemetry.poll_once().await;
            self.emit_sse_if_subscribed().await;
            return Ok(());
        }

        self.telemetry.notify_stopping().await;
        self.emit_sse_if_subscribed().await;

        tokio::task::spawn_blocking(move || platform::stop_pid(pid))
            .await
            .map_err(|e| e.to_string())??;

        let _ = std::fs::remove_file(&self.pid_path);
        for _ in 0..20 {
            let alive = tokio::task::spawn_blocking(move || platform::get_tcp_port_pid(port))
                .await
                .unwrap_or(0);
            if alive <= 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        self.telemetry.poll_once().await;
        self.emit_sse_if_subscribed().await;
        Ok(())
    }

    pub async fn restart_server(self: &Arc<Self>) -> Result<i32, String> {
        let _guard = self.op_lock.lock().await;
        self.stop_server_locked().await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        self.start_server_locked().await
    }

    pub async fn ensure_server_ready(self: &Arc<Self>) -> Result<(), String> {
        let snap = self.telemetry.get_snapshot().await;
        if snap.status == "ready" || snap.status == "generating" {
            return Ok(());
        }
        if snap.status != "loading" {
            self.start_server().await?;
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
        while tokio::time::Instant::now() < deadline {
            self.telemetry.poll_once().await;
            let s = self.telemetry.get_snapshot().await;
            if s.status == "ready" || s.status == "generating" {
                return Ok(());
            }
            if s.status == "error" {
                return Err(if s.last_error.is_empty() {
                    "llama-server failed during model load".to_string()
                } else {
                    s.last_error
                });
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err("Timed out waiting for local AI server to finish loading".to_string())
    }

    pub fn build_router(self: &Arc<Self>) -> Router {
        let streaming = Router::new()
            .route("/api/events", get(handle_events))
            .route("/api/cloud-gpu/chat", post(handle_cloud_chat))
            .route_layer(middleware::from_fn_with_state(
                Arc::clone(self),
                cloud_gpu_guard_for_chat,
            ));

        let cloud_routes = Router::new()
            .route("/status", get(handle_cloud_status).post(handle_cloud_status))
            .route("/parse", post(handle_cloud_parse))
            .route("/key", post(handle_cloud_key))
            .route("/connect", post(handle_cloud_connect))
            .route("/disconnect", post(handle_cloud_disconnect))
            .route("/select", post(handle_cloud_select))
            .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
            .route_layer(middleware::from_fn_with_state(
                Arc::clone(self),
                cloud_gpu_guard,
            ));

        let normal = Router::new()
            .route("/", get(handle_index))
            .route("/styles.css", get(handle_styles))
            .route("/app.js", get(handle_app_js))
            .route("/remote", get(handle_remote))
            .route("/assets/forgellama.png", get(handle_logo_png))
            .route("/assets/forgellama-512.png", get(handle_logo_512_png))
            .route("/assets/forgellama.ico", get(handle_favicon))
            .route("/assets/logo.png", get(handle_logo_png))
            .route("/favicon.ico", get(handle_favicon))
            .route("/cloud-gpu-setup.sh", get(handle_cloud_script))
            .route("/api/ping", get(handle_ping))
            .route("/api/health", get(handle_ping))
            .route("/api/focus", post(handle_focus))
            .route("/api/exit", post(handle_exit))
            .route("/api/app/update", get(handle_app_update_status))
            .route("/api/app/update/install", post(handle_app_update_install))
            .route("/api/app/update/cancel", post(handle_app_update_cancel))
            .route("/api/app/update/restart", post(handle_app_update_restart))
            .route("/api/status", get(handle_status))
            .route("/api/start", post(handle_start))
            .route("/api/stop", post(handle_stop))
            .route("/api/restart", post(handle_restart))
            .route("/api/clear-error", post(handle_clear_error))
            .route("/api/client-metrics", post(handle_client_metrics))
            .route("/api/config", get(handle_get_config).post(handle_post_config))
            .route("/api/optimize-flags", post(handle_optimize_flags))
            .route("/api/log", get(handle_log))
            .route("/api/models", get(handle_models))
            .route("/api/models/delete", post(handle_delete_model))
            .route("/api/downloads", get(handle_downloads))
            .route("/api/downloads/start", post(handle_download_start))
            .route("/api/downloads/action", post(handle_download_action))
            .route("/api/hf/search", get(handle_hf_search))
            .route("/api/hf/repo", get(handle_hf_repo))
            .route("/api/hf/token", get(handle_hf_token_get).post(handle_hf_token_post))
            .route("/api/advisor", get(handle_advisor))
            .route("/api/engine/status", get(handle_engine_status))
            .route("/api/engine/install", post(handle_engine_install))
            .route("/api/engine/cancel", post(handle_engine_cancel))
            .route("/api/open-chat", post(handle_open_chat))
            .route("/api/open-folder", post(handle_open_folder))
            .route("/api/create-shortcut", post(handle_create_shortcut))
            .route("/api/gateway/status", get(handle_gw_status))
            .route("/api/gateway/config", post(handle_gw_config))
            .route("/api/gateway/tunnel", post(handle_gw_tunnel))
            .route("/api/gateway/keys", post(handle_gw_keys))
            .route("/api/gateway/qr", get(handle_gw_qr))
            .route("/api/video/status", get(handle_video_status))
            .route("/api/video/engine/install", post(handle_video_engine_install))
            .route("/api/video/engine/cancel", post(handle_video_engine_cancel))
            .route("/api/video/packs/download", post(handle_video_pack_download))
            .route("/api/video/cancel", post(handle_video_cancel))
            .route("/api/video/enhance-prompt", post(handle_video_enhance_prompt))
            .route("/api/video/file/{name}", get(handle_video_file))
            .route("/api/video/delete", post(handle_video_delete))
            .route(
                "/api/video/generate",
                post(handle_video_generate).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
            )
            .nest("/api/cloud-gpu", cloud_routes)
            .layer(CompressionLayer::new());

        Router::new()
            .merge(streaming)
            .merge(normal)
            .layer(middleware::from_fn(localhost_cors_middleware))
            .with_state(Arc::clone(self))
    }
}

fn split_cli_flags(raw: &str) -> Result<Vec<String>, String> {
    cloudgpu::profile::ssh_fields(raw)
}

fn join_quoted_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.contains(' ') || a.contains('\t') {
                format!("\"{}\"", a)
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_active_model_max_context(cfg: &config::Config, snap: &telemetry::Snapshot) -> u32 {
    if !snap.model_path.is_empty() {
        let m = models::inspect_gguf_header(&snap.model_path);
        if m.max_context > 0 {
            return m.max_context;
        }
    }
    if let Ok(fields) = split_cli_flags(&cfg.flags) {
        for i in 0..fields.len().saturating_sub(1) {
            if fields[i] == "-m" || fields[i] == "--model" {
                let raw = fields[i + 1].trim_matches('"');
                let p = if Path::new(raw).is_absolute() || cfg.model_dir.is_empty() {
                    Path::new(raw).to_path_buf()
                } else {
                    Path::new(&cfg.model_dir).join(raw)
                };
                let m = models::inspect_gguf_header(&p.to_string_lossy());
                if m.max_context > 0 {
                    return m.max_context;
                }
                break;
            }
        }
    }
    0
}

/* ---------- Middleware ---------- */

async fn localhost_cors_middleware(req: Request, next: Next) -> Response {
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let allowed = origin.as_deref().map(is_local_origin).unwrap_or(false);

    if req.method() == Method::OPTIONS && allowed {
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::NO_CONTENT;
        apply_cors_headers(resp.headers_mut(), origin.as_deref().unwrap());
        return resp;
    }

    let mut resp = next.run(req).await;
    if allowed {
        apply_cors_headers(resp.headers_mut(), origin.as_deref().unwrap());
    }
    resp
}

fn apply_cors_headers(headers: &mut HeaderMap, origin: &str) {
    if let Ok(val) = HeaderValue::from_str(origin) {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
    }
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type, X-Forge-Cloud-Session"),
    );
    headers.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("3600"));
}

fn is_local_origin(orig: &str) -> bool {
    if orig == "null" || orig.starts_with("file://") {
        return true;
    }
    let rest = orig
        .strip_prefix("http://")
        .or_else(|| orig.strip_prefix("https://"))
        .unwrap_or("");
    if rest.is_empty() {
        return false;
    }
    let host_port = rest.split('/').next().unwrap_or("");
    let host = strip_port_from_host(host_port).to_ascii_lowercase();
    matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

fn strip_port_from_host(host_port: &str) -> &str {
    if let Some(after_bracket) = host_port.strip_prefix('[') {
        if let Some(end) = after_bracket.find(']') {
            return &after_bracket[..end];
        }
    }
    if let Some((h, _)) = host_port.rsplit_once(':') {
        return h;
    }
    host_port
}

async fn cloud_gpu_guard_for_chat(
    State(app): State<Arc<App>>,
    req: Request,
    next: Next,
) -> Response {
    if req.uri().path() == "/api/cloud-gpu/chat" {
        if let Err(resp) = verify_cloud_gpu_headers(&app, req.headers()).await {
            return resp;
        }
    }
    next.run(req).await
}

async fn cloud_gpu_guard(
    State(app): State<Arc<App>>,
    req: Request,
    next: Next,
) -> Response {
    if let Err(resp) = verify_cloud_gpu_headers(&app, req.headers()).await {
        return resp;
    }
    next.run(req).await
}

async fn verify_cloud_gpu_headers(app: &App, headers: &HeaderMap) -> Result<(), Response> {
    let host_raw = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();
    let port = *app.listen_port.read().await;
    let host_lower = host_raw.to_ascii_lowercase();

    let host_ok = if port > 0 {
        host_lower == format!("127.0.0.1:{}", port) || host_lower == format!("localhost:{}", port)
    } else {
        let h = strip_port_from_host(&host_lower);
        h == "127.0.0.1" || h == "localhost"
    };
    if !host_ok {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Cloud GPU endpoints require local loopback Host header." })),
        )
            .into_response());
    }

    if let Some(sfs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if sfs.eq_ignore_ascii_case("cross-site") {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Cross-site requests to Cloud GPU endpoints are blocked." })),
            )
                .into_response());
        }
    }

    if let Some(orig) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let o = orig.trim().to_ascii_lowercase();
        if !o.is_empty() && o != format!("http://{}", host_lower) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Origin mismatch on Cloud GPU endpoint." })),
            )
                .into_response());
        }
    }
    Ok(())
}

/* ---------- Static Handlers ---------- */

fn static_resp(content_type: &'static str, cache: &'static str, bytes: &'static [u8]) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, cache),
        ],
        bytes,
    )
        .into_response()
}

async fn handle_index() -> Response {
    static_resp("text/html; charset=utf-8", "no-cache", assets::INDEX_HTML)
}
async fn handle_styles() -> Response {
    static_resp("text/css; charset=utf-8", "no-cache", assets::STYLES_CSS)
}
async fn handle_app_js() -> Response {
    static_resp(
        "application/javascript; charset=utf-8",
        "no-cache",
        assets::APP_JS,
    )
}
async fn handle_remote() -> Response {
    static_resp("text/html; charset=utf-8", "no-cache", assets::REMOTE_HTML)
}
async fn handle_logo_png() -> Response {
    static_resp("image/png", "public, max-age=86400", assets::LOGO_PNG)
}
async fn handle_logo_512_png() -> Response {
    static_resp("image/png", "public, max-age=86400", assets::LOGO_512_PNG)
}
async fn handle_favicon() -> Response {
    static_resp("image/x-icon", "public, max-age=86400", assets::LOGO_ICO)
}
async fn handle_cloud_script() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"cloud-gpu-setup.sh\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        assets::CLOUD_GPU_SETUP_SH,
    )
        .into_response()
}

/* ---------- Core & SSE Handlers ---------- */

async fn handle_ping(State(app): State<Arc<App>>) -> impl IntoResponse {
    let port = *app.listen_port.read().await;
    Json(json!({
        "ok": true,
        "app": "forgellama-studio",
        "version": APP_VERSION,
        "pid": std::process::id(),
        "port": port,
        "dataDir": app.data_dir,
        "desktop": platform::current_desktop_name(),
    }))
}

async fn handle_focus(State(app): State<Arc<App>>) -> impl IntoResponse {
    let url = app.ui_url.read().await.clone();
    let prof = app.browser_profile_dir.clone();
    if !url.is_empty() {
        std::thread::spawn(move || {
            let _ = platform::open_app_window(&url, &prof);
        });
    }
    Json(json!({ "ok": true }))
}

async fn handle_exit(State(app): State<Arc<App>>) -> impl IntoResponse {
    app.trigger_shutdown();
    Json(json!({ "ok": true }))
}

async fn handle_status(State(app): State<Arc<App>>) -> impl IntoResponse {
    Json(app.build_status_payload().await)
}

async fn handle_events(
    State(app): State<Arc<App>>,
) -> Sse<impl futures_util::Stream<Item = Result<axum::response::sse::Event, Infallible>>> {
    let initial = serde_json::to_string(&app.build_status_payload().await).unwrap_or_default();
    let rx = app.sse_tx.subscribe();
    let app_c = Arc::clone(&app);

    let first = futures_util::stream::once(async move {
        Ok(axum::response::sse::Event::default()
            .retry(Duration::from_millis(2000))
            .data(initial))
    });

    let rest = futures_util::stream::unfold((rx, app_c), |(mut rx, app_c)| async move {
        loop {
            match tokio::time::timeout(Duration::from_secs(15), rx.recv()).await {
                Ok(Ok(msg)) => {
                    return Some((
                        Ok(axum::response::sse::Event::default().data(msg)),
                        (rx, app_c),
                    ));
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => {
                    if let Ok(fresh) = serde_json::to_string(&app_c.build_status_payload().await) {
                        return Some((
                            Ok(axum::response::sse::Event::default().data(fresh)),
                            (rx, app_c),
                        ));
                    }
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => return None,
                Err(_) => {
                    return Some((
                        Ok(axum::response::sse::Event::default().comment("keepalive")),
                        (rx, app_c),
                    ));
                }
            }
        }
    });

    Sse::new(first.chain(rest))
}

async fn handle_start(State(app): State<Arc<App>>) -> Response {
    match app.start_server().await {
        Ok(pid) => Json(json!({ "ok": true, "pid": pid })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn handle_stop(State(app): State<Arc<App>>) -> Response {
    match app.stop_server().await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn handle_restart(State(app): State<Arc<App>>) -> Response {
    match app.restart_server().await {
        Ok(pid) => Json(json!({ "ok": true, "pid": pid })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn handle_clear_error(State(app): State<Arc<App>>) -> impl IntoResponse {
    app.telemetry.clear_error().await;
    app.emit_sse_if_subscribed().await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientMetricsReq {
    #[serde(default)]
    decode_tps: f64,
    #[serde(default)]
    prefill_tps: f64,
    #[serde(default)]
    tokens: i64,
}

async fn handle_client_metrics(
    State(app): State<Arc<App>>,
    Json(req): Json<ClientMetricsReq>,
) -> impl IntoResponse {
    app.telemetry
        .record_client_speed(req.decode_tps, req.prefill_tps, req.tokens as f64)
        .await;
    app.emit_sse_if_subscribed().await;
    Json(json!({ "ok": true }))
}

/* ---------- Config & Presets ---------- */

async fn handle_get_config(State(app): State<Arc<App>>) -> impl IntoResponse {
    Json(app.build_config_payload().await)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ConfigPostReq {
    #[serde(default)]
    reset_preset: Option<String>,
    #[serde(default)]
    active_preset: Option<String>,
    #[serde(default)]
    llama_server: Option<String>,
    #[serde(default)]
    model_dir: Option<String>,
    #[serde(default)]
    flags: Option<String>,
    #[serde(default)]
    server_port: Option<u16>,
}

async fn handle_post_config(
    State(app): State<Arc<App>>,
    Json(req): Json<ConfigPostReq>,
) -> Response {
    let mut cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;

    if let Some(ref reset_id) = req.reset_preset {
        let clean_id = reset_id.trim().to_string();
        if !clean_id.is_empty() {
            cfg.preset_overrides.remove(&clean_id);
            cfg.active_preset = clean_id.clone();
            let caps = app.engine.probe_capabilities(&cfg.llama_server);
            let presets = models::build_presets(&cfg, &specs, &caps);
            if let Some(p) = presets.iter().find(|p| p.id == clean_id) {
                cfg.flags = p.flags.clone();
                cfg.server_port = config::parse_port_from_flags(&cfg.flags, cfg.server_port);
            }
            if let Err(e) = config::save(&app.data_dir, cfg.clone()) {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e })),
                )
                    .into_response();
            }
            let now_str = chrono::Local::now().format("%H:%M:%S").to_string();
            *app.last_saved_at.write().await = now_str.clone();
            *app.config.write().await = cfg.clone();
            app.telemetry
                .update_config(cfg.server_port, cfg.flags.clone())
                .await;
            app.emit_sse_if_subscribed().await;
            return Json(json!({
                "ok": true,
                "flags": cfg.flags,
                "presets": presets,
                "savedAt": now_str,
                "llamaServerExists": config::file_exists(&cfg.llama_server),
                "modelDirExists": config::dir_exists(&cfg.model_dir),
            }))
            .into_response();
        }
    }

    if let Some(exe) = req.llama_server {
        cfg.llama_server = exe.trim().to_string();
    }
    if let Some(dir) = req.model_dir {
        cfg.model_dir = dir.trim().to_string();
    }
    if let Some(ap) = req.active_preset {
        cfg.active_preset = ap.trim().to_string();
    }

    let caps = app.engine.probe_capabilities(&cfg.llama_server);

    let explicit_port = req.server_port.filter(|&p| p >= 1024);
    if let Some(flags) = req.flags {
        let port = explicit_port
            .unwrap_or_else(|| config::parse_port_from_flags(&flags, cfg.server_port));
        cfg.server_port = port;
        cfg.flags = if flags.trim().is_empty() {
            String::new()
        } else {
            config::set_port_in_flags(flags.trim(), port)
        };
    } else if let Some(port) = explicit_port {
        cfg.server_port = port;
        cfg.flags = config::set_port_in_flags(&cfg.flags, port);
    }

    if !cfg.active_preset.is_empty() && !cfg.flags.trim().is_empty() {
        let mut baseline_cfg = cfg.clone();
        baseline_cfg.preset_overrides.remove(&cfg.active_preset);
        let baseline_presets = models::build_presets(&baseline_cfg, &specs, &caps);
        let norm_saved = config::normalize_flags(&cfg.flags);
        let is_factory = baseline_presets
            .iter()
            .find(|p| p.id == cfg.active_preset)
            .map(|p| config::normalize_flags(&p.flags) == norm_saved)
            .unwrap_or(false);
        if is_factory {
            cfg.preset_overrides.remove(&cfg.active_preset);
        } else {
            cfg.preset_overrides
                .insert(cfg.active_preset.clone(), cfg.flags.clone());
        }
    }

    if let Err(e) = config::save(&app.data_dir, cfg.clone()) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response();
    }

    let presets = models::build_presets(&cfg, &specs, &caps);
    let now_str = chrono::Local::now().format("%H:%M:%S").to_string();
    *app.last_saved_at.write().await = now_str.clone();
    *app.config.write().await = cfg.clone();
    app.telemetry
        .update_config(cfg.server_port, cfg.flags.clone())
        .await;
    app.emit_sse_if_subscribed().await;

    Json(json!({
        "ok": true,
        "flags": cfg.flags,
        "presets": presets,
        "savedAt": now_str,
        "llamaServerExists": config::file_exists(&cfg.llama_server),
        "modelDirExists": config::dir_exists(&cfg.model_dir),
    }))
    .into_response()
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct OptimizeFlagsReq {
    #[serde(default)]
    preset_id: String,
    #[serde(default)]
    flags: String,
    #[serde(default)]
    profile: String,
    #[serde(default)]
    target_context: Option<u32>,
    #[serde(default)]
    model_path: String,
    #[serde(default)]
    mmproj_path: String,
    #[serde(default)]
    draft_path: String,
    #[serde(default)]
    alias: String,
    #[serde(default)]
    port: Option<u16>,
}

fn extract_flag_val(tokens: &[String], keys: &[&str]) -> String {
    for i in 0..tokens.len().saturating_sub(1) {
        if keys.contains(&tokens[i].as_str()) {
            return tokens[i + 1].trim_matches('"').to_string();
        }
    }
    String::new()
}

fn infer_draft_spec(file_name: &str) -> String {
    let low = file_name.to_lowercase();
    if low.contains("mtp") {
        "draft-mtp".to_string()
    } else if low.contains("dspark") {
        "draft-dspark".to_string()
    } else if low.contains("eagle3") {
        "draft-eagle3".to_string()
    } else if low.contains("dflash") {
        "draft-dflash".to_string()
    } else {
        "draft".to_string()
    }
}

async fn handle_optimize_flags(
    State(app): State<Arc<App>>,
    Json(req): Json<OptimizeFlagsReq>,
) -> Response {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;
    let caps = app.engine.probe_capabilities(&cfg.llama_server);

    let mut source_flags = if !req.flags.trim().is_empty() {
        req.flags.clone()
    } else {
        cfg.flags.clone()
    };

    if source_flags.trim().is_empty() && !req.preset_id.trim().is_empty() {
        let presets = models::build_presets(&cfg, &specs, &caps);
        if let Some(p) = presets.iter().find(|p| p.id == req.preset_id.trim()) {
            source_flags = p.flags.clone();
        }
    }

    let tokens = split_cli_flags(&source_flags).unwrap_or_default();
    let raw_model = if !req.model_path.trim().is_empty() {
        req.model_path.trim().trim_matches('"').to_string()
    } else {
        let from_flags = extract_flag_val(&tokens, &["-m", "--model"]);
        if from_flags.is_empty() && !req.preset_id.trim().is_empty() {
            let presets = models::build_presets(&cfg, &specs, &caps);
            if let Some(p) = presets.iter().find(|p| p.id == req.preset_id.trim()) {
                let p_tokens = split_cli_flags(&p.flags).unwrap_or_default();
                extract_flag_val(&p_tokens, &["-m", "--model"])
            } else {
                String::new()
            }
        } else {
            from_flags
        }
    };

    if raw_model.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "No model specified to optimize." })),
        )
            .into_response();
    }

    let full_model_path = if Path::new(&raw_model).is_absolute() || cfg.model_dir.trim().is_empty() {
        Path::new(&raw_model).to_path_buf()
    } else {
        Path::new(&cfg.model_dir).join(&raw_model)
    };
    if !full_model_path.is_file() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": format!("Model GGUF file not found on disk: {}", full_model_path.to_string_lossy()),
            })),
        )
            .into_response();
    }

    let full_model_s = full_model_path.to_string_lossy().to_string();
    let model_base = full_model_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&raw_model)
        .to_string();

    let raw_mmproj = if req.mmproj_path.trim() == "__none__" {
        String::new()
    } else {
        let candidate = if !req.mmproj_path.trim().is_empty() {
            req.mmproj_path.trim().trim_matches('"').to_string()
        } else {
            extract_flag_val(&tokens, &["--mmproj"])
        };
        let cand_exists = !candidate.is_empty() && {
            let p = if Path::new(&candidate).is_absolute() || cfg.model_dir.trim().is_empty() {
                Path::new(&candidate).to_path_buf()
            } else {
                Path::new(&cfg.model_dir).join(&candidate)
            };
            p.is_file()
        };
        if cand_exists {
            candidate
        } else if req.preset_id.trim() != "qwen4-text" && !cfg.model_dir.trim().is_empty() {
            models::find_matching_mmproj(&cfg.model_dir, &model_base).0
        } else {
            String::new()
        }
    };

    let raw_draft = if req.draft_path.trim() == "__none__" {
        String::new()
    } else if !req.draft_path.trim().is_empty() {
        req.draft_path.trim().trim_matches('"').to_string()
    } else {
        extract_flag_val(&tokens, &["--spec-draft-model", "-md"])
    };
    let ext_spec_type = extract_flag_val(&tokens, &["--spec-type"]);

    let profile = if req.profile.trim().is_empty() {
        "auto".to_string()
    } else {
        req.profile.trim().to_ascii_lowercase()
    };
    let port = req
        .port
        .filter(|&p| p >= 1024)
        .unwrap_or_else(|| config::parse_port_from_flags(&source_flags, cfg.server_port));
    let alias = if !req.alias.trim().is_empty() {
        req.alias.trim().to_string()
    } else {
        let a = extract_flag_val(&tokens, &["--alias", "-a"]);
        if a.is_empty() {
            model_base
                .trim_end_matches(".gguf")
                .trim_end_matches(".GGUF")
                .to_lowercase()
        } else {
            a
        }
    };
    let model_dir = cfg.model_dir.clone();
    let target_context = req.target_context;

    let optimized = tokio::task::spawn_blocking(move || {
        let meta = models::inspect_gguf_header(&full_model_s);
        let kind = models::classify_gguf_kind(&model_base, &full_model_s, &meta);
        if kind == "mmproj" || kind == "auxiliary" {
            return Err(format!(
                "{} is classified as '{}' and cannot be launched as a standalone model.",
                model_base, kind
            ));
        }

        let m_dir = full_model_path
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or(&model_dir);
        let model_size_gb = models::model_disk_size_gb(m_dir, &model_base);
        let (mmproj_file, mmproj_size_gb) = if !raw_mmproj.is_empty() {
            let mm_p = if Path::new(&raw_mmproj).is_absolute() || model_dir.trim().is_empty() {
                Path::new(&raw_mmproj).to_path_buf()
            } else {
                Path::new(&model_dir).join(&raw_mmproj)
            };
            if mm_p.is_file() {
                let mm_dir = mm_p.parent().and_then(|p| p.to_str()).unwrap_or(&model_dir);
                let mm_fn = mm_p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&raw_mmproj);
                let sz = models::model_disk_size_gb(mm_dir, mm_fn);
                (raw_mmproj, sz)
            } else {
                (String::new(), 0.0)
            }
        } else {
            (String::new(), 0.0)
        };

        let (draft_file, draft_spec_type, draft_size_gb) = if !raw_draft.is_empty() {
            let dr_p = if Path::new(&raw_draft).is_absolute() || model_dir.trim().is_empty() {
                Path::new(&raw_draft).to_path_buf()
            } else {
                Path::new(&model_dir).join(&raw_draft)
            };
            if dr_p.is_file() {
                let dr_dir = dr_p.parent().and_then(|p| p.to_str()).unwrap_or(&model_dir);
                let dr_fn = dr_p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&raw_draft);
                let sz = models::model_disk_size_gb(dr_dir, dr_fn);
                let st = if !ext_spec_type.is_empty() {
                    ext_spec_type
                } else {
                    infer_draft_spec(&raw_draft)
                };
                (raw_draft, st, sz)
            } else {
                (String::new(), String::new(), 0.0)
            }
        } else if profile != "safe" && !model_dir.trim().is_empty() {
            models::find_matching_draft(&model_dir, &model_base).unwrap_or_default()
        } else {
            (String::new(), String::new(), 0.0)
        };

        let opt_req = optimizer::OptimizeRequest {
            model_file: raw_model,
            model_size_gb,
            meta,
            mmproj_file,
            mmproj_size_gb,
            draft_file,
            draft_spec_type,
            draft_size_gb,
            port,
            alias,
            profile,
            target_context,
        };
        Ok(optimizer::optimize_for_model(&opt_req, &specs, &caps))
    })
    .await;

    match optimized {
        Ok(Ok(res)) => {
            let mut val = serde_json::to_value(&res).unwrap_or_else(|_| json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("ok".into(), json!(true));
            }
            Json(val).into_response()
        }
        Ok(Err(err)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": err })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

/* ---------- Logs, Models, Downloads, HF, Advisor ---------- */

#[derive(Deserialize, Default)]
struct LogQuery {
    n: Option<usize>,
}

async fn handle_log(
    State(app): State<Arc<App>>,
    axum::extract::Query(q): axum::extract::Query<LogQuery>,
) -> impl IntoResponse {
    let lines = q.n.unwrap_or(350).clamp(10, 2000);
    let log_path = app.log_path.clone();
    let text = tokio::task::spawn_blocking(move || telemetry::read_log_tail(&log_path, 262_144, lines))
        .await
        .unwrap_or_default();
    Json(json!({ "ok": true, "text": text }))
}

async fn handle_models(State(app): State<Arc<App>>) -> impl IntoResponse {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let running_cmd = match snap.pid {
        Some(pid) if pid > 0 => tokio::task::spawn_blocking(move || platform::get_process_command_line(pid))
            .await
            .unwrap_or_default(),
        _ => String::new(),
    };
    let dl = app.downloads.clone();
    let model_dir = cfg.model_dir.clone();
    let model_path = snap.model_path.clone();

    let inv = tokio::task::spawn_blocking(move || {
        models::scan_inventory(
            &model_dir,
            &running_cmd,
            &model_path,
            Some(move |p: &str| dl.is_part_file_active(p)),
        )
    })
    .await
    .unwrap_or_default();

    let mut val = serde_json::to_value(&inv).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("ok".into(), json!(true));
    }
    Json(val)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteModelReq {
    id: String,
    #[serde(default)]
    force_stop: bool,
}

async fn handle_delete_model(
    State(app): State<Arc<App>>,
    Json(req): Json<DeleteModelReq>,
) -> Response {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let running_cmd = match snap.pid {
        Some(pid) if pid > 0 => tokio::task::spawn_blocking(move || platform::get_process_command_line(pid))
            .await
            .unwrap_or_default(),
        _ => String::new(),
    };

    let dl = app.downloads.clone();
    let md_scan = cfg.model_dir.clone();
    let mp_scan = snap.model_path.clone();
    let inv = tokio::task::spawn_blocking(move || {
        models::scan_inventory(
            &md_scan,
            &running_cmd,
            &mp_scan,
            Some(move |p: &str| dl.is_part_file_active(p)),
        )
    })
    .await
    .unwrap_or_default();

    let is_in_use = inv
        .models
        .iter()
        .find(|m| m.id == req.id)
        .map(|m| m.in_use)
        .unwrap_or(false);
    if is_in_use && req.force_stop {
        let _ = app.stop_server().await;
    }

    let model_dir = cfg.model_dir.clone();
    let model_id = req.id.clone();
    let force_stop = req.force_stop;
    let inv_after = if is_in_use && force_stop {
        let mut copy = inv.clone();
        for m in &mut copy.models {
            if m.id == model_id {
                m.in_use = false;
            }
        }
        copy
    } else {
        inv
    };

    let res = tokio::task::spawn_blocking(move || {
        models::delete_model(&model_dir, &model_id, &inv_after, force_stop, None::<fn()>)
    })
    .await;

    match res {
        Ok(Ok((deleted, freed_gb))) => {
            app.emit_sse_if_subscribed().await;
            Json(json!({ "ok": true, "deleted": deleted, "freedGB": freed_gb })).into_response()
        }
        Ok(Err(e)) => {
            let st = StatusCode::from_u16(e.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            (st, Json(json!({ "ok": false, "error": e.message }))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn handle_downloads(State(app): State<Arc<App>>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "jobs": app.downloads.list(),
        "summary": app.downloads.summary(),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartDownloadReq {
    repo_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    quant: String,
    #[serde(default)]
    files: Vec<hf::RepoFile>,
    #[serde(default)]
    mmproj: Option<hf::MmprojItem>,
    #[serde(default)]
    draft: Option<hf::DraftItem>,
}

async fn handle_download_start(
    State(app): State<Arc<App>>,
    Json(req): Json<StartDownloadReq>,
) -> Response {
    let cfg = app.config.read().await.clone();
    if cfg.model_dir.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Model folder path is not configured." })),
        )
            .into_response();
    }
    if req.repo_id.trim().is_empty() || req.files.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Missing repository ID or files list." })),
        )
            .into_response();
    }
    if let Err(e) = std::fs::create_dir_all(&cfg.model_dir) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response();
    }

    let mut dl_files = Vec::new();
    for f in &req.files {
        let raw_name = if !f.save_as.trim().is_empty() {
            &f.save_as
        } else {
            &f.file_name
        };
        let safe_name = Path::new(raw_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&f.file_name)
            .to_string();
        if safe_name.is_empty() || f.path.trim().is_empty() {
            continue;
        }
        dl_files.push(hf::DownloadFile {
            url: hf::build_download_url(&req.repo_id, &f.path),
            dest_path: Path::new(&cfg.model_dir)
                .join(&safe_name)
                .to_string_lossy()
                .to_string(),
            file_name: safe_name,
            size_bytes: f.size,
            downloaded_bytes: 0,
            done: false,
        });
    }

    if let Some(mm) = &req.mmproj {
        if !mm.path.trim().is_empty() && !mm.installed {
            let raw_name = if !mm.save_as.trim().is_empty() {
                &mm.save_as
            } else {
                &mm.file_name
            };
            let safe_name = Path::new(raw_name)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&mm.file_name)
                .to_string();
            if !safe_name.is_empty() {
                dl_files.push(hf::DownloadFile {
                    url: hf::build_download_url(&req.repo_id, &mm.path),
                    dest_path: Path::new(&cfg.model_dir)
                        .join(&safe_name)
                        .to_string_lossy()
                        .to_string(),
                    file_name: safe_name,
                    size_bytes: mm.size,
                    downloaded_bytes: 0,
                    done: false,
                });
            }
        }
    }

    if let Some(dr) = &req.draft {
        if !dr.path.trim().is_empty() && !dr.installed {
            let raw_name = if !dr.save_as.trim().is_empty() {
                &dr.save_as
            } else {
                &dr.file_name
            };
            let safe_name = Path::new(raw_name)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&dr.file_name)
                .to_string();
            if !safe_name.is_empty() {
                dl_files.push(hf::DownloadFile {
                    url: hf::build_download_url(&req.repo_id, &dr.path),
                    dest_path: Path::new(&cfg.model_dir)
                        .join(&safe_name)
                        .to_string_lossy()
                        .to_string(),
                    file_name: safe_name,
                    size_bytes: dr.size,
                    downloaded_bytes: 0,
                    done: false,
                });
            }
        }
    }

    if dl_files.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "No valid GGUF files specified for download." })),
        )
            .into_response();
    }

    let id = app
        .downloads
        .enqueue(req.repo_id, req.title, req.quant, dl_files);
    app.emit_sse_if_subscribed().await;
    Json(json!({ "ok": true, "id": id })).into_response()
}

#[derive(Deserialize)]
struct DownloadActionReq {
    #[serde(default)]
    id: String,
    action: String,
}

async fn handle_download_action(
    State(app): State<Arc<App>>,
    Json(req): Json<DownloadActionReq>,
) -> impl IntoResponse {
    let changed = app.downloads.action(&req.id, &req.action);
    app.emit_sse_if_subscribed().await;
    Json(json!({ "ok": true, "changed": changed }))
}

#[derive(Deserialize, Default)]
struct HfSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    sort: String,
}

async fn handle_hf_search(
    State(app): State<Arc<App>>,
    axum::extract::Query(q): axum::extract::Query<HfSearchQuery>,
) -> impl IntoResponse {
    let tok = app.config.read().await.hf_token.clone();
    Json(hf::search(&q.q, &q.sort, &tok).await)
}

#[derive(Deserialize)]
struct HfRepoQuery {
    repo: String,
}

async fn handle_hf_repo(
    State(app): State<Arc<App>>,
    axum::extract::Query(q): axum::extract::Query<HfRepoQuery>,
) -> impl IntoResponse {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;
    Json(hf::inspect_repo(&q.repo, &cfg.model_dir, &cfg.hf_token, &specs).await)
}

async fn handle_hf_token_get(State(app): State<Arc<App>>) -> impl IntoResponse {
    let tok = app.config.read().await.hf_token.clone();
    Json(json!({
        "ok": true,
        "hasToken": !tok.is_empty(),
        "masked": mask_secret(&tok),
    }))
}

#[derive(Deserialize)]
struct TokenPostReq {
    #[serde(default)]
    token: String,
}

async fn handle_hf_token_post(
    State(app): State<Arc<App>>,
    Json(req): Json<TokenPostReq>,
) -> Response {
    let clean = req.token.trim().to_string();
    let mut cfg = app.config.read().await.clone();
    cfg.hf_token = clean.clone();
    if let Err(e) = config::save(&app.data_dir, cfg.clone()) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response();
    }
    *app.config.write().await = cfg;
    app.downloads.set_token(&clean);
    Json(json!({
        "ok": true,
        "hasToken": !clean.is_empty(),
        "masked": mask_secret(&clean),
    }))
    .into_response()
}

fn mask_secret(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "*".repeat(chars.len());
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{}••••{}", head, tail)
}

async fn handle_advisor(State(app): State<Arc<App>>) -> impl IntoResponse {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;
    let md1 = cfg.model_dir.clone();
    let md2 = cfg.model_dir.clone();
    let dl = app.downloads.clone();

    let (disk, inv) = tokio::join!(
        tokio::task::spawn_blocking(move || platform::get_disk_space(&md1)),
        tokio::task::spawn_blocking(move || {
            models::scan_inventory(
                &md2,
                "",
                "",
                Some(move |p: &str| dl.is_part_file_active(p)),
            )
        }),
    );
    let disk = disk.unwrap_or_default();
    let inv = inv.unwrap_or_default();
    let names: Vec<String> = inv.models.into_iter().map(|m| m.name).collect();
    Json(advisor::evaluate(&specs, disk.disk_free_gb, &names))
}

/* ---------- Engine Installer ---------- */

async fn handle_engine_status(State(app): State<Arc<App>>) -> impl IntoResponse {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;
    Json(app.engine.get_detailed_status(&cfg, &specs).await)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct EngineInstallReq {
    #[serde(default)]
    variant: String,
    #[serde(default)]
    variant_id: String,
    #[serde(default)]
    target_dir: String,
    #[serde(default)]
    cudart_only: bool,
}

async fn handle_engine_install(
    State(app): State<Arc<App>>,
    Json(req): Json<EngineInstallReq>,
) -> Response {
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;
    let chosen_variant = if !req.variant.trim().is_empty() {
        req.variant
    } else {
        req.variant_id
    };
    let opts = engine::InstallOptions {
        data_dir: app.data_dir.clone(),
        variant: chosen_variant,
        target_dir: req.target_dir,
        cudart_only: req.cudart_only,
    };

    let app_cb = Arc::clone(&app);
    let res = app
        .engine
        .start_install(opts, specs, move |exe_path: String| {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let mut cfg = app_cb.config.write().await;
                    cfg.llama_server = exe_path;
                    let _ = config::save(&app_cb.data_dir, cfg.clone());
                    let port = config::parse_port_from_flags(&cfg.flags, cfg.server_port);
                    let flags = cfg.flags.clone();
                    drop(cfg);
                    app_cb.telemetry.update_config(port, flags).await;
                    app_cb.emit_sse_if_subscribed().await;
                });
            }
        })
        .await;

    match res {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn handle_engine_cancel(State(app): State<Arc<App>>) -> impl IntoResponse {
    let cancelled = app.engine.cancel_install().await;
    app.emit_sse_if_subscribed().await;
    Json(json!({ "ok": true, "cancelled": cancelled }))
}

/* ---------- OS Utilities ---------- */

async fn handle_open_chat(State(app): State<Arc<App>>) -> impl IntoResponse {
    let snap = app.telemetry.get_snapshot().await;
    let url = format!("http://127.0.0.1:{}/", snap.port);
    let prof = app.browser_profile_dir.clone();
    std::thread::spawn(move || {
        let _ = platform::open_app_window(&url, &prof);
    });
    Json(json!({ "ok": true, "url": format!("http://127.0.0.1:{}/", snap.port) }))
}

#[derive(Deserialize)]
struct OpenFolderReq {
    target: String,
}

async fn handle_open_folder(
    State(app): State<Arc<App>>,
    Json(req): Json<OpenFolderReq>,
) -> impl IntoResponse {
    let cfg = app.config.read().await.clone();
    let dir = match req.target.as_str() {
        "models" => cfg.model_dir,
        "engine" => Path::new(&app.data_dir)
            .join("engine")
            .to_string_lossy()
            .to_string(),
        "videos" => video::runner::videos_dir(&app.data_dir)
            .to_string_lossy()
            .to_string(),
        "video-models" => video::catalog::video_models_root(&cfg.model_dir)
            .to_string_lossy()
            .to_string(),
        _ => app.data_dir.clone(),
    };
    let _ = std::fs::create_dir_all(&dir);
    std::thread::spawn(move || {
        let _ = platform::open_folder(&dir);
    });
    Json(json!({ "ok": true }))
}

async fn handle_create_shortcut(State(app): State<Arc<App>>) -> impl IntoResponse {
    let ico = app.icon_path.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let exe = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .to_string();
        platform::create_desktop_shortcut(&exe, &ico)
    })
    .await;
    match res {
        Ok(Ok(path)) => Json(json!({ "ok": true, "path": path })).into_response(),
        Ok(Err(e)) => Json(json!({ "ok": false, "error": e })).into_response(),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })).into_response(),
    }
}

/* ---------- Gateway Routes ---------- */

async fn handle_gw_status(State(app): State<Arc<App>>) -> impl IntoResponse {
    Json(app.gateway.get_detailed_status())
}

async fn handle_gw_config(
    State(app): State<Arc<App>>,
    Json(patch): Json<gateway::ConfigPatch>,
) -> Response {
    match app.gateway.update_config(patch).await {
        Ok(status) => {
            platform::set_prevent_sleep(status.prevent_sleep);
            app.emit_sse_if_subscribed().await;
            Json(json!({ "ok": true, "status": status })).into_response()
        }
        Err(status) => {
            let err_msg = if status.listen_error.is_empty() {
                "Could not update gateway settings.".to_string()
            } else {
                status.listen_error.clone()
            };
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": err_msg, "status": status })),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct TunnelActionReq {
    action: String,
}

async fn handle_gw_tunnel(
    State(app): State<Arc<App>>,
    Json(req): Json<TunnelActionReq>,
) -> Response {
    let res = if req.action == "stop" {
        app.gateway.stop_tunnel();
        Ok(())
    } else {
        app.gateway.clone().start_tunnel().await
    };
    let status = app.gateway.get_detailed_status();
    app.emit_sse_if_subscribed().await;
    match res {
        Ok(()) => Json(json!({ "ok": true, "status": status })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e, "status": status })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct KeyActionReq {
    action: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    id: String,
}

async fn handle_gw_keys(
    State(app): State<Arc<App>>,
    Json(req): Json<KeyActionReq>,
) -> Response {
    if req.action == "revoke" {
        return match app.gateway.revoke_key(&req.id) {
            Ok(removed) => {
                let status = app.gateway.get_detailed_status();
                app.emit_sse_if_subscribed().await;
                if removed {
                    Json(json!({ "ok": true, "status": status })).into_response()
                } else {
                    (
                        StatusCode::NOT_FOUND,
                        Json(json!({ "ok": false, "error": "API key not found", "status": status })),
                    )
                        .into_response()
                }
            }
            Err(e) => (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": e })),
            )
                .into_response(),
        };
    }
    match app.gateway.create_key(&req.name) {
        Ok(key) => {
            let status = app.gateway.get_detailed_status();
            app.emit_sse_if_subscribed().await;
            Json(json!({ "ok": true, "key": key, "status": status })).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct QrQuery {
    text: String,
}

async fn handle_gw_qr(axum::extract::Query(q): axum::extract::Query<QrQuery>) -> Response {
    let txt = q.text.trim();
    if txt.is_empty() || txt.len() > 2048 {
        return (StatusCode::BAD_REQUEST, "Invalid QR payload").into_response();
    }
    match qrcode::render_svg(txt, 4) {
        Ok(svg) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            svg,
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

/* ---------- Cloud GPU Handlers ---------- */

async fn handle_cloud_status(State(app): State<Arc<App>>) -> impl IntoResponse {
    Json(app.cloud_gpu.snapshot().await)
}

#[derive(Deserialize)]
struct CloudParseReq {
    #[serde(default)]
    command: String,
}

async fn handle_cloud_parse(Json(req): Json<CloudParseReq>) -> Response {
    match cloudgpu::parse_ssh_command(&req.command) {
        Ok(prof) => Json(prof).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn handle_cloud_key(State(app): State<Arc<App>>) -> Response {
    let snap = app.cloud_gpu.snapshot().await;
    match app.cloud_gpu.public_key().await {
        Ok(pk) => Json(json!({
            "publicKey": pk,
            "path": snap.profile.key_path,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response(),
    }
}

async fn handle_cloud_connect(
    State(app): State<Arc<App>>,
    Json(prof): Json<cloudgpu::Profile>,
) -> Response {
    match app.cloud_gpu.connect(Some(prof)).await {
        Ok(snap) => {
            app.emit_sse_if_subscribed().await;
            Json(snap).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn handle_cloud_disconnect(State(app): State<Arc<App>>) -> impl IntoResponse {
    let snap = app.cloud_gpu.disconnect().await;
    app.emit_sse_if_subscribed().await;
    Json(snap)
}

#[derive(Deserialize)]
struct CloudSelectReq {
    #[serde(default)]
    cloud: bool,
}

async fn handle_cloud_select(
    State(app): State<Arc<App>>,
    Json(req): Json<CloudSelectReq>,
) -> Response {
    match app.cloud_gpu.select(req.cloud).await {
        Ok(snap) => {
            app.emit_sse_if_subscribed().await;
            Json(snap).into_response()
        }
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "error": e }))).into_response(),
    }
}

async fn handle_cloud_chat(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let session = headers
        .get("x-forge-cloud-session")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let target = match app.cloud_gpu.chat_target(session).await {
        Ok(t) => t,
        Err((code, msg)) => {
            let st = StatusCode::from_u16(code).unwrap_or(StatusCode::FORBIDDEN);
            return (st, Json(json!({ "error": msg }))).into_response();
        }
    };

    let url = format!("{}/v1/chat/completions", target);
    let upstream = match app
        .http_client
        .post(&url)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("Cloud GPU chat request failed: {}", e) })),
            )
                .into_response();
        }
    };

    let ctype = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let lower_ct = ctype.to_ascii_lowercase();
    if !lower_ct.starts_with("application/json") && !lower_ct.starts_with("text/event-stream") {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "Unexpected Content-Type from Cloud GPU upstream server." })),
        )
            .into_response();
    }

    let status = StatusCode::from_u16(upstream.status().as_u16())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let byte_stream = upstream
        .bytes_stream()
        .map(|res| res.map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e)));

    let mut resp = Response::new(Body::from_stream(byte_stream));
    *resp.status_mut() = status;
    if let Ok(hv) = HeaderValue::from_str(&ctype) {
        resp.headers_mut().insert(header::CONTENT_TYPE, hv);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp
}

/* ---------- Video Studio Routes ---------- */

async fn handle_video_status(State(app): State<Arc<App>>) -> impl IntoResponse {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;
    let dl = app.downloads.clone();
    let payload = app
        .video
        .full_status(&cfg.model_dir, &specs, |p| dl.is_part_file_active(p))
        .await;
    Json(payload)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VideoEngineInstallReq {
    #[serde(default)]
    variant: String,
}

async fn handle_video_engine_install(
    State(app): State<Arc<App>>,
    Json(req): Json<VideoEngineInstallReq>,
) -> Response {
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;
    match app
        .video
        .engine
        .start_install(req.variant, specs, app.video.notify_tx())
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn handle_video_engine_cancel(State(app): State<Arc<App>>) -> impl IntoResponse {
    app.video.engine.cancel().await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VideoPackDownloadReq {
    pack_id: String,
    #[serde(default)]
    include_audio: Option<bool>,
}

async fn handle_video_pack_download(
    State(app): State<Arc<App>>,
    Json(req): Json<VideoPackDownloadReq>,
) -> Response {
    let cfg = app.config.read().await.clone();
    if cfg.model_dir.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Model folder path is not configured." })),
        )
            .into_response();
    }
    let Some(pack) = video::catalog::find_pack(req.pack_id.trim()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Unknown video model pack." })),
        )
            .into_response();
    };

    let want_audio = req.include_audio.unwrap_or(true);
    let mut dl_files = Vec::new();
    for f in &pack.files {
        if f.role == "audio_vae" && !want_audio {
            continue;
        }
        let dest = video::catalog::pack_file_abs_path(&cfg.model_dir, &f.save_rel_path);
        let dest_s = dest.to_string_lossy().into_owned();
        let already = video::catalog::is_pack_file_complete(&dest, f.size_bytes)
            && hf::verify_downloaded_model_file(&dest_s, &dest_s).is_ok();
        if already {
            continue;
        }
        if let Some(parent) = dest.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                )
                    .into_response();
            }
        }
        let file_name = dest
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&f.save_rel_path)
            .to_string();
        dl_files.push(hf::DownloadFile {
            url: hf::build_download_url(&f.repo_id, &f.repo_path),
            dest_path: dest.to_string_lossy().into_owned(),
            file_name,
            size_bytes: f.size_bytes,
            downloaded_bytes: 0,
            done: false,
        });
    }

    if dl_files.is_empty() {
        return Json(json!({ "ok": true, "alreadyInstalled": true })).into_response();
    }

    let id = app.downloads.enqueue(
        format!("video:{}", pack.id),
        pack.name,
        pack.badge,
        dl_files,
    );
    app.emit_sse_if_subscribed().await;
    Json(json!({ "ok": true, "id": id })).into_response()
}

async fn handle_video_generate(
    State(app): State<Arc<App>>,
    Json(req): Json<video::runner::GenerateVideoReq>,
) -> Response {
    let cfg = app.config.read().await.clone();
    let snap = app.telemetry.get_snapshot().await;
    let specs = app.live_specs(&snap).await;

    let llm_running = snap.status == "ready" || snap.status == "generating" || snap.status == "loading";
    let mut paused_llm = false;
    if req.pause_llm == Some(true) && llm_running {
        if app.stop_server().await.is_ok() {
            paused_llm = true;
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
    }
    let resume_after = req.resume_llm_after.unwrap_or(true);
    let app_c = Arc::clone(&app);
    let rt_handle = tokio::runtime::Handle::try_current().ok();

    match app
        .video
        .start_render(req, &cfg.model_dir, &specs, paused_llm, move |did_pause| {
            if did_pause && resume_after {
                if let Some(h) = rt_handle {
                    h.spawn(async move {
                        let _ = app_c.start_server().await;
                    });
                }
            }
        })
        .await
    {
        Ok(job) => Json(json!({ "ok": true, "job": job })).into_response(),
        Err(e) => {
            if paused_llm && resume_after {
                let app_r = Arc::clone(&app);
                tokio::spawn(async move {
                    let _ = app_r.start_server().await;
                });
            }
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": e })),
            )
                .into_response()
        }
    }
}

async fn handle_video_cancel(State(app): State<Arc<App>>) -> impl IntoResponse {
    app.video.runner.cancel(&app.video.notify_tx()).await;
    Json(json!({ "ok": true }))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct EnhancePromptReq {
    prompt: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    enable_audio: bool,
}

async fn handle_video_enhance_prompt(
    State(app): State<Arc<App>>,
    Json(req): Json<EnhancePromptReq>,
) -> Response {
    let raw = req.prompt.trim();
    if raw.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "Write a short scene idea first before enhancing." })),
        )
            .into_response();
    }

    let snap = app.telemetry.get_snapshot().await;
    let cloud = app.cloud_gpu.snapshot().await;
    let (target_url, model_name, active) = if cloud.active && cloud.state == "ready" {
        (
            format!("http://127.0.0.1:{}/v1/chat/completions", cloud.profile.local_port),
            cloud.model,
            true,
        )
    } else if snap.status == "ready" || snap.status == "generating" {
        let port = if snap.port > 0 { snap.port } else { 9931 };
        (
            format!("http://127.0.0.1:{port}/v1/chat/completions"),
            snap.model,
            true,
        )
    } else {
        (String::new(), String::new(), false)
    };

    if !active {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": "Start your local AI server first to use AI Prompt Enhancer (or write your prompt manually)."
            })),
        )
            .into_response();
    }

    let mode_note = if req.mode == "i2v" {
        "Focus on natural subject animation and camera movement building cleanly from the reference start frame."
    } else if req.mode == "flf2v" {
        "Describe smooth motion bridging from the opening pose/shot into the closing composition."
    } else {
        "Describe subject details, lighting, lens/camera motion, atmosphere, and pacing."
    };
    let audio_note = if req.enable_audio {
        " Also end with a vivid description of matching synchronized ambient sound effects and music."
    } else {
        ""
    };

    let sys = format!(
        "You are an expert AI video director. Rewrite the user's short idea into ONE cohesive, detailed, filmable 45-85 word prompt for a local video diffusion model. {mode_note}{audio_note} Output ONLY the refined prompt text with no quotes, no headings, and no reasoning commentary."
    );
    let model_str = if model_name.is_empty() { "local" } else { model_name.as_str() };
    let body = json!({
        "model": model_str,
        "messages": [
            { "role": "system", "content": sys },
            { "role": "user", "content": raw }
        ],
        "max_tokens": 240,
        "temperature": 0.7,
        "chat_template_kwargs": { "enable_thinking": false }
    });

    let mut resp_res = app
        .http_client
        .post(&target_url)
        .timeout(Duration::from_secs(45))
        .json(&body)
        .send()
        .await;

    // Fallback without chat_template_kwargs if the endpoint rejects custom template kwargs with HTTP 400
    if let Ok(ref r) = resp_res {
        if r.status() == StatusCode::BAD_REQUEST {
            let plain_body = json!({
                "model": model_str,
                "messages": [
                    { "role": "system", "content": sys },
                    { "role": "user", "content": raw }
                ],
                "max_tokens": 240,
                "temperature": 0.7
            });
            resp_res = app
                .http_client
                .post(&target_url)
                .timeout(Duration::from_secs(45))
                .json(&plain_body)
                .send()
                .await;
        }
    }

    match resp_res {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(val) = resp.json::<Value>().await {
                let mut text = val["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if let Some(end_think) = text.rfind("</think>") {
                    text = text[end_think + 8..].trim().to_string();
                }
                text = text
                    .trim_matches(|c| c == '"' || c == '\'')
                    .trim()
                    .to_string();
                if !text.is_empty() {
                    return Json(json!({ "ok": true, "enhanced": text, "prompt": text })).into_response();
                }
            }
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "ok": false, "error": "Local LLM returned an empty enhancement." })),
            )
                .into_response()
        }
        Ok(resp) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": format!("Local LLM returned HTTP {}", resp.status().as_u16()) })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": format!("Could not reach local LLM: {e}") })),
        )
            .into_response(),
    }
}

fn parse_byte_range(hdr: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = hdr.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (a, b) = first.split_once('-')?;
    if a.is_empty() {
        let suffix = b.trim().parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start = a.trim().parse::<u64>().ok()?;
    if start >= total {
        return None;
    }
    let end = if b.trim().is_empty() {
        total - 1
    } else {
        b.trim().parse::<u64>().ok()?.min(total - 1)
    };
    if start > end {
        None
    } else {
        Some((start, end))
    }
}

async fn handle_video_file(
    State(app): State<Arc<App>>,
    AxumPath(name): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let Some(path) = video::runner::safe_video_path(&app.data_dir, &name) else {
        return (StatusCode::BAD_REQUEST, "Invalid video filename").into_response();
    };
    let Ok(mut file) = tokio::fs::File::open(&path).await else {
        return (StatusCode::NOT_FOUND, "Video not found").into_response();
    };
    let Ok(meta) = file.metadata().await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Could not inspect video").into_response();
    };
    let total = meta.len();
    let ctype = video::runner::content_type_for_video(&name);

    let (status, start, len) = if let Some(rng_hv) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some((s, e)) = parse_byte_range(rng_hv, total) {
            if file.seek(std::io::SeekFrom::Start(s)).await.is_err() {
                return (StatusCode::INTERNAL_SERVER_ERROR, "Seek failed").into_response();
            }
            (StatusCode::PARTIAL_CONTENT, s, e - s + 1)
        } else {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{total}")) {
                resp.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            return resp;
        }
    } else {
        (StatusCode::OK, 0, total)
    };

    let reader = file.take(len);
    let stream = futures_util::stream::unfold(Some(reader), |opt| async move {
        let mut r = opt?;
        let mut buf = vec![0u8; 65_536];
        match r.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buf)), Some(r)))
            }
            Err(e) => Some((Err(e), None)),
        }
    });

    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(v) = HeaderValue::from_str(&len.to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    if status == StatusCode::PARTIAL_CONTENT {
        let end = start + len - 1;
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")) {
            h.insert(header::CONTENT_RANGE, v);
        }
    }
    resp
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VideoDeleteReq {
    file_name: String,
}

async fn handle_video_delete(
    State(app): State<Arc<App>>,
    Json(req): Json<VideoDeleteReq>,
) -> Response {
    match video::runner::delete_video(&app.data_dir, &req.file_name) {
        Ok(()) => {
            let _ = app.video.notify_tx().send(());
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

/* ---------- App Self-Updater Handlers ---------- */

#[derive(Deserialize, Default)]
struct UpdateCheckQuery {
    #[serde(default)]
    refresh: Option<String>,
}

async fn handle_app_update_status(
    State(app): State<Arc<App>>,
    axum::extract::Query(q): axum::extract::Query<UpdateCheckQuery>,
) -> impl IntoResponse {
    let want_refresh = matches!(
        q.refresh.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1") | Some("true") | Some("yes")
    );
    if want_refresh {
        Json(app.updater.check_for_updates(true).await)
    } else {
        let cur = app.updater.status().await;
        if cur.latest_version.is_empty() && cur.state == "idle" {
            Json(app.updater.check_for_updates(false).await)
        } else {
            Json(cur)
        }
    }
}

async fn handle_app_update_install(State(app): State<Arc<App>>) -> Response {
    match app.updater.start_install(app.data_dir.clone()).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn handle_app_update_cancel(State(app): State<Arc<App>>) -> impl IntoResponse {
    app.updater.cancel_install().await;
    Json(json!({ "ok": true }))
}

async fn handle_app_update_restart(State(app): State<Arc<App>>) -> Response {
    let port = *app.listen_port.read().await;
    let port_explicit = *app.port_explicit.read().await;
    let data_dir_explicit = *app.data_dir_explicit.read().await;
    match app
        .updater
        .spawn_relaunch(port, port_explicit, &app.data_dir, data_dir_explicit)
    {
        Ok(()) => {
            let a = Arc::clone(&app);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(180)).await;
                a.trigger_shutdown();
            });
            Json(json!({ "ok": true, "restarting": true })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use tower::ServiceExt;

    #[tokio::test]
    async fn test_api_routes_smoke_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_string_lossy().to_string();
        let app = App::new(data_dir, 28999);
        app.engine.set_data_dir(&app.data_dir).await;
        let router = app.build_router();

        // 1. /api/ping returns exact app discovery tag
        let resp = router
            .clone()
            .oneshot(Request::builder().uri("/api/ping").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), 1_000_000).await.unwrap();
        let ping_json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(ping_json["ok"], true);
        assert_eq!(ping_json["app"], "forgellama-studio");
        assert_eq!(ping_json["version"], APP_VERSION);

        // 2. /api/status returns merged telemetry + appVersion + engine + gateway + cloudGPU
        let status_resp = router
            .clone()
            .oneshot(Request::builder().uri("/api/status").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let st_json: Value =
            serde_json::from_slice(&to_bytes(status_resp.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(st_json["appVersion"], APP_VERSION);
        assert!(st_json.get("engine").is_some());
        assert!(st_json.get("gateway").is_some());
        assert!(st_json.get("cloudGPU").is_some());
        assert!(st_json.get("downloads").is_some());
        assert!(st_json.get("appUpdate").is_some());
        assert_eq!(st_json["appUpdate"]["currentVersion"], APP_VERSION);

        // 3. /api/config round-trip preserves changes across save + reload
        let save_req = Request::builder()
            .method("POST")
            .uri("/api/config")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"activePreset":"test-p","flags":"-m test.gguf --port 9931 -c 131072","serverPort":9931}"#,
            ))
            .unwrap();
        let resp = router.clone().oneshot(save_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let save_body: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), 1_000_000).await.unwrap()).unwrap();
        assert_eq!(save_body["ok"], true);
        assert!(save_body["flags"].as_str().unwrap().contains("131072"));

        // 4. /api/gateway/qr returns valid SVG
        let qr_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/gateway/qr?text=https%3A%2F%2Fexample.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(qr_resp.status(), StatusCode::OK);
        let qr_svg =
            String::from_utf8(to_bytes(qr_resp.into_body(), 1_000_000).await.unwrap().to_vec())
                .unwrap();
        assert!(qr_svg.contains("<svg"));

        // 5. Cloud GPU CSRF guard rejects foreign Host & cross-site Sec-Fetch-Site
        let bad_host = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cloud-gpu/status")
                    .header(header::HOST, "evil.example:28999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_host.status(), StatusCode::FORBIDDEN);

        let good_cloud = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/cloud-gpu/status")
                    .header(header::HOST, "127.0.0.1:28999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(good_cloud.status(), StatusCode::OK);

        // 6. Static HTML & logo image routes return 200 OK
        let root_resp = router
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(root_resp.status(), StatusCode::OK);
        let html =
            String::from_utf8(to_bytes(root_resp.into_body(), 2_000_000).await.unwrap().to_vec())
                .unwrap();
        assert!(html.contains("ForgeLlama Studio"));

        for asset in ["/assets/forgellama.png", "/assets/forgellama-512.png", "/assets/forgellama.ico"] {
            let a_resp = router
                .clone()
                .oneshot(Request::builder().uri(asset).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(a_resp.status(), StatusCode::OK, "asset {}", asset);
        }

        // 7. /api/optimize-flags cleanly rejects empty/missing model requests instead of panicking
        let opt_bad = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/optimize-flags")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"flags":"","profile":"auto"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(opt_bad.status(), StatusCode::BAD_REQUEST);

        app.shutdown().await;
    }

    #[test]
    fn test_diagnose_crash_log_mmproj_and_corrupt_gguf() {
        let (msg1, kind1) = telemetry::diagnose_crash_log(
            "clip_model_loader: failed to load model 'mmproj-F16.gguf': invalid magic\n",
        );
        assert_eq!(kind1, "mmproj");
        assert!(msg1.contains("Vision projector"));

        let (msg2, kind2) = telemetry::diagnose_crash_log(
            "llama_model_load: error loading model: not a valid GGUF file\n",
        );
        assert_eq!(kind2, "incomplete");
        assert!(msg2.contains("corrupted, incomplete"));
    }

    #[tokio::test]
    async fn test_video_status_range_stream_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().to_string_lossy().to_string();
        let app = App::new(data_dir.clone(), 28998);
        app.video.set_data_dir(&app.data_dir).await;
        let router = app.build_router();

        // 1. /api/video/status lists all 5 curated packs
        let st_resp = router
            .clone()
            .oneshot(Request::builder().uri("/api/video/status").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(st_resp.status(), StatusCode::OK);
        let st_json: Value =
            serde_json::from_slice(&to_bytes(st_resp.into_body(), 1_000_000).await.unwrap())
                .unwrap();
        assert_eq!(st_json["ok"], true);
        assert_eq!(st_json["packs"].as_array().unwrap().len(), 5);

        // 2. /api/video/file blocks traversal and streams HTTP 206 Range cleanly
        let trav_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/video/file/..%2Fsecret.mp4")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(trav_resp.status(), StatusCode::BAD_REQUEST);

        let vids = video::runner::videos_dir(&data_dir);
        std::fs::create_dir_all(&vids).unwrap();
        std::fs::write(vids.join("sample.mp4"), b"0123456789ABCDEF").unwrap();

        let range_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/video/file/sample.mp4")
                    .header(header::RANGE, "bytes=4-9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
        let bytes = to_bytes(range_resp.into_body(), 1000).await.unwrap();
        assert_eq!(&bytes[..], b"456789");

        // 3. /api/video/generate rejects empty prompt cleanly
        let bad_gen = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/video/generate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"packId":"fastwan22-5b","prompt":""}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_gen.status(), StatusCode::BAD_REQUEST);

        app.shutdown().await;
    }
}
