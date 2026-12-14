//! Automatic installer & health check for `leejet/stable-diffusion.cpp` (`sd-cli` + CUDA runtime + FFmpeg).

use crate::engine::{
    clean_managed_engine_dir, copy_stage_into_target, extract_tar_gz_flat, extract_zip_flat,
    find_file_recursive, verify_binary_loads,
};
use crate::platform::{arch_name, hide_std_command, os_name, round1, SystemSpecs};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast, watch, RwLock};

#[derive(Debug, Clone, Deserialize)]
struct GhAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoEngineVariant {
    pub id: String,
    pub name: String,
    pub badge: String,
    pub description: String,
    pub asset_names: Vec<String>,
    #[serde(rename = "totalMB")]
    pub total_mb: f64,
    pub recommended: bool,
    pub compatible: bool,
    pub compat_note: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoEngineStatus {
    pub installed: bool,
    pub installing: bool,
    pub bin_path: String,
    pub server_bin_path: String,
    pub dir_path: String,
    pub variant: String,
    pub release_tag: String,
    pub installed_tag: String,
    pub cudart_ok: bool,
    pub cudart_missing: bool,
    pub ffmpeg_found: bool,
    pub ffmpeg_path: String,
    pub progress_pct: f64,
    #[serde(rename = "downloadedMB")]
    pub downloaded_mb: f64,
    #[serde(rename = "totalMB")]
    pub total_mb: f64,
    #[serde(rename = "speedMBps")]
    pub speed_mbps: f64,
    pub stage: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub variants: Vec<VideoEngineVariant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EngineManifest {
    variant: String,
    release_tag: String,
    installed_at: String,
}

#[derive(Default)]
struct InstallState {
    installing: bool,
    progress_pct: f64,
    downloaded_mb: f64,
    total_mb: f64,
    speed_mbps: f64,
    stage: String,
    error: String,
    cancel_tx: Option<watch::Sender<bool>>,
}

struct CachedRel {
    fetched_at: Instant,
    rel: GhRelease,
}

#[derive(Clone)]
struct ArchiveItem {
    name: String,
    url: String,
    size: u64,
    role: String,
}

pub struct VideoEngineInstaller {
    client: reqwest::Client,
    data_dir: RwLock<String>,
    state: RwLock<InstallState>,
    rel_cache: Mutex<Option<CachedRel>>,
}

pub fn sd_cli_bin_name() -> &'static str {
    if cfg!(windows) {
        "sd-cli.exe"
    } else {
        "sd-cli"
    }
}

pub fn sd_server_bin_name() -> &'static str {
    if cfg!(windows) {
        "sd-server.exe"
    } else {
        "sd-server"
    }
}

pub fn detect_ffmpeg_path(engine_dir: &Path) -> Option<String> {
    let local_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let next_to = engine_dir.join(local_name);
    if next_to.is_file() {
        return Some(next_to.to_string_lossy().into_owned());
    }
    if let Ok(p) = which::which("ffmpeg") {
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let winget_link = Path::new(&local_app)
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join("ffmpeg.exe");
            if winget_link.is_file() {
                return Some(winget_link.to_string_lossy().into_owned());
            }
        }
        for fallback in [
            r"C:\ProgramData\chocolatey\bin\ffmpeg.exe",
            r"C:\ffmpeg\bin\ffmpeg.exe",
        ] {
            if Path::new(fallback).is_file() {
                return Some(fallback.to_string());
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for fallback in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] {
            if Path::new(fallback).is_file() {
                return Some(fallback.to_string());
            }
        }
    }
    None
}

fn fallback_release() -> GhRelease {
    let a = |name: &str, size: u64| GhAsset {
        name: name.to_string(),
        size,
        browser_download_url: format!(
            "https://github.com/leejet/stable-diffusion.cpp/releases/download/master-1243-999f489/{name}"
        ),
    };
    GhRelease {
        tag_name: "master-1243-999f489".to_string(),
        assets: vec![
            a("sd-master-999f489-bin-win-cuda12-x64.zip", 443_547_648),
            a("cudart-sd-bin-win-cu12-x64.zip", 563_085_312),
            a("sd-master-999f489-bin-win-vulkan-x64.zip", 32_505_856),
            a("sd-master-999f489-bin-win-rocm-10.1.0-x64.zip", 295_698_432),
            a("sd-master-999f489-bin-win-cpu-x64.zip", 20_971_520),
            a("sd-master-999f489-bin-Darwin-macOS-26.7.3-arm64.zip", 48_234_496),
            a("sd-master-999f489-bin-Linux-Ubuntu-24.04-x86_64-vulkan.zip", 46_137_344),
            a("sd-master-999f489-bin-Linux-Ubuntu-24.04-x86_64-rocm-10.1.0.zip", 339_738_624),
            a("sd-master-999f489-bin-Linux-Ubuntu-24.04-x86_64.zip", 35_651_584),
        ],
    }
}

