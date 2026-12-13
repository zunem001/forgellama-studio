pub mod nvml;

use crate::config;
use crate::platform::{
    self, arch_name, base_system_specs, detect_fallback_gpu, get_cpu_name, get_cpu_percent,
    get_memory_gb, get_process_command_line, get_process_stats, get_tcp_port_pid,
    hide_tokio_command, is_nvidia_spark_hardware, round1, round2, SystemSpecs,
};
use nvml::NvmlClient;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio::sync::{broadcast, watch, RwLock};

const HIST_MAX: usize = 60;

fn re_ansi() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1B\[[0-9;?]*[ -/]*[@-~]").unwrap())
}

fn re_prompt_ev() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)prompt eval time\s*=.*?(\d+(?:\.\d+)?)\s*tokens per second").unwrap()
    })
}

fn re_decode_ev() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)eval time\s*=.*?(\d+(?:\.\d+)?)\s*tokens per second").unwrap()
    })
}

fn re_alias() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?:^|\s)(?:--alias|-a)\s+"?([^\s"]+)"?"#).unwrap())
}

fn re_model_arg() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?:^|\s)(?:-m|--model)\s+(?:"([^"]+)"|(\S+))"#).unwrap())
}

fn re_nvidia_drv() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:Driver|KMD)\s+Version:\s*([0-9]+(?:\.[0-9]+)+)").unwrap())
}

fn re_nvidia_cuda() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)CUDA(?:\s+UMD)?\s+Version:\s*([0-9]+\.[0-9]+)").unwrap())
}

fn re_alloc_mib() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)allocating\s+([0-9]+(?:\.[0-9]+)?)\s*MiB").unwrap())
}