pub fn recommended_video_variant(specs: &SystemSpecs) -> &'static str {
    let os = os_name();
    let arch = arch_name();
    match (os, arch) {
        ("windows", "amd64") => {
            if specs.gpu_backend == "cuda" || specs.gpu_name.to_lowercase().contains("nvidia") {
                "win-cuda12-x64"
            } else if specs.gpu_name.to_lowercase().contains("radeon")
                || specs.gpu_name.to_lowercase().contains("amd")
            {
                "win-vulkan-x64"
            } else if specs.has_gpu {
                "win-vulkan-x64"
            } else {
                "win-cpu-x64"
            }
        }
        ("windows", "arm64") => "win-vulkan-x64",
        ("darwin", _) => "macos-arm64",
        _ => {
            if specs.gpu_name.to_lowercase().contains("radeon") {
                "linux-rocm-x64"
            } else if specs.has_gpu {
                "linux-vulkan-x64"
            } else {
                "linux-cpu-x64"
            }
        }
    }
}

fn find_asset<'a>(rel: &'a GhRelease, needle: &str, must_end: &str) -> Option<&'a GhAsset> {
    let low_n = needle.to_lowercase();
    rel.assets.iter().find(|a| {
        let low = a.name.to_lowercase();
        low.contains(&low_n) && low.ends_with(must_end)
    })
}