pub fn parse_nvidia_smi_header(text: &str) -> (String, String) {
    let drv = re_nvidia_drv()
        .captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();
    let cuda = re_nvidia_cuda()
        .captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();
    (drv, cuda)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Modalities {
    pub vision: bool,
    pub video: bool,
    pub tools: bool,
    pub reasoning: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub tps: Vec<f64>,
    pub vram: Vec<f64>,
    pub gpu: Vec<f64>,
    pub cpu: Vec<f64>,
    pub ram: Vec<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub status: String,
    pub pid: Option<i32>,
    pub owned: bool,
    pub port: u16,
    pub port_in_use: bool,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub health: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub model_path: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub quantization: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub build_info: String,
    pub context: u32,
    pub configured_context: u32,
    pub total_slots: usize,
    pub active_slots: usize,
    pub modalities: Modalities,
    pub uptime_sec: Option<i32>,
    pub tokens_per_sec: Option<f64>,
    pub prompt_tokens_per_sec: Option<f64>,
    pub total_tokens: i64,
    pub cached_tokens: i64,
    pub metrics_enabled: bool,
    #[serde(rename = "vramUsedMiB")]
    pub vram_used_mib: Option<i32>,
    #[serde(rename = "vramTotalMiB")]
    pub vram_total_mib: Option<i32>,
    #[serde(rename = "gpuUtil")]
    pub gpu_util: Option<i32>,
    #[serde(rename = "gpuTempC")]
    pub gpu_temp_c: Option<i32>,
    #[serde(rename = "gpuPowerW")]
    pub gpu_power_w: Option<f64>,
    #[serde(rename = "gpuName", skip_serializing_if = "String::is_empty", default)]
    pub gpu_name: String,
    #[serde(rename = "gpuBackend")]
    pub gpu_backend: String,
    #[serde(rename = "gpuDriver", skip_serializing_if = "String::is_empty", default)]
    pub gpu_driver: String,
    #[serde(rename = "cudaMaxVer", skip_serializing_if = "String::is_empty", default)]
    pub cuda_max_ver: String,
    pub unified_memory: bool,
    #[serde(rename = "ramUsedGB")]
    pub ram_used_gb: f64,
    #[serde(rename = "ramTotalGB")]
    pub ram_total_gb: f64,
    #[serde(rename = "serverRamGB")]
    pub server_ram_gb: Option<f64>,
    #[serde(rename = "cpuUtil")]
    pub cpu_util: f64,
    #[serde(rename = "cpuName")]
    pub cpu_name: String,
    #[serde(rename = "cpuCores")]
    pub cpu_cores: usize,
    pub os: String,
    pub arch: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub silicon_arch: String,
    pub log_size: u64,
    pub log_mod_unix: i64,
    pub load_progress: i32,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub load_stage: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub load_message: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub warning: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub last_error: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub last_error_kind: String,
    pub history: History,
    #[serde(skip)]
    pub specs: SystemSpecs,
}

#[derive(Debug, Clone)]
pub struct NvidiaSample {
    pub gpu_name: String,
    pub vram_used_mib: i32,
    pub vram_total_mib: i32,
    pub gpu_util: i32,
    pub has_gpu_util: bool,
    pub gpu_temp_c: i32,
    pub gpu_power_w: f64,
    pub unified_memory: bool,
    pub ram_derived: bool,
}

pub fn parse_nvidia_csv_line(
    line: &str,
    ram_used_gb: f64,
    ram_total_gb: f64,
    cpu_name: &str,
    arch: &str,
) -> Option<NvidiaSample> {
    let parts: Vec<&str> = line.trim().split(',').collect();
    if parts.len() < 4 {
        return None;
    }
    let gpu_name = parts[0].trim().to_string();
    if gpu_name.is_empty()
        || gpu_name
            .to_lowercase()
            .starts_with("nvidia-smi has failed")
    {
        return None;
    }

    let used_res = parts[1].trim().parse::<f64>();
    let tot_res = parts[2].trim().parse::<f64>();
    let util_res = parts[3].trim().parse::<f64>();

    let is_spark = is_nvidia_spark_hardware(cpu_name, &gpu_name, arch);
    let mut ram_derived = false;
    let mut unified = is_spark
        || ((tot_res.is_err() || *tot_res.as_ref().unwrap_or(&0.0) <= 0.0) && arch == "arm64");

    let mut used = used_res.as_ref().copied().unwrap_or(-1.0);
    let mut tot = tot_res.as_ref().copied().unwrap_or(-1.0);

    if !unified && (used_res.is_err() || tot_res.is_err() || tot <= 0.0) {
        return None;
    }
    if unified {
        if tot_res.is_err() || tot <= 0.0 {
            if ram_total_gb > 0.0 {
                tot = ram_total_gb * 1024.0 * 0.85;
                ram_derived = true;
            }
        } else if ram_total_gb > 0.0 && tot >= ram_total_gb * 1024.0 * 0.75 {
            unified = true;
        }
        if used_res.is_err() || used <= 0.0 {
            if ram_used_gb > 0.0 {
                used = ram_used_gb * 1024.0 * 0.85;
            }
        }
    }
    if tot <= 0.0 {
        return None;
    }

    let mut temp = -1;
    let mut power = -1.0;
    if let Some(p4) = parts.get(4) {
        if let Ok(tv) = p4.trim().parse::<f64>() {
            temp = tv.round() as i32;
        }
    }
    if let Some(p5) = parts.get(5) {
        if let Ok(pv) = p5.trim().parse::<f64>() {
            let idle_bogus = pv > 480.0
                && util_res.as_ref().map(|&u| u <= 3.0).unwrap_or(true);
            if (0.0..=800.0).contains(&pv) && !idle_bogus {
                power = round1(pv);
            }
        }
    }

    Some(NvidiaSample {
        gpu_name,
        vram_used_mib: used.max(0.0).round() as i32,
        vram_total_mib: tot.round() as i32,
        gpu_util: util_res.as_ref().map(|u| u.round() as i32).unwrap_or(0),
        has_gpu_util: util_res.is_ok(),
        gpu_temp_c: temp,
        gpu_power_w: power,
        unified_memory: unified,
        ram_derived,
    })
}

struct Inner {
    server_port: u16,
    log_path: String,
    pid_path: String,
    config_flags: String,
    owned_pid: i32,
    stop_requested: bool,
    last_error: String,
    last_error_kind: String,

    has_nvidia: bool,
    gpu_name: String,
    gpu_backend: String,
    gpu_driver: String,
    cuda_max_ver: String,
    vram_used: i32,
    vram_total: i32,
    gpu_util: i32,
    gpu_temp: i32,
    gpu_power: f64,
    unified_mem: bool,
    nvidia_ram_derived: bool,

    cached_meta_pid: i32,
    metrics_501_pid: i32,
    model_alias: String,
    model_path: String,
    quantization: String,
    build_info: String,
    total_slots: usize,
    modalities: Modalities,
    metrics_on: bool,
    cmd_line_pid: i32,
    cmd_line_norm: String,

    metrics_pid: i32,
    prev_pred_tok: f64,
    prev_pred_sec: f64,
    prev_prompt_tok: f64,
    prev_prompt_sec: f64,
    last_decode_tps: f64,
    last_prefill_tps: f64,
    total_pred_tokens: f64,
    cached_prompt_tok: f64,

    hist_tps: VecDeque<f64>,
    hist_vram: VecDeque<f64>,
    hist_gpu: VecDeque<f64>,
    hist_cpu: VecDeque<f64>,
    hist_ram: VecDeque<f64>,

    latest: Snapshot,
}

pub struct Service {
    inner: RwLock<Inner>,
    nvml: Mutex<Option<NvmlClient>>,
    client: reqwest::Client,
    tx: broadcast::Sender<Snapshot>,
    stop_tx: watch::Sender<bool>,
}

impl Service {
    pub fn new(port: u16, log_path: String, pid_path: String, flags: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(800))
            .pool_max_idle_per_host(8)
            .build()
            .unwrap();
        let (tx, _) = broadcast::channel(16);
        let (stop_tx, _) = watch::channel(false);
        get_cpu_percent();
        Self {
            inner: RwLock::new(Inner {
                server_port: port,
                log_path,
                pid_path,
                config_flags: flags,
                owned_pid: 0,
                stop_requested: false,
                last_error: String::new(),
                last_error_kind: String::new(),
                has_nvidia: false,
                gpu_name: String::new(),
                gpu_backend: String::new(),
                gpu_driver: String::new(),
                cuda_max_ver: String::new(),
                vram_used: 0,
                vram_total: 0,
                gpu_util: 0,
                gpu_temp: -1,
                gpu_power: -1.0,
                unified_mem: false,
                nvidia_ram_derived: false,
                cached_meta_pid: 0,
                metrics_501_pid: 0,
                model_alias: String::new(),
                model_path: String::new(),
                quantization: String::new(),
                build_info: String::new(),
                total_slots: 0,
                modalities: Modalities::default(),
                metrics_on: false,
                cmd_line_pid: 0,
                cmd_line_norm: String::new(),
                metrics_pid: 0,
                prev_pred_tok: -1.0,
                prev_pred_sec: -1.0,
                prev_prompt_tok: -1.0,
                prev_prompt_sec: -1.0,
                last_decode_tps: 0.0,
                last_prefill_tps: 0.0,
                total_pred_tokens: 0.0,
                cached_prompt_tok: 0.0,
                hist_tps: VecDeque::with_capacity(HIST_MAX),
                hist_vram: VecDeque::with_capacity(HIST_MAX),
                hist_gpu: VecDeque::with_capacity(HIST_MAX),
                hist_cpu: VecDeque::with_capacity(HIST_MAX),
                hist_ram: VecDeque::with_capacity(HIST_MAX),
                latest: Snapshot::default(),
            }),
            nvml: Mutex::new(NvmlClient::try_init()),
            client,
            tx,
            stop_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Snapshot> {
        self.tx.subscribe()
    }

    pub async fn update_config(&self, port: u16, flags: String) {
        let mut g = self.inner.write().await;
        g.server_port = port;
        g.config_flags = flags;
    }

    pub async fn notify_launched(&self, pid: i32) {
        let mut g = self.inner.write().await;
        g.owned_pid = pid;
        g.stop_requested = false;
        g.last_error.clear();
        g.last_error_kind.clear();
        g.cached_meta_pid = 0;
        g.metrics_501_pid = 0;
        g.metrics_pid = 0;
        g.cmd_line_pid = 0;
        g.cmd_line_norm.clear();
        g.last_decode_tps = 0.0;
        g.last_prefill_tps = 0.0;
        g.total_pred_tokens = 0.0;
        g.cached_prompt_tok = 0.0;
        g.prev_pred_tok = -1.0;
        g.prev_pred_sec = -1.0;
        g.prev_prompt_tok = -1.0;
        g.prev_prompt_sec = -1.0;
    }

    pub async fn notify_stopping(&self) {
        let mut g = self.inner.write().await;
        g.stop_requested = true;
        g.owned_pid = 0;
        g.last_error.clear();
        g.last_error_kind.clear();
        g.cmd_line_pid = 0;
        g.cmd_line_norm.clear();
    }

    pub async fn clear_error(&self) {
        let mut g = self.inner.write().await;
        g.last_error.clear();
        g.last_error_kind.clear();
    }

    pub async fn record_client_speed(&self, decode_tps: f64, prefill_tps: f64, added_tokens: f64) {
        let mut g = self.inner.write().await;
        if decode_tps > 0.0 {
            g.last_decode_tps = round2(decode_tps);
        }
        if prefill_tps > 0.0 {
            g.last_prefill_tps = round2(prefill_tps);
        }
        if !g.metrics_on && added_tokens > 0.0 {
            g.total_pred_tokens += added_tokens;
        }
    }

    pub async fn get_running_normalized_flags(&self, pid: i32) -> String {
        if pid <= 0 {
            return String::new();
        }
        {
            let g = self.inner.read().await;
            if g.cmd_line_pid == pid && !g.cmd_line_norm.is_empty() {
                return g.cmd_line_norm.clone();
            }
        }
        let raw = tokio::task::spawn_blocking(move || get_process_command_line(pid))
            .await
            .unwrap_or_default();
        if raw.is_empty() {
            return String::new();
        }
        let args = strip_leading_exe(&raw);
        let norm = config::normalize_flags(&args);
        let mut g = self.inner.write().await;
        g.cmd_line_pid = pid;
        g.cmd_line_norm = norm.clone();
        norm
    }

    fn apply_nvml_sample(&self, g: &mut Inner, s: nvml::NvmlSnapshot) {
        g.has_nvidia = true;
        g.gpu_name = s.gpu_name;
        g.gpu_backend = "cuda".to_string();
        g.vram_used = s.vram_used_mib;
        g.vram_total = s.vram_total_mib;
        if let Some(u) = s.gpu_util {
            g.gpu_util = u;
        }
        g.gpu_temp = s.gpu_temp_c;
        g.gpu_power = s.gpu_power_w;
        g.unified_mem = s.unified_memory;
        g.nvidia_ram_derived = s.ram_derived;
        if !s.driver_ver.is_empty() {
            g.gpu_driver = s.driver_ver;
        }
        if !s.cuda_max_ver.is_empty() {
            g.cuda_max_ver = s.cuda_max_ver;
        }
    }

    fn poll_nvml_once(&self) -> Option<nvml::NvmlSnapshot> {
        let guard = self.nvml.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().and_then(|c| c.poll())
    }

    pub async fn query_gpu_once_sync(&self) {
        if let Some(s) = self.poll_nvml_once() {
            let mut g = self.inner.write().await;
            self.apply_nvml_sample(&mut g, s);
            return;
        }

        if let Ok(smi) = which::which("nvidia-smi") {
            let mut cmd = TokioCommand::new(&smi);
            cmd.args([
                "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw",
                "--format=csv,noheader,nounits",
            ]);
            hide_tokio_command(&mut cmd);
            if let Ok(out) = cmd.output().await {
                if out.status.success() {
                    let line = String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .next()
                        .unwrap_or("")
                        .to_string();
                    if self.parse_nvidia_csv(&line).await {
                        let mut hcmd = TokioCommand::new(&smi);
                        hide_tokio_command(&mut hcmd);
                        if let Ok(hout) = hcmd.output().await {
                            let (drv, cuda) =
                                parse_nvidia_smi_header(&String::from_utf8_lossy(&hout.stdout));
                            if !drv.is_empty() || !cuda.is_empty() {
                                let mut g = self.inner.write().await;
                                if !drv.is_empty() {
                                    g.gpu_driver = drv;
                                }
                                if !cuda.is_empty() {
                                    g.cuda_max_ver = cuda;
                                }
                            }
                        }
                        return;
                    }
                }
            }
        }

        let base = base_system_specs();
        if base.has_gpu && base.unified_memory {
            let mut g = self.inner.write().await;
            g.gpu_name = base.gpu_name;
            g.gpu_backend = base.gpu_backend;
            g.vram_used = base.vram_used_mib;
            g.vram_total = base.vram_total_mib;
            g.unified_mem = true;
            return;
        }
        let (name, vram, backend) = detect_fallback_gpu();
        let mut g = self.inner.write().await;
        if !g.has_nvidia {
            g.gpu_name = name;
            g.vram_total = vram;
            g.gpu_backend = backend;
        }
    }

    pub fn start_background(self: &std::sync::Arc<Self>) {
        let s1 = std::sync::Arc::clone(self);
        tokio::spawn(async move { s1.gpu_loop().await });
        let s2 = std::sync::Arc::clone(self);
        tokio::spawn(async move { s2.poll_loop().await });
    }

    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
    }

    async fn gpu_loop(&self) {
        let mut stop_rx = self.stop_tx.subscribe();
        // Fast zero-subprocess NVML loop if nvml.dll / libnvidia-ml.so loaded cleanly
        if self.nvml.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            let mut tick = tokio::time::interval(Duration::from_millis(1500));
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => return,
                    _ = tick.tick() => {
                        if let Some(s) = self.poll_nvml_once() {
                            let mut g = self.inner.write().await;
                            self.apply_nvml_sample(&mut g, s);
                        }
                    }
                }
            }
        }

        let Ok(smi) = which::which("nvidia-smi") else {
            return;
        };
        loop {
            if *stop_rx.borrow() {
                return;
            }
            let mut cmd = TokioCommand::new(&smi);
            cmd.args([
                "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw",
                "--format=csv,noheader,nounits",
                "-lms",
                "1500",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
            hide_tokio_command(&mut cmd);

            let Ok(mut child) = cmd.spawn() else {
                tokio::select! {
                    _ = stop_rx.changed() => return,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => continue,
                }
            };
            if let Some(stdout) = child.stdout.take() {
                let mut reader = BufReader::new(stdout).lines();
                loop {
                    tokio::select! {
                        _ = stop_rx.changed() => {
                            let _ = child.kill().await;
                            return;
                        }
                        line_res = reader.next_line() => {
                            match line_res {
                                Ok(Some(line)) => { let _ = self.parse_nvidia_csv(&line).await; }
                                _ => break,
                            }
                        }
                    }
                }
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            tokio::select! {
                _ = stop_rx.changed() => return,
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
            }
        }
    }

    async fn parse_nvidia_csv(&self, line: &str) -> bool {
        let (used_gb, tot_gb) = get_memory_gb();
        let cpu = get_cpu_name();
        let Some(sample) = parse_nvidia_csv_line(line, used_gb, tot_gb, &cpu, arch_name()) else {
            return false;
        };
        let mut g = self.inner.write().await;
        g.has_nvidia = true;
        g.gpu_name = sample.gpu_name;
        g.gpu_backend = "cuda".to_string();
        g.vram_used = sample.vram_used_mib;
        g.vram_total = sample.vram_total_mib;
        if sample.has_gpu_util {
            g.gpu_util = sample.gpu_util;
        }
        g.gpu_temp = sample.gpu_temp_c;
        g.gpu_power = sample.gpu_power_w;
        g.unified_mem = sample.unified_memory;
        g.nvidia_ram_derived = sample.ram_derived;
        true
    }

    async fn poll_loop(&self) {
        let mut stop_rx = self.stop_tx.subscribe();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = stop_rx.changed() => return,
                _ = tick.tick() => { self.poll_once().await; }
            }
        }
    }

    pub async fn poll_once(&self) {
        let (port, owned_pid, stop_requested, log_path, pid_path, flags) = {
            let g = self.inner.read().await;
            (
                g.server_port,
                g.owned_pid,
                g.stop_requested,
                g.log_path.clone(),
                g.pid_path.clone(),
                g.config_flags.clone(),
            )
        };

        let listen_pid = get_tcp_port_pid(port);
        let mut active_pid = listen_pid;
        let mut owned_alive = false;

        if owned_pid > 0 {
            let st = get_process_stats(owned_pid);
            if st.alive {
                owned_alive = true;
                if active_pid <= 0 {
                    active_pid = owned_pid;
                }
            } else if listen_pid <= 0 && !stop_requested {
                let tail = read_log_tail(&log_path, 16384, 80);
                let (err_msg, err_kind) = diagnose_crash_log(&tail);
                let mut g = self.inner.write().await;
                if g.owned_pid == owned_pid && !g.stop_requested {
                    g.last_error = err_msg;
                    g.last_error_kind = err_kind;
                    g.owned_pid = 0;
                }
            }
        }

        let mut health_code: u16 = 0;
        let mut health_status = String::new();
        if listen_pid > 0 {
            let (body, code) = self
                .http_get(&format!("http://127.0.0.1:{port}/health"))
                .await;
            health_code = code;
            if !body.is_empty() {
                #[derive(Deserialize)]
                struct H {
                    #[serde(default)]
                    status: String,
                }
                if let Ok(h) = serde_json::from_str::<H>(&body) {
                    if !h.status.is_empty() {
                        health_status = h.status;
                    }
                }
                if health_status.is_empty() {
                    health_status = if code == 200 {
                        "ok".to_string()
                    } else {
                        "loading".to_string()
                    };
                }
            }
        }

        let is_healthy = health_code == 200 || health_status == "ok";
        let mut live_ctx: u32 = 0;
        let mut active_slots: usize = 0;
        let mut slot_count: usize = 0;
        let mut req_processing: usize = 0;

        if is_healthy && listen_pid > 0 {
            let (need_meta, skip_metrics) = {
                let g = self.inner.read().await;
                (
                    g.cached_meta_pid != listen_pid,
                    g.metrics_501_pid == listen_pid,
                )
            };
            if need_meta {
                self.fetch_static_meta(port, listen_pid).await;
            }

            let slots_url = format!("http://127.0.0.1:{port}/slots");
            let met_url = format!("http://127.0.0.1:{port}/metrics");
            let (slots_res, met_res) = if skip_metrics {
                (self.http_get(&slots_url).await, (String::new(), 0u16))
            } else {
                tokio::join!(self.http_get(&slots_url), self.http_get(&met_url))
            };

            let (slots_body, slots_code) = slots_res;
            if slots_code == 200 && !slots_body.is_empty() {
                #[derive(Deserialize)]
                struct Slot {
                    #[serde(default)]
                    n_ctx: u32,
                    #[serde(default)]
                    is_processing: bool,
                }
                if let Ok(slots) = serde_json::from_str::<Vec<Slot>>(&slots_body) {
                    slot_count = slots.len();
                    for sl in slots {
                        if live_ctx == 0 && sl.n_ctx > 0 {
                            live_ctx = sl.n_ctx;
                        }
                        if sl.is_processing {
                            active_slots += 1;
                        }
                    }
                }
            }

            if !skip_metrics {
                let (met_body, met_code) = met_res;
                if met_code == 501 {
                    let mut g = self.inner.write().await;
                    g.metrics_501_pid = listen_pid;
                    g.metrics_on = false;
                } else if met_code == 200 && !met_body.is_empty() {
                    req_processing = self.parse_prometheus(listen_pid, &met_body).await;
                }
            }
        } else if listen_pid <= 0 && !owned_alive {
            let mut g = self.inner.write().await;
            g.cached_meta_pid = 0;
            g.model_alias.clear();
            g.model_path.clear();
            g.quantization.clear();
            g.total_slots = 0;
            g.modalities = Modalities::default();
            g.metrics_on = false;
        }

        let (last_err, metrics_on) = {
            let g = self.inner.read().await;
            (g.last_error.clone(), g.metrics_on)
        };

        let status = if is_healthy {
            if active_slots > 0 || req_processing > 0 {
                "generating"
            } else {
                "ready"
            }
        } else if listen_pid > 0 || owned_alive {
            "loading"
        } else if !last_err.is_empty() {
            "error"
        } else {
            "stopped"
        };

        let mut uptime_ptr: Option<i32> = None;
        let mut server_ram_ptr: Option<f64> = None;
        if active_pid > 0 {
            let ps = get_process_stats(active_pid);
            if ps.alive {
                uptime_ptr = Some(ps.uptime_sec);
                if ps.ram_gb > 0.0 {
                    server_ram_ptr = Some(ps.ram_gb);
                }
            }
        }

        let mut is_owned = owned_pid > 0 && active_pid == owned_pid;
        if !is_owned && active_pid > 0 && !pid_path.is_empty() {
            if let Ok(raw) = std::fs::read_to_string(&pid_path) {
                if let Ok(fp) = raw.trim().parse::<i32>() {
                    if fp == active_pid {
                        is_owned = true;
                    }
                }
            }
        }

        let mut load_progress = 0;
        let mut load_stage = String::new();
        let mut load_message = String::new();
        if status == "loading" || (is_healthy && !metrics_on) {
            let tail = read_log_tail(&log_path, 24576, 140);
            if status == "loading" {
                (load_progress, load_stage, load_message) = parse_load_progress(&tail);
            }
            if is_healthy && !metrics_on && !tail.is_empty() {
                self.parse_log_speed_fallback(&tail).await;
            }
        } else if is_healthy {
            load_progress = 100;
            load_stage = "Ready".to_string();
            load_message = "Listening".to_string();
        }

        let base_specs = base_system_specs();
        let (mut log_size, mut log_mod_unix) = (0u64, 0i64);
        if !log_path.is_empty() {
            if let Ok(m) = std::fs::metadata(&log_path) {
                if !m.is_dir() {
                    log_size = m.len();
                    log_mod_unix = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                }
            }
        }

        let snap = {
            let mut g = self.inner.write().await;
            if base_specs.unified_memory && !g.has_nvidia {
                g.gpu_name = base_specs.gpu_name.clone();
                g.gpu_backend = base_specs.gpu_backend.clone();
                g.vram_used = base_specs.vram_used_mib;
                g.vram_total = base_specs.vram_total_mib;
                g.unified_mem = true;
            } else if g.has_nvidia
                && g.unified_mem
                && g.nvidia_ram_derived
                && base_specs.ram_total_gb > 0.0
            {
                g.vram_total = (base_specs.ram_total_gb * 1024.0 * 0.85).round() as i32;
                g.vram_used = (base_specs.ram_used_gb * 1024.0 * 0.85).round() as i32;
            }

            let has_gpu = g.has_nvidia || g.vram_total > 0 || g.unified_mem;
            let vram_pct = if has_gpu && g.vram_total > 0 {
                (100.0 * g.vram_used as f64) / g.vram_total as f64
            } else {
                0.0
            };
            let ram_pct = if base_specs.ram_total_gb > 0.0 {
                (100.0 * base_specs.ram_used_gb) / base_specs.ram_total_gb
            } else {
                0.0
            };
            let tps_hist = if is_healthy { g.last_decode_tps } else { 0.0 };
            let gpu_util_f = g.gpu_util as f64;
            push_hist(&mut g.hist_tps, tps_hist);
            push_hist(&mut g.hist_vram, vram_pct);
            push_hist(&mut g.hist_gpu, gpu_util_f);
            push_hist(&mut g.hist_cpu, base_specs.cpu_util);
            push_hist(&mut g.hist_ram, ram_pct);

            let mut model_name = parse_model_hint(&flags);
            if is_healthy && !g.model_alias.is_empty() {
                model_name = g.model_alias.clone();
            }
            let conf_ctx = config::parse_context_from_flags(&flags);
            let ctx_val = if live_ctx > 0 { live_ctx } else { conf_ctx };

            let tot_slots = if g.total_slots > 0 {
                g.total_slots
            } else if slot_count > 0 {
                slot_count
            } else {
                1
            };
            let act_slots = active_slots.max(req_processing);

            let (mut v_used_ptr, mut v_tot_ptr, mut g_util_ptr, mut g_temp_ptr, mut g_pow_ptr) =
                (None, None, None, None, None);
            if has_gpu && g.vram_total > 0 {
                v_used_ptr = Some(g.vram_used);
                v_tot_ptr = Some(g.vram_total);
                if g.has_nvidia {
                    g_util_ptr = Some(g.gpu_util);
                }
                if g.gpu_temp >= 0 {
                    g_temp_ptr = Some(g.gpu_temp);
                }
                if g.gpu_power >= 0.0 {
                    g_pow_ptr = Some(g.gpu_power);
                }
            }

            let mut silicon_arch = base_specs.silicon_arch.clone();
            if g.has_nvidia
                && (g.unified_mem
                    || is_nvidia_spark_hardware(&base_specs.cpu_name, &g.gpu_name, &base_specs.arch))
            {
                silicon_arch = if base_specs.arch == "arm64" {
                    "NVIDIA Spark ARM64".to_string()
                } else {
                    "NVIDIA Spark CUDA".to_string()
                };
            }

            let backend = if g.gpu_backend.is_empty() {
                base_specs.gpu_backend.clone()
            } else {
                g.gpu_backend.clone()
            };
            let mut specs = base_specs.clone();
            specs.has_gpu = has_gpu;
            specs.gpu_name = g.gpu_name.clone();
            specs.gpu_backend = backend.clone();
            specs.gpu_driver = g.gpu_driver.clone();
            specs.cuda_max_ver = g.cuda_max_ver.clone();
            specs.vram_used_mib = g.vram_used;
            specs.vram_total_mib = g.vram_total;
            specs.gpu_util = g.gpu_util;
            specs.gpu_temp_c = g.gpu_temp;
            specs.gpu_power_w = g.gpu_power;
            specs.unified_memory = g.unified_mem;
            specs.silicon_arch = silicon_arch.clone();

            let warn = if status == "loading" && listen_pid > 0 && !is_owned && !owned_alive {
                format!("Port {port} is held by external PID {listen_pid}; waiting for health check.")
            } else {
                String::new()
            };

            let snap = Snapshot {
                status: status.to_string(),
                pid: (active_pid > 0).then_some(active_pid),
                owned: is_owned,
                port,
                port_in_use: listen_pid > 0,
                health: health_status,
                model: model_name,
                model_path: g.model_path.clone(),
                quantization: g.quantization.clone(),
                build_info: g.build_info.clone(),
                context: ctx_val,
                configured_context: conf_ctx,
                total_slots: tot_slots,
                active_slots: act_slots,
                modalities: g.modalities.clone(),
                uptime_sec: uptime_ptr,
                tokens_per_sec: (is_healthy && g.last_decode_tps > 0.0)
                    .then_some(g.last_decode_tps),
                prompt_tokens_per_sec: (is_healthy && g.last_prefill_tps > 0.0)
                    .then_some(g.last_prefill_tps),
                total_tokens: g.total_pred_tokens as i64,
                cached_tokens: g.cached_prompt_tok as i64,
                metrics_enabled: g.metrics_on,
                vram_used_mib: v_used_ptr,
                vram_total_mib: v_tot_ptr,
                gpu_util: g_util_ptr,
                gpu_temp_c: g_temp_ptr,
                gpu_power_w: g_pow_ptr,
                gpu_name: g.gpu_name.clone(),
                gpu_backend: backend,
                gpu_driver: g.gpu_driver.clone(),
                cuda_max_ver: g.cuda_max_ver.clone(),
                unified_memory: g.unified_mem,
                ram_used_gb: base_specs.ram_used_gb,
                ram_total_gb: base_specs.ram_total_gb,
                server_ram_gb: server_ram_ptr,
                cpu_util: base_specs.cpu_util,
                cpu_name: base_specs.cpu_name,
                cpu_cores: base_specs.cpu_cores,
                os: base_specs.os,
                arch: base_specs.arch,
                silicon_arch,
                log_size,
                log_mod_unix,
                load_progress,
                load_stage,
                load_message,
                warning: warn,
                last_error: g.last_error.clone(),
                last_error_kind: g.last_error_kind.clone(),
                history: History {
                    tps: g.hist_tps.iter().copied().collect(),
                    vram: g.hist_vram.iter().copied().collect(),
                    gpu: g.hist_gpu.iter().copied().collect(),
                    cpu: g.hist_cpu.iter().copied().collect(),
                    ram: g.hist_ram.iter().copied().collect(),
                },
                specs,
            };
            g.latest = snap.clone();
            snap
        };

        let _ = self.tx.send(snap);
    }

    pub async fn get_snapshot(&self) -> Snapshot {
        self.inner.read().await.latest.clone()
    }

    async fn http_get(&self, u: &str) -> (String, u16) {
        let Ok(resp) = self.client.get(u).send().await else {
            return (String::new(), 0);
        };
        let code = resp.status().as_u16();
        let Ok(bytes) = resp.bytes().await else {
            return (String::new(), code);
        };
        let slice = if bytes.len() > 512 * 1024 {
            &bytes[..512 * 1024]
        } else {
            &bytes[..]
        };
        (String::from_utf8_lossy(slice).into_owned(), code)
    }

    async fn fetch_static_meta(&self, port: u16, pid: i32) {
        let props_url = format!("http://127.0.0.1:{port}/props");
        let models_url = format!("http://127.0.0.1:{port}/v1/models");
        let (props_res, models_res) = tokio::join!(
            self.http_get(&props_url),
            self.http_get(&models_url),
        );
        let (props_body, p_code) = props_res;
        let (models_body, _) = models_res;

        #[derive(Default, Deserialize)]
        struct PropsMod {
            #[serde(default)]
            vision: bool,
            #[serde(default)]
            video: bool,
        }
        #[derive(Default, Deserialize)]
        struct PropsCaps {
            #[serde(default)]
            supports_tools: bool,
            #[serde(default)]
            supports_reasoning_effort: bool,
        }
        #[derive(Default, Deserialize)]
        struct Props {
            #[serde(default)]
            build_info: String,
            #[serde(default)]
            model_alias: String,
            #[serde(default)]
            model_ftype: String,
            #[serde(default)]
            model_path: String,
            #[serde(default)]
            total_slots: usize,
            #[serde(default)]
            endpoint_metrics: bool,
            #[serde(default)]
            modalities: PropsMod,
            #[serde(default)]
            chat_template_caps: PropsCaps,
        }

        let props: Props = serde_json::from_str(&props_body).unwrap_or_default();
        let mut alias = props.model_alias;
        let mut ftype = props.model_ftype;
        if alias.is_empty() || ftype.is_empty() {
            #[derive(Deserialize)]
            struct ModMeta {
                #[serde(default)]
                ftype: String,
            }
            #[derive(Deserialize)]
            struct ModItem {
                #[serde(default)]
                id: String,
                #[serde(default)]
                meta: Option<ModMeta>,
            }
            #[derive(Deserialize)]
            struct Mods {
                #[serde(default)]
                data: Vec<ModItem>,
            }
            if let Ok(mods) = serde_json::from_str::<Mods>(&models_body) {
                if let Some(first) = mods.data.first() {
                    if alias.is_empty() {
                        alias = first.id.clone();
                    }
                    if ftype.is_empty() {
                        if let Some(m) = &first.meta {
                            ftype = m.ftype.clone();
                        }
                    }
                }
            }
        }

        let mut g = self.inner.write().await;
        g.cached_meta_pid = pid;
        g.model_alias = alias;
        g.model_path = props.model_path;
        g.quantization = ftype;
        g.build_info = props.build_info;
        g.total_slots = props.total_slots;
        g.modalities = Modalities {
            vision: props.modalities.vision,
            video: props.modalities.video,
            tools: props.chat_template_caps.supports_tools,
            reasoning: props.chat_template_caps.supports_reasoning_effort,
        };
        g.metrics_on = props.endpoint_metrics;
        g.metrics_501_pid = if p_code == 200 && !props.endpoint_metrics {
            pid
        } else {
            0
        };
    }

    async fn parse_prometheus(&self, pid: i32, body: &str) -> usize {
        let mut req_proc = 0usize;
        let (mut pred_tok, mut pred_sec, mut prompt_tok, mut prompt_sec) = (-1.0, -1.0, -1.0, -1.0);
        let (mut g_pred_tps, mut g_prompt_tps, mut cached_tok) = (-1.0, -1.0, -1.0);

        for raw in body.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some(sp) = line.rfind(' ') else {
                continue;
            };
            let mut raw_name = &line[..sp];
            if let Some(br) = raw_name.find('{') {
                raw_name = &raw_name[..br];
            }
            let name = raw_name.strip_prefix("llamacpp:").unwrap_or(raw_name);
            let Ok(val) = line[sp + 1..].trim().parse::<f64>() else {
                continue;
            };
            match name {
                "tokens_predicted_total" => pred_tok = val,
                "tokens_predicted_seconds_total" | "predicted_seconds_total" => pred_sec = val,
                "prompt_tokens_total" => prompt_tok = val,
                "prompt_seconds_total" => prompt_sec = val,
                "predicted_tokens_seconds" => g_pred_tps = val,
                "prompt_tokens_seconds" => g_prompt_tps = val,
                "prompt_tokens_cached_total" => cached_tok = val,
                "requests_processing" => req_proc = val.round().max(0.0) as usize,
                _ => {}
            }
        }

        let mut g = self.inner.write().await;
        g.metrics_on = true;
        if g.metrics_pid != pid {
            g.metrics_pid = pid;
            g.prev_pred_tok = pred_tok;
            g.prev_pred_sec = pred_sec;
            g.prev_prompt_tok = prompt_tok;
            g.prev_prompt_sec = prompt_sec;
        } else {
            if pred_tok > g.prev_pred_tok && pred_sec > g.prev_pred_sec && g.prev_pred_tok >= 0.0 {
                let dt = pred_sec - g.prev_pred_sec;
                if dt > 0.0001 {
                    g.last_decode_tps = round2((pred_tok - g.prev_pred_tok) / dt);
                }
            }
            if prompt_tok > g.prev_prompt_tok
                && prompt_sec > g.prev_prompt_sec
                && g.prev_prompt_tok >= 0.0
            {
                let ds = prompt_sec - g.prev_prompt_sec;
                if ds > 0.0001 {
                    g.last_prefill_tps = round2((prompt_tok - g.prev_prompt_tok) / ds);
                }
            }
            g.prev_pred_tok = pred_tok;
            g.prev_pred_sec = pred_sec;
            g.prev_prompt_tok = prompt_tok;
            g.prev_prompt_sec = prompt_sec;
        }

        if g.last_decode_tps <= 0.0 {
            if g_pred_tps > 0.0 {
                g.last_decode_tps = round2(g_pred_tps);
            } else if pred_tok > 0.0 && pred_sec > 0.0 {
                g.last_decode_tps = round2(pred_tok / pred_sec);
            }
        }
        if g.last_prefill_tps <= 0.0 {
            if g_prompt_tps > 0.0 {
                g.last_prefill_tps = round2(g_prompt_tps);
            } else if prompt_tok > 0.0 && prompt_sec > 0.0 {
                g.last_prefill_tps = round2(prompt_tok / prompt_sec);
            }
        }
        if pred_tok >= 0.0 {
            g.total_pred_tokens = pred_tok;
        }
        if cached_tok >= 0.0 {
            g.cached_prompt_tok = cached_tok;
        }
        req_proc
    }

    async fn parse_log_speed_fallback(&self, tail: &str) {
        let mut found_dec = -1.0;
        let mut found_pre = -1.0;
        for line in tail.lines() {
            if let Some(c) = re_prompt_ev().captures(line) {
                if let Some(m) = c.get(1) {
                    if let Ok(v) = m.as_str().parse::<f64>() {
                        found_pre = v;
                    }
                }
                continue;
            }
            if let Some(c) = re_decode_ev().captures(line) {
                if let Some(m) = c.get(1) {
                    if let Ok(v) = m.as_str().parse::<f64>() {
                        found_dec = v;
                    }
                }
            }
        }
        if found_dec > 0.0 || found_pre > 0.0 {
            let mut g = self.inner.write().await;
            if found_dec > 0.0 {
                g.last_decode_tps = round2(found_dec);
            }
            if found_pre > 0.0 {
                g.last_prefill_tps = round2(found_pre);
            }
        }
    }
}