fn build_variants(rel: &GhRelease, specs: &SystemSpecs) -> Vec<VideoEngineVariant> {
    let os = os_name();
    let arch = arch_name();
    let rec = recommended_video_variant(specs);
    let mut out = Vec::new();

    if os == "windows" {
        if arch == "amd64" {
            if let Some(cu) = find_asset(rel, "bin-win-cuda12-x64", ".zip") {
                let cudart = find_asset(rel, "cudart-sd-bin-win-cu12-x64", ".zip");
                let mut names = vec![cu.name.clone()];
                let mut total = cu.size;
                if let Some(cd) = cudart {
                    names.push(cd.name.clone());
                    total += cd.size;
                }
                let has_nv = specs.gpu_backend == "cuda"
                    || specs.gpu_name.to_lowercase().contains("nvidia");
                out.push(VideoEngineVariant {
                    id: "win-cuda12-x64".into(),
                    name: "NVIDIA CUDA 12 + Runtime (win-cuda12-x64)".into(),
                    badge: if rec == "win-cuda12-x64" {
                        "★ Recommended for Your GPU".into()
                    } else {
                        "NVIDIA Only".into()
                    },
                    description: "Full NVIDIA Tensor Core video diffusion + bundled CUDA 12 runtime DLLs.".into(),
                    asset_names: names,
                    total_mb: round1(total as f64 / 1_048_576.0),
                    recommended: rec == "win-cuda12-x64",
                    compatible: has_nv,
                    compat_note: if has_nv {
                        format!("Hardware accelerated CUDA for {}", specs.gpu_name)
                    } else {
                        "Requires an NVIDIA CUDA GPU".into()
                    },
                });
            }
            if let Some(vk) = find_asset(rel, "bin-win-vulkan-x64", ".zip") {
                out.push(VideoEngineVariant {
                    id: "win-vulkan-x64".into(),
                    name: "Universal Vulkan GPU (win-vulkan-x64)".into(),
                    badge: if rec == "win-vulkan-x64" {
                        "★ Recommended".into()
                    } else {
                        "Light Download".into()
                    },
                    description: "Cross-vendor Vulkan GPU backend for Intel, AMD, or lightweight NVIDIA setup (~31 MB).".into(),
                    asset_names: vec![vk.name.clone()],
                    total_mb: round1(vk.size as f64 / 1_048_576.0),
                    recommended: rec == "win-vulkan-x64",
                    compatible: true,
                    compat_note: "Works across NVIDIA, AMD, and Intel GPUs".into(),
                });
            }
            if let Some(rocm) = find_asset(rel, "bin-win-rocm", ".zip") {
                let is_amd = specs.gpu_name.to_lowercase().contains("radeon")
                    || specs.gpu_name.to_lowercase().contains("amd");
                out.push(VideoEngineVariant {
                    id: "win-rocm-x64".into(),
                    name: "AMD ROCm / HIP (win-rocm-x64)".into(),
                    badge: "AMD RDNA".into(),
                    description: "Native AMD ROCm video acceleration for supported Radeon GPUs.".into(),
                    asset_names: vec![rocm.name.clone()],
                    total_mb: round1(rocm.size as f64 / 1_048_576.0),
                    recommended: false,
                    compatible: is_amd,
                    compat_note: "Targets supported AMD Radeon GPUs".into(),
                });
            }
            if let Some(cpu) = find_asset(rel, "bin-win-cpu-x64", ".zip") {
                out.push(VideoEngineVariant {
                    id: "win-cpu-x64".into(),
                    name: "CPU Fallback (win-cpu-x64)".into(),
                    badge: "Universal".into(),
                    description: "Pure CPU runtime when no compatible GPU acceleration is present.".into(),
                    asset_names: vec![cpu.name.clone()],
                    total_mb: round1(cpu.size as f64 / 1_048_576.0),
                    recommended: rec == "win-cpu-x64",
                    compatible: true,
                    compat_note: "Slower than GPU; useful for testing".into(),
                });
            }
        } else {
            if let Some(vk) = find_asset(rel, "bin-win-vulkan-x64", ".zip") {
                out.push(VideoEngineVariant {
                    id: "win-vulkan-x64".into(),
                    name: "Vulkan GPU via ARM64 Emulation (win-vulkan-x64)".into(),
                    badge: "★ Recommended".into(),
                    description: "Runs via Windows 11 Prism emulation with Vulkan GPU acceleration.".into(),
                    asset_names: vec![vk.name.clone()],
                    total_mb: round1(vk.size as f64 / 1_048_576.0),
                    recommended: true,
                    compatible: true,
                    compat_note: "Compatible via Windows 11 x64 Prism + Vulkan".into(),
                });
            }
            if let Some(cpu) = find_asset(rel, "bin-win-cpu-x64", ".zip") {
                out.push(VideoEngineVariant {
                    id: "win-cpu-x64".into(),
                    name: "CPU Emulation Fallback (win-cpu-x64)".into(),
                    badge: "Fallback".into(),
                    description: "Portable CPU video runtime.".into(),
                    asset_names: vec![cpu.name.clone()],
                    total_mb: round1(cpu.size as f64 / 1_048_576.0),
                    recommended: false,
                    compatible: true,
                    compat_note: "Universal fallback".into(),
                });
            }
        }
    } else if os == "darwin" {
        if let Some(mac) = find_asset(rel, "bin-darwin-macos", ".zip") {
            out.push(VideoEngineVariant {
                id: "macos-arm64".into(),
                name: "Apple Silicon Metal (macOS ARM64)".into(),
                badge: "★ Metal Accelerated".into(),
                description: "Native Metal GPU acceleration across Apple Silicon Unified Memory.".into(),
                asset_names: vec![mac.name.clone()],
                total_mb: round1(mac.size as f64 / 1_048_576.0),
                recommended: true,
                compatible: arch == "arm64",
                compat_note: "Unified Metal acceleration for M-series Macs".into(),
            });
        }
    } else {
        if let Some(vk) = find_asset(rel, "bin-linux-ubuntu", "-vulkan.zip") {
            out.push(VideoEngineVariant {
                id: "linux-vulkan-x64".into(),
                name: "Linux Vulkan GPU (x64)".into(),
                badge: if rec == "linux-vulkan-x64" {
                    "★ Recommended".into()
                } else {
                    "GPU".into()
                },
                description: "Hardware-accelerated Vulkan backend for NVIDIA, AMD, and Intel on Linux.".into(),
                asset_names: vec![vk.name.clone()],
                total_mb: round1(vk.size as f64 / 1_048_576.0),
                recommended: rec == "linux-vulkan-x64",
                compatible: arch == "amd64",
                compat_note: "Requires libvulkan1 ICD drivers".into(),
            });
        }
        if let Some(rocm) = find_asset(rel, "-rocm-", ".zip") {
            if rocm.name.to_lowercase().contains("linux") {
                out.push(VideoEngineVariant {
                    id: "linux-rocm-x64".into(),
                    name: "Linux AMD ROCm (x64)".into(),
                    badge: "AMD ROCm".into(),
                    description: "AMD ROCm GPU backend for Linux.".into(),
                    asset_names: vec![rocm.name.clone()],
                    total_mb: round1(rocm.size as f64 / 1_048_576.0),
                    recommended: rec == "linux-rocm-x64",
                    compatible: arch == "amd64",
                    compat_note: "For ROCm-capable AMD GPUs".into(),
                });
            }
        }
        if let Some(cpu) = find_asset(rel, "x86_64.zip", ".zip") {
            if cpu.name.to_lowercase().contains("linux") {
                out.push(VideoEngineVariant {
                    id: "linux-cpu-x64".into(),
                    name: "Linux CPU Runtime (x64)".into(),
                    badge: "Fallback".into(),
                    description: "Portable x86_64 CPU runtime.".into(),
                    asset_names: vec![cpu.name.clone()],
                    total_mb: round1(cpu.size as f64 / 1_048_576.0),
                    recommended: rec == "linux-cpu-x64",
                    compatible: arch == "amd64",
                    compat_note: "Universal x86_64 fallback".into(),
                });
            }
        }
    }

    out
}