pub fn read_log_tail(log_path: &str, max_bytes: u64, max_lines: usize) -> String {
    if log_path.is_empty() {
        return String::new();
    }
    let Ok(mut f) = File::open(log_path) else {
        return String::new();
    };
    let Ok(st) = f.metadata() else {
        return String::new();
    };
    let size = st.len();
    if size == 0 {
        return String::new();
    }
    let to_read = size.min(max_bytes);
    if f.seek(SeekFrom::Start(size - to_read)).is_err() {
        return String::new();
    }
    let mut buf = vec![0u8; to_read as usize];
    if f.read_exact(&mut buf).is_err() {
        return String::new();
    }
    let raw = re_ansi()
        .replace_all(&String::from_utf8_lossy(&buf), "")
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<&str> = raw.split('\n').collect();
    let mut start = lines.len().saturating_sub(max_lines);
    if start == 0 && to_read == max_bytes && lines.len() > 1 {
        start = 1;
    }
    lines[start..].join("\n").trim_end_matches('\n').to_string()
}

fn parse_load_progress(tail: &str) -> (i32, String, String) {
    let mut prog = 6;
    let mut stage = "Starting".to_string();
    let mut msg = "Initializing llama-server".to_string();
    for line in tail.lines() {
        let low = line.to_lowercase();
        if low.contains("system_info") || low.contains("loading model") || low.contains("load_all_data") {
            prog = prog.max(14);
            stage = "Reading GGUF".to_string();
            msg = "Reading model metadata and architecture".to_string();
        }
        if low.contains("load_tensors") || low.contains("llama_model_load") || low.contains("mmap") {
            prog = prog.max(36);
            stage = "Mapping Weights".to_string();
            msg = "Mapping model weights into host & GPU memory".to_string();
        }
        if low.contains("offloaded") || low.contains("offloading") || low.contains("cuda0 model buffer") || low.contains("metal") {
            prog = prog.max(56);
            stage = "GPU Offload".to_string();
            msg = "Offloading layers & cache to GPU".to_string();
        }
        if low.contains("mmproj") || low.contains("multimodal") || low.contains("mtmd") || low.contains("clip_model_load") {
            prog = prog.max(74);
            stage = "Vision Projector".to_string();
            msg = "Loading multimodal vision projector".to_string();
        }
        if low.contains("warming up") || low.contains("warmup") {
            prog = prog.max(88);
            stage = "Warming Up".to_string();
            msg = "Warming up KV cache and compute graphs".to_string();
        }
        if low.contains("server is listening") || low.contains("all slots are idle") || low.contains("http server listening") {
            prog = 100;
            stage = "Listening".to_string();
            msg = "Server ready for requests".to_string();
        }
    }
    (prog, stage, msg)
}

pub fn diagnose_crash_log(tail: &str) -> (String, String) {
    let lines: Vec<&str> = tail.split('\n').collect();

    let mut best_oom = String::new();
    let mut alloc_mib = 0.0f64;
    for raw in &lines {
        let l = raw.trim();
        if l.is_empty() || l.starts_with("[forge") || l.starts_with("[launcher]") {
            continue;
        }
        let low = l.to_lowercase();
        if low.contains("out of memory")
            || low.contains("cudamalloc failed")
            || low.contains("failed to allocate cuda")
            || low.contains("failed to allocate metal")
            || low.contains("failed to allocate vulkan")
            || low.contains("failed to allocate compute")
        {
            if let Some(c) = re_alloc_mib().captures(l) {
                if let Some(m) = c.get(1) {
                    if let Ok(v) = m.as_str().parse::<f64>() {
                        if v > alloc_mib {
                            alloc_mib = v;
                        }
                    }
                }
            }
            if best_oom.is_empty() || low.contains("out of memory") || low.contains("cudamalloc") {
                best_oom = l.to_string();
            }
        }
    }
    if !best_oom.is_empty() {
        if alloc_mib > 0.0 {
            return (
                format!(
                    "Out of GPU Memory (VRAM): tried to allocate {:.0} MiB ({:.1} GB) on GPU for this model & context size. Click 'Auto-Fix Memory & Launch' to fit GPU layers & context automatically.",
                    alloc_mib,
                    alloc_mib / 1024.0
                ),
                "oom".to_string(),
            );
        }
        return (
            "Out of GPU Memory (VRAM): this model + context window exceeded available GPU memory. Click 'Auto-Fix Memory & Launch' to fit GPU layers & context automatically.".to_string(),
            "oom".to_string(),
        );
    }

    for &raw in lines.iter().rev() {
        let low = raw.trim().to_lowercase();
        if low.contains("unknown model architecture") || low.contains("architecture not supported") {
            return (
                "Unsupported model architecture in your current llama-server build — update your engine in Engine & Runtime.".to_string(),
                "arch".to_string(),
            );
        }
    }

    for &raw in lines.iter().rev() {
        let low = raw.trim().to_lowercase();
        if low.contains("mmproj")
            && (low.contains("invalid")
                || low.contains("failed to load")
                || low.contains("mismatch")
                || low.contains("magic"))
        {
            return (
                "Vision projector (mmproj) mismatch or corrupted file — remove --mmproj in Tuning & Flags or re-download matching mmproj from Discover Models.".to_string(),
                "mmproj".to_string(),
            );
        }
    }

    for &raw in lines.iter().rev() {
        let low = raw.trim().to_lowercase();
        if low.contains("not a valid gguf")
            || low.contains("no tensors")
            || (low.contains("general.type") && (low.contains("invalid") || low.contains("missing")))
        {
            return (
                "The GGUF file appears corrupted, incomplete, or auxiliary metadata (not runnable weights) — re-download or verify the model file.".to_string(),
                "incomplete".to_string(),
            );
        }
    }

    for &raw in lines.iter().rev() {
        let mut l = raw.trim().to_string();
        let low = l.to_lowercase();
        if low.contains("failed to open gguf")
            || low.contains("no such file")
            || low.contains("cannot open")
        {
            l.truncate(240);
            return (l, "file".to_string());
        }
    }

    for &raw in lines.iter().rev() {
        let mut l = raw.trim().to_string();
        let low = l.to_lowercase();
        if low.contains("invalid argument")
            || low.contains("unknown argument")
            || low.contains("error while handling argument")
        {
            l.truncate(240);
            return (l, "flag".to_string());
        }
    }

    let mut generic_wrap = String::new();
    for &raw in lines.iter().rev() {
        let mut l = raw.trim().to_string();
        if l.is_empty() || l.starts_with("[forge") || l.starts_with("[launcher]") {
            continue;
        }
        let low = l.to_lowercase();
        let is_wrap = low.contains("exiting due to model loading error")
            || low.contains("cleaning up before exit")
            || low.contains("failed to create context with model")
            || low.contains("failed to create_context with model");
        if ["error", "failed", "fatal", "invalid", "exception"]
            .iter()
            .any(|kw| low.contains(kw))
        {
            if l.len() > 260 {
                l.truncate(260);
            }
            if is_wrap {
                if generic_wrap.is_empty() {
                    generic_wrap = l;
                }
                continue;
            }
            return (l, "generic".to_string());
        }
    }
    if !generic_wrap.is_empty() {
        return (generic_wrap, "generic".to_string());
    }
    (
        "llama-server exited unexpectedly. Check Server Logs for details.".to_string(),
        "generic".to_string(),
    )
}