fn resolve_variant_archives(rel: &GhRelease, variant: &str) -> Result<Vec<ArchiveItem>, String> {
    let mut items = Vec::new();
    let main_needle = match variant {
        "win-cuda12-x64" => "bin-win-cuda12-x64",
        "win-vulkan-x64" => "bin-win-vulkan-x64",
        "win-rocm-x64" => "bin-win-rocm",
        "win-cpu-x64" => "bin-win-cpu-x64",
        "macos-arm64" => "bin-darwin-macos",
        "linux-vulkan-x64" => "x86_64-vulkan.zip",
        "linux-rocm-x64" => "x86_64-rocm",
        _ => "x86_64.zip",
    };
    let main_asset = find_asset(rel, main_needle, ".zip")
        .or_else(|| find_asset(rel, main_needle, ".tar.gz"))
        .ok_or_else(|| {
            format!(
                "No release binary found in stable-diffusion.cpp {} for '{}'",
                rel.tag_name, variant
            )
        })?;
    items.push(ArchiveItem {
        name: main_asset.name.clone(),
        url: main_asset.browser_download_url.clone(),
        size: main_asset.size,
        role: "main".into(),
    });
    if variant == "win-cuda12-x64" {
        if let Some(cd) = find_asset(rel, "cudart-sd-bin-win-cu12-x64", ".zip") {
            items.push(ArchiveItem {
                name: cd.name.clone(),
                url: cd.browser_download_url.clone(),
                size: cd.size,
                role: "cudart".into(),
            });
        }
    }
    Ok(items)
}

fn check_cudart_files(dir: &Path) -> bool {
    if !cfg!(windows) {
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut has_cudart = false;
    let mut has_cublas = false;
    for e in entries.flatten() {
        let low = e.file_name().to_string_lossy().to_lowercase();
        if low.starts_with("cudart64_") && low.ends_with(".dll") {
            has_cudart = true;
        }
        if low.starts_with("cublas64_") && low.ends_with(".dll") {
            has_cublas = true;
        }
    }
    has_cudart && has_cublas
}

impl VideoEngineInstaller {
    pub fn new() -> Arc<Self> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(600))
            .build()
            .unwrap_or_default();
        Arc::new(Self {
            client,
            data_dir: RwLock::new(String::new()),
            state: RwLock::new(InstallState::default()),
            rel_cache: Mutex::new(None),
        })
    }

    pub async fn set_data_dir(&self, data_dir: &str) {
        *self.data_dir.write().await = data_dir.to_string();
    }

    pub async fn engine_dir(&self) -> PathBuf {
        let d = self.data_dir.read().await;
        Path::new(&*d).join("video-engine")
    }

    pub async fn sd_cli_path(&self) -> Option<String> {
        let dir = self.engine_dir().await;
        let bin = dir.join(sd_cli_bin_name());
        if bin.is_file() {
            return Some(bin.to_string_lossy().into_owned());
        }
        None
    }

    async fn fetch_release(&self) -> GhRelease {
        if let Ok(g) = self.rel_cache.lock() {
            if let Some(c) = g.as_ref() {
                if c.fetched_at.elapsed() < Duration::from_secs(900) {
                    return c.rel.clone();
                }
            }
        }
        let resp = self
            .client
            .get("https://api.github.com/repos/leejet/stable-diffusion.cpp/releases/latest")
            .header("User-Agent", "ForgeLlamaStudio/2.2")
            .header("Accept", "application/vnd.github+json")
            .timeout(Duration::from_secs(12))
            .send()
            .await;
        if let Ok(r) = resp {
            if r.status().is_success() {
                if let Ok(rel) = r.json::<GhRelease>().await {
                    if !rel.assets.is_empty() {
                        if let Ok(mut g) = self.rel_cache.lock() {
                            *g = Some(CachedRel {
                                fetched_at: Instant::now(),
                                rel: rel.clone(),
                            });
                        }
                        return rel;
                    }
                }
            }
        }
        fallback_release()
    }

    fn read_manifest(dir: &Path) -> Option<EngineManifest> {
        let raw = fs::read_to_string(dir.join("video-engine-manifest.json")).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub async fn install_snapshot(&self) -> (bool, f64, String) {
        let st = self.state.read().await;
        (st.installing, st.progress_pct, st.stage.clone())
    }

    pub async fn get_status(&self, specs: &SystemSpecs) -> VideoEngineStatus {
        let rel = self.fetch_release().await;
        let variants = build_variants(&rel, specs);
        let dir = self.engine_dir().await;
        let bin = dir.join(sd_cli_bin_name());
        let srv_bin = dir.join(sd_server_bin_name());
        let installed = bin.is_file();
        let manifest = Self::read_manifest(&dir);
        let variant = manifest
            .as_ref()
            .map(|m| m.variant.clone())
            .unwrap_or_else(|| recommended_video_variant(specs).to_string());
        let installed_tag = manifest.as_ref().map(|m| m.release_tag.clone()).unwrap_or_default();

        let is_cuda_var = variant.contains("cuda");
        let cudart_ok = !is_cuda_var || check_cudart_files(&dir);
        let cudart_missing = installed && is_cuda_var && !cudart_ok;

        let ffmpeg_path = detect_ffmpeg_path(&dir).unwrap_or_default();
        let ffmpeg_found = !ffmpeg_path.is_empty();

        let st = self.state.read().await;
        VideoEngineStatus {
            installed,
            installing: st.installing,
            bin_path: if installed {
                bin.to_string_lossy().into_owned()
            } else {
                String::new()
            },
            server_bin_path: if srv_bin.is_file() {
                srv_bin.to_string_lossy().into_owned()
            } else {
                String::new()
            },
            dir_path: dir.to_string_lossy().into_owned(),
            variant,
            release_tag: rel.tag_name,
            installed_tag,
            cudart_ok,
            cudart_missing,
            ffmpeg_found,
            ffmpeg_path,
            progress_pct: st.progress_pct,
            downloaded_mb: st.downloaded_mb,
            total_mb: st.total_mb,
            speed_mbps: st.speed_mbps,
            stage: st.stage.clone(),
            error: st.error.clone(),
            variants,
        }
    }

    pub async fn cancel(&self) {
        let st = self.state.read().await;
        if let Some(tx) = &st.cancel_tx {
            let _ = tx.send(true);
        }
    }

    pub async fn start_install(
        self: &Arc<Self>,
        variant: String,
        specs: SystemSpecs,
        notify_tx: broadcast::Sender<()>,
    ) -> Result<(), String> {
        let mut st = self.state.write().await;
        if st.installing {
            return Err("Video runtime installation is already in progress.".into());
        }
        let (tx, rx) = watch::channel(false);
        st.installing = true;
        st.progress_pct = 2.0;
        st.downloaded_mb = 0.0;
        st.total_mb = 0.0;
        st.speed_mbps = 0.0;
        st.stage = "Fetching latest stable-diffusion.cpp release metadata…".into();
        st.error.clear();
        st.cancel_tx = Some(tx);
        drop(st);

        let _ = notify_tx.send(());
        let me = Arc::clone(self);
        tokio::spawn(async move {
            me.run_install(variant, specs, rx, notify_tx).await;
        });
        Ok(())
    }

    async fn fail(&self, msg: &str, cancelled: bool, notify_tx: &broadcast::Sender<()>) {
        let mut st = self.state.write().await;
        st.installing = false;
        st.cancel_tx = None;
        st.speed_mbps = 0.0;
        if cancelled {
            st.stage = "Installation cancelled.".into();
            st.error.clear();
        } else {
            st.stage = "Installation failed.".into();
            st.error = msg.to_string();
        }
        let _ = notify_tx.send(());
    }

    async fn set_progress(&self, pct: f64, stage: String, notify_tx: &broadcast::Sender<()>) {
        let mut st = self.state.write().await;
        st.progress_pct = round1(pct.clamp(0.0, 100.0));
        st.stage = stage;
        let _ = notify_tx.send(());
    }

    async fn run_install(
        self: Arc<Self>,
        raw_variant: String,
        specs: SystemSpecs,
        cancel_rx: watch::Receiver<bool>,
        notify_tx: broadcast::Sender<()>,
    ) {
        let target_dir = self.engine_dir().await;
        let target_str = target_dir.to_string_lossy().into_owned();
        let chosen_var = if raw_variant.trim().is_empty() {
            recommended_video_variant(&specs).to_string()
        } else {
            raw_variant.trim().to_string()
        };

        let rel = self.fetch_release().await;
        let items = match resolve_variant_archives(&rel, &chosen_var) {
            Ok(v) => v,
            Err(e) => {
                self.fail(&e, false, &notify_tx).await;
                return;
            }
        };

        let total_bytes: u64 = items.iter().map(|i| i.size).sum();
        {
            let mut st = self.state.write().await;
            st.total_mb = round1(total_bytes as f64 / 1_048_576.0);
        }

        if let Err(e) = fs::create_dir_all(&target_dir) {
            self.fail(&e.to_string(), false, &notify_tx).await;
            return;
        }
        let stage_dir = PathBuf::from(format!("{target_str}.staging"));
        let _ = fs::remove_dir_all(&stage_dir);
        if let Err(e) = fs::create_dir_all(&stage_dir) {
            self.fail(&e.to_string(), false, &notify_tx).await;
            return;
        }

        let mut base_done: u64 = 0;
        let count = items.len();
        for (idx, item) in items.iter().enumerate() {
            if *cancel_rx.borrow() {
                let _ = fs::remove_dir_all(&stage_dir);
                self.fail("", true, &notify_tx).await;
                return;
            }
            self.set_progress(
                5.0 + (base_done as f64 / total_bytes.max(1) as f64) * 78.0,
                format!("[{}/{}] Downloading {}…", idx + 1, count, item.name),
                &notify_tx,
            )
            .await;

            let tmp_arch = stage_dir.join(format!("{}.tmp", item.name));
            if let Err((err, canceled)) = self
                .download_item(&cancel_rx, &item.url, &tmp_arch, base_done, total_bytes, idx + 1, count, &item.name, &notify_tx)
                .await
            {
                let _ = fs::remove_file(&tmp_arch);
                let _ = fs::remove_dir_all(&stage_dir);
                self.fail(&err, canceled, &notify_tx).await;
                return;
            }
            base_done += item.size;

            self.set_progress(
                85.0 + ((idx + 1) as f64 / count as f64) * 8.0,
                format!("[{}/{}] Extracting {} ({})…", idx + 1, count, item.name, item.role),
                &notify_tx,
            )
            .await;

            let tp = tmp_arch.clone();
            let sd = stage_dir.clone();
            let is_zip = item.name.to_lowercase().ends_with(".zip");
            let ext_res = tokio::task::spawn_blocking(move || {
                let res = if is_zip {
                    extract_zip_flat(&tp, &sd)
                } else {
                    extract_tar_gz_flat(&tp, &sd)
                };
                let _ = fs::remove_file(&tp);
                res
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

            if let Err(e) = ext_res {
                let _ = fs::remove_dir_all(&stage_dir);
                self.fail(&e, false, &notify_tx).await;
                return;
            }
        }

        self.set_progress(95.0, "Verifying sd-cli + GPU libraries…".into(), &notify_tx)
            .await;

        let bin_name = sd_cli_bin_name();
        let mut staged_bin = stage_dir.join(bin_name);
        if !staged_bin.exists() {
            if let Some(found) = find_file_recursive(&stage_dir, bin_name) {
                staged_bin = found;
            } else {
                let _ = fs::remove_dir_all(&stage_dir);
                self.fail(&format!("Extracted archive did not contain {bin_name}"), false, &notify_tx)
                    .await;
                return;
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(m) = fs::metadata(&staged_bin) {
                let mut perm = m.permissions();
                perm.set_mode(0o755);
                let _ = fs::set_permissions(&staged_bin, perm);
            }
        }

        let sb_str = staged_bin.to_string_lossy().into_owned();
        let (out_txt, verr) = tokio::task::spawn_blocking(move || {
            let res = verify_binary_loads(&sb_str);
            if res.1.is_ok() {
                res
            } else {
                let dir = Path::new(&sb_str).parent().unwrap_or_else(|| Path::new("."));
                let mut c = Command::new(&sb_str);
                c.arg("--help").current_dir(dir);
                hide_std_command(&mut c);
                match c.output() {
                    Ok(o) if o.status.success() => (String::from_utf8_lossy(&o.stdout).into_owned(), Ok(())),
                    _ => res,
                }
            }
        })
        .await
        .unwrap_or_else(|e| (String::new(), Err(e.to_string())));

        if let Err(e) = verr {
            let _ = fs::remove_dir_all(&stage_dir);
            self.fail(
                &format!("Verification failed for {bin_name}: {e} ({})", out_txt.trim()),
                false,
                &notify_tx,
            )
            .await;
            return;
        }

        clean_managed_engine_dir(&target_dir);
        if let Err(e) = copy_stage_into_target(&stage_dir, &target_dir) {
            let _ = fs::remove_dir_all(&stage_dir);
            self.fail(&format!("Could not activate video runtime: {e}"), false, &notify_tx)
                .await;
            return;
        }
        let _ = fs::remove_dir_all(&stage_dir);

        let manifest = EngineManifest {
            variant: chosen_var.clone(),
            release_tag: rel.tag_name.clone(),
            installed_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        };
        if let Ok(json_s) = serde_json::to_string_pretty(&manifest) {
            let _ = fs::write(target_dir.join("video-engine-manifest.json"), json_s);
        }

        let mut st = self.state.write().await;
        st.installing = false;
        st.cancel_tx = None;
        st.speed_mbps = 0.0;
        st.progress_pct = 100.0;
        st.stage = format!("Installed & verified stable-diffusion.cpp {} ({chosen_var})", rel.tag_name);
        st.error.clear();
        drop(st);
        let _ = notify_tx.send(());
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_item(
        &self,
        cancel_rx: &watch::Receiver<bool>,
        url: &str,
        dest: &Path,
        base_done: u64,
        total_size: u64,
        idx: usize,
        count: usize,
        name: &str,
        notify_tx: &broadcast::Sender<()>,
    ) -> Result<(), (String, bool)> {
        let resp = self
            .client
            .get(url)
            .header("User-Agent", "ForgeLlamaStudio/2.2")
            .send()
            .await
            .map_err(|e| (e.to_string(), false))?;
        if !resp.status().is_success() {
            return Err((
                format!("Download failed for {name}: HTTP {}", resp.status().as_u16()),
                false,
            ));
        }

        let mut f = tokio::fs::File::create(dest)
            .await
            .map_err(|e| (e.to_string(), false))?;
        let mut stream = resp.bytes_stream();
        let mut written: u64 = 0;
        let mut win: u64 = 0;
        let mut last = Instant::now();

        while let Some(chunk_res) = stream.next().await {
            if *cancel_rx.borrow() {
                return Err(("cancelled".into(), true));
            }
            let chunk = chunk_res.map_err(|e| (e.to_string(), false))?;
            f.write_all(&chunk).await.map_err(|e| (e.to_string(), false))?;
            written += chunk.len() as u64;
            win += chunk.len() as u64;

            let dt = last.elapsed();
            if dt >= Duration::from_millis(250) {
                let spd = (win as f64 / 1_048_576.0) / dt.as_secs_f64();
                last = Instant::now();
                win = 0;
                let pct = if total_size > 0 {
                    5.0 + ((base_done + written) as f64 / total_size as f64) * 78.0
                } else {
                    15.0
                };
                let mut st = self.state.write().await;
                st.progress_pct = round1(pct);
                st.speed_mbps = round1(spd);
                st.downloaded_mb = round1((base_done + written) as f64 / 1_048_576.0);
                st.stage = format!(
                    "[{idx}/{count}] Downloading {name} ({:.1} MB · {spd:.1} MB/s)…",
                    written as f64 / 1_048_576.0
                );
                let _ = notify_tx.send(());
            }
        }
        f.flush().await.map_err(|e| (e.to_string(), false))?;
        Ok(())
    }
}