fn parse_model_hint(flags: &str) -> String {
    if let Some(c) = re_alias().captures(flags) {
        if let Some(m) = c.get(1) {
            return m.as_str().to_string();
        }
    }
    if let Some(c) = re_model_arg().captures(flags) {
        let p = c
            .get(1)
            .or_else(|| c.get(2))
            .map(|m| m.as_str())
            .unwrap_or("");
        if let Some(stem) = Path::new(p).file_stem().and_then(|s| s.to_str()) {
            return stem.to_string();
        }
    }
    String::new()
}

fn strip_leading_exe(cmd: &str) -> String {
    let trimmed = cmd.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(idx) = rest.find('"') {
            return rest[idx + 1..].trim().to_string();
        }
    }
    if let Some(idx) = trimmed.find(' ') {
        return trimmed[idx + 1..].trim().to_string();
    }
    String::new()
}

fn push_hist(q: &mut VecDeque<f64>, val: f64) {
    if q.len() >= HIST_MAX {
        q.pop_front();
    }
    q.push_back(platform::round1(val));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_nvidia_smi_header() {
        let r610 = "| NVIDIA-SMI 610.47                 KMD Version: 610.47        CUDA UMD Version: 13.3     |";
        let (drv, cuda) = parse_nvidia_smi_header(r610);
        assert_eq!(drv, "610.47");
        assert_eq!(cuda, "13.3");

        let classic = "| NVIDIA-SMI 560.94                 Driver Version: 560.94     CUDA Version: 12.6         |";
        let (drv2, cuda2) = parse_nvidia_smi_header(classic);
        assert_eq!(drv2, "560.94");
        assert_eq!(cuda2, "12.6");
    }

    #[test]
    fn test_parse_nvidia_csv_line() {
        let s = parse_nvidia_csv_line(
            "NVIDIA GeForce RTX 4060 Laptop GPU, 4210, 8188, 65, 58, 42.3",
            16.0,
            32.0,
            "AMD Ryzen 7 8845HS",
            "amd64",
        )
        .unwrap();
        assert!(!s.unified_memory);
        assert_eq!(s.vram_total_mib, 8188);
        assert_eq!(s.vram_used_mib, 4210);
        assert_eq!(s.gpu_util, 65);
        assert_eq!(s.gpu_temp_c, 58);

        let gb10 = parse_nvidia_csv_line(
            "NVIDIA GB10, [N/A], [N/A], 34, 49, 28.5",
            24.0,
            128.0,
            "NVIDIA Grace 20-Core",
            "arm64",
        )
        .unwrap();
        assert!(gb10.unified_memory && gb10.ram_derived);
        assert!((110_000..=113_000).contains(&gb10.vram_total_mib));
        assert_eq!(gb10.gpu_util, 34);
        assert_eq!(gb10.gpu_temp_c, 49);

        let n1x = parse_nvidia_csv_line(
            "NVIDIA RTX Spark N1X, Not Supported, Not Supported, 12, 42, 18.2",
            14.0,
            64.0,
            "NVIDIA N1X ARM64",
            "arm64",
        )
        .unwrap();
        assert!(n1x.unified_memory);
        assert!((55_000..=56_500).contains(&n1x.vram_total_mib));

        let idle = parse_nvidia_csv_line(
            "NVIDIA GeForce RTX 4060 Laptop GPU, 0, 8188, 0, 61, 590.07",
            10.3,
            31.3,
            "AMD Ryzen 7 8845HS",
            "amd64",
        )
        .unwrap();
        assert_eq!(idle.gpu_power_w, -1.0);
    }

    #[test]
    fn test_diagnose_crash_log_extracts_cuda_out_of_memory() {
        let log_tail = "
0.01.506.390 W common_fit_params: failed to fit params to free device memory: n_gpu_layers already set by user to 99, abort
0.11.320.990 E ggml_backend_cuda_buffer_type_alloc_buffer: allocating 7316.57 MiB on device 0: cudaMalloc failed: out of memory
0.11.321.009 E ggml_gallocr_reserve_n_impl: failed to allocate CUDA0 buffer of size 7671976320
0.11.321.017 E graph_reserve: failed to allocate compute buffers
0.12.179.320 E srv    load_model: failed to create_context with model 'Inkling-2-Mini-Uncensored-AD-IQ1_M.gguf'
0.12.180.377 E srv  server_run_i: exiting due to model loading error
";
        let (msg, kind) = diagnose_crash_log(log_tail);
        assert_eq!(kind, "oom");
        assert!(msg.contains("7317 MiB") && msg.contains("Auto-Fix Memory"));
    }
}
