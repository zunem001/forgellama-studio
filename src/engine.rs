use crate::config::{self, Config};
use crate::platform::{
    arch_name, hide_std_command, is_snapdragon_hardware, os_name, round1, SystemSpecs,
};
use chrono::Utc;
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tar::Archive;
use tokio::io::AsyncWriteExt;
use tokio::sync::{watch, RwLock};
use zip::ZipArchive;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveAsset {
    pub name: String,
    pub size: u64,
    #[serde(rename = "sizeMB")]
    pub size_mb: f64,
    pub url: String,
    pub role: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantOption {
    pub id: String,
    pub label: String,
    pub backend: String,
    pub description: String,
    pub recommended: bool,
    pub compatible: bool,
    pub installed: bool,
    pub up_to_date: bool,
    pub compat_note: String,
    #[serde(rename = "totalSizeMB")]
    pub total_size_mb: f64,
    pub assets: Vec<ArchiveAsset>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineManifest {
    pub variant: String,
    pub release_tag: String,
    pub installed_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownBinary {
    pub label: String,
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub build: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub variant: String,
    pub active: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentCheck {
    pub id: String,
    pub label: String,
    pub present: bool,
    pub required: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub installed: bool,
    pub binary_path: String,
    pub binary_dir: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub installed_build: String,
    #[serde(skip_serializing_if = "is_zero_i32", default)]
    pub installed_build_num: i32,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub installed_variant: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub compiler_info: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub active_backend: String,
    pub missing_cudart: bool,
    pub healthy: bool,
    pub components: Vec<ComponentCheck>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub installed: bool,
    pub path: String,
    pub variant: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub installed_variant: String,
    pub installing: bool,
    pub progress_pct: f64,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub stage: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub error: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub release_tag: String,
    #[serde(rename = "speedMBps", skip_serializing_if = "is_zero_f64", default)]
    pub speed_mbps: f64,
    #[serde(rename = "downloadedMB", skip_serializing_if = "is_zero_f64", default)]
    pub downloaded_mb: f64,
    #[serde(rename = "totalMB", skip_serializing_if = "is_zero_f64", default)]
    pub total_mb: f64,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub current_asset: String,
    #[serde(skip_serializing_if = "is_zero_usize", default)]
    pub asset_index: usize,
    #[serde(skip_serializing_if = "is_zero_usize", default)]
    pub asset_count: usize,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub latest_tag: String,
    #[serde(skip_serializing_if = "is_zero_i32", default)]
    pub latest_build_num: i32,
    pub update_available: bool,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub minor_update_tag: String,
    pub auto_install_wanted: bool,
    #[serde(rename = "gpuName", skip_serializing_if = "String::is_empty", default)]
    pub gpu_name: String,
    #[serde(rename = "gpuDriver", skip_serializing_if = "String::is_empty", default)]
    pub gpu_driver: String,
    #[serde(rename = "cudaMaxVer", skip_serializing_if = "String::is_empty", default)]
    pub cuda_max_ver: String,
    pub doctor: DoctorReport,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub variants: Vec<VariantOption>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub known_binaries: Vec<KnownBinary>,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}
fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}
fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    pub data_dir: String,
    pub variant: String,
    pub target_dir: String,
    pub cudart_only: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhRelease {
    pub tag_name: String,
    pub assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhAsset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineCapabilities {
    pub supports_fit: bool,
    pub supports_fit_target: bool,
    pub supports_ncmoe: bool,
    pub supports_moe_cache: bool,
    pub supports_load_mode: bool,
    pub supports_lazy_mode: bool,
    pub supports_spec_type: bool,
    pub supports_kv_unified: bool,
    pub supports_prio: bool,
    pub supports_op_offload: bool,
    pub supports_repack: bool,
    pub probed: bool,
}

impl EngineCapabilities {
    pub fn safe_fallback() -> Self {
        Self {
            supports_fit: true,
            supports_fit_target: false,
            supports_ncmoe: true,
            supports_moe_cache: false,
            supports_load_mode: false,
            supports_lazy_mode: false,
            supports_spec_type: false,
            supports_kv_unified: false,
            supports_prio: false,
            supports_op_offload: false,
            supports_repack: false,
            probed: false,
        }
    }
}

pub fn parse_help_capabilities(help_text: &str) -> EngineCapabilities {
    let low = help_text.to_ascii_lowercase();
    EngineCapabilities {
        supports_fit: low.contains("--fit ") || low.contains("--fit\t") || low.contains("--fit["),
        supports_fit_target: low.contains("--fit-target"),
        supports_ncmoe: low.contains("--n-cpu-moe") || low.contains("-ncmoe"),
        supports_moe_cache: low.contains("--moe-cache-mib"),
        supports_load_mode: low.contains("--load-mode"),
        supports_lazy_mode: low.contains("--lazy-mode"),
        supports_spec_type: low.contains("--spec-type") && low.contains("--spec-draft-model"),
        supports_kv_unified: low.contains("--kv-unified"),
        supports_prio: low.contains("--prio "),
        supports_op_offload: low.contains("--op-offload"),
        supports_repack: low.contains("--repack"),
        probed: true,
    }
}

#[derive(Clone)]
struct VersionCacheEntry {
    mod_nanos: i128,
    size: u64,
    output: String,
}

#[derive(Clone)]
struct CapsCacheEntry {
    mod_nanos: i128,
    size: u64,
    caps: EngineCapabilities,
}

#[derive(Clone)]
struct DoctorCacheEntry {
    key: String,
    checked_at: Instant,
    dir_mod_nanos: i128,
    bin_mod_nanos: i128,
    report: DoctorReport,
}

struct InstallState {
    installing: bool,
    progress_pct: f64,
    stage: String,
    err_msg: String,
    release_tag: String,
    speed_mbps: f64,
    downloaded_mb: f64,
    total_mb: f64,
    current_asset: String,
    asset_index: usize,
    asset_count: usize,
    cancel_tx: Option<watch::Sender<bool>>,
    data_dir: String,
}

struct RelCache {
    cached: Option<GhRelease>,
    fetched_at: Option<Instant>,
    fetching: bool,
}

pub struct Installer {
    state: RwLock<InstallState>,
    rel_cache: Mutex<RelCache>,
    ver_cache: Mutex<HashMap<String, VersionCacheEntry>>,
    caps_cache: Mutex<HashMap<String, CapsCacheEntry>>,
    doc_cache: Mutex<Option<DoctorCacheEntry>>,
    client: reqwest::Client,
}

fn re_build_num() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:build\s+|version:\s*b?|^b)(\d{4,7})").unwrap())
}

fn re_cuda_ver() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"-cuda-(\d+\.\d+)-").unwrap())
}

fn re_variant() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^llama-[^-]+-bin-([a-z0-9._-]+)\.(?:zip|tar\.gz)$").unwrap())
}

fn parse_major_minor(ver: &str) -> i32 {
    let parts: Vec<&str> = ver.trim().split('.').collect();
    let Ok(maj) = parts.first().copied().unwrap_or("").parse::<i32>() else {
        return 0;
    };
    let min = parts.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
    maj * 100 + min
}

pub fn parse_build_number(tag_or_str: &str) -> i32 {
    re_build_num()
        .captures(tag_or_str.trim())
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<i32>().ok())
        .unwrap_or(0)
}

pub fn parse_llama_version_output(out: &str) -> (String, i32, String) {
    let mut build_tag = String::new();
    let mut build_num = 0;
    let mut compiler = String::new();
    for raw_line in out.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if build_num == 0 {
            let n = parse_build_number(line);
            if n > 0 {
                build_num = n;
                build_tag = format!("b{n}");
            }
        }
        if line.to_lowercase().starts_with("built with ") {
            compiler = line["built with ".len()..].trim().to_string();
        }
    }
    (build_tag, build_num, compiler)
}

pub fn recommended_variant(specs: &SystemSpecs) -> String {
    let os = if specs.os.is_empty() {
        os_name()
    } else {
        specs.os.as_str()
    };
    let arch = if specs.arch.is_empty() {
        arch_name()
    } else {
        specs.arch.as_str()
    };
    let cuda_num = parse_major_minor(&specs.cuda_max_ver);
    match os {
        "windows" => {
            if arch == "arm64" {
                if specs.gpu_backend == "cuda" {
                    "win-cuda-13.5-arm64".into()
                } else if specs.gpu_backend == "opencl"
                    || is_snapdragon_hardware(&specs.cpu_name, &specs.gpu_name)
                {
                    "win-opencl-adreno-arm64".into()
                } else if specs.has_gpu {
                    "win-vulkan-arm64".into()
                } else {
                    "win-cpu-arm64".into()
                }
            } else if specs.gpu_backend == "cuda" {
                if cuda_num >= 1305 {
                    "win-cuda-13.5-x64".into()
                } else {
                    "win-cuda-12.4-x64".into()
                }
            } else if specs.has_gpu
                && (specs.gpu_backend == "vulkan" || specs.gpu_backend == "rocm")
            {
                "win-vulkan-x64".into()
            } else {
                "win-cpu-x64".into()
            }
        }
        "darwin" => {
            if arch == "arm64" {
                "macos-arm64".into()
            } else {
                "macos-x64".into()
            }
        }
        _ => {
            if arch == "arm64" {
                if specs.gpu_backend == "cuda" {
                    "ubuntu-cuda-13.5-arm64".into()
                } else if specs.gpu_backend == "opencl"
                    || is_snapdragon_hardware(&specs.cpu_name, &specs.gpu_name)
                {
                    "linux-arm64-snapdragon".into()
                } else if specs.has_gpu {
                    "ubuntu-vulkan-arm64".into()
                } else {
                    "ubuntu-arm64".into()
                }
            } else if specs.gpu_backend == "cuda" {
                if cuda_num >= 1305 {
                    "ubuntu-cuda-13.5-x64".into()
                } else if cuda_num == 0 || cuda_num >= 1208 {
                    "ubuntu-cuda-12.8-x64".into()
                } else {
                    "ubuntu-vulkan-x64".into()
                }
            } else if specs.has_gpu {
                "ubuntu-vulkan-x64".into()
            } else {
                "ubuntu-x64".into()
            }
        }
    }
}

pub fn build_variant_catalog(rel: &GhRelease, specs: &SystemSpecs) -> Vec<VariantOption> {
    let os = if specs.os.is_empty() {
        os_name()
    } else {
        specs.os.as_str()
    };
    let arch = if specs.arch.is_empty() {
        arch_name()
    } else {
        specs.arch.as_str()
    };
    let arch_suffix = if arch == "arm64" { "arm64" } else { "x64" };

    let mut cudart_by_variant: HashMap<String, &GhAsset> = HashMap::new();
    for a in &rel.assets {
        let low = a.name.to_lowercase();
        if !low.starts_with("cudart-llama") {
            continue;
        }
        let Some(idx) = low.find("-bin-") else { continue };
        let mut rest = &low[idx + 5..];
        rest = rest.strip_suffix(".tar.gz").unwrap_or(rest);
        rest = rest.strip_suffix(".zip").unwrap_or(rest);
        cudart_by_variant.insert(rest.to_string(), a);
    }

    let cuda_num = parse_major_minor(&specs.cuda_max_ver);
    let gpu_lower = specs.gpu_name.to_lowercase();
    let is_amd = gpu_lower.contains("amd") || gpu_lower.contains("radeon");
    let is_intel = gpu_lower.contains("intel") || gpu_lower.contains("arc");

    let mut opts = Vec::new();
    let mut seen = HashSet::new();

    for a in &rel.assets {
        let Some(caps) = re_variant().captures(&a.name) else {
            continue;
        };
        let vid = caps.get(1).unwrap().as_str().to_lowercase();
        if !matches_os_arch(&vid, os, arch_suffix) || !seen.insert(vid.clone()) {
            continue;
        }
        let mut assets = vec![ArchiveAsset {
            name: a.name.clone(),
            size: a.size,
            size_mb: round1(a.size as f64 / 1_048_576.0),
            url: a.browser_download_url.clone(),
            role: "engine".to_string(),
        }];
        let mut total_bytes = a.size;
        if let Some(ca) = cudart_by_variant.get(&vid) {
            assets.push(ArchiveAsset {
                name: ca.name.clone(),
                size: ca.size,
                size_mb: round1(ca.size as f64 / 1_048_576.0),
                url: ca.browser_download_url.clone(),
                role: "cudart".to_string(),
            });
            total_bytes += ca.size;
        }
        opts.push(classify_variant(
            vid,
            assets,
            total_bytes,
            specs,
            cuda_num,
            is_amd,
            is_intel,
        ));
    }

    pick_best_recommended(&mut opts, specs);
    opts.sort_by(|a, b| {
        b.recommended
            .cmp(&a.recommended)
            .then_with(|| b.compatible.cmp(&a.compatible))
            .then_with(|| variant_priority(&a.backend).cmp(&variant_priority(&b.backend)))
    });
    opts
}

fn matches_os_arch(vid: &str, os: &str, arch_suffix: &str) -> bool {
    if vid.contains("android") || vid.contains("s390x") {
        return false;
    }
    match os {
        "windows" => vid.starts_with("win-") && vid.ends_with(&format!("-{arch_suffix}")),
        "darwin" => vid.starts_with("macos-") && vid.ends_with(&format!("-{arch_suffix}")),
        _ => {
            (vid.starts_with("ubuntu-") && vid.ends_with(&format!("-{arch_suffix}")))
                || (arch_suffix == "arm64" && vid == "linux-arm64-snapdragon")
        }
    }
}

fn variant_priority(backend: &str) -> i32 {
    match backend {
        "cuda" | "metal" => 1,
        "opencl" => 2,
        "vulkan" => 3,
        "rocm" => 4,
        "sycl" => 5,
        "openvino" => 6,
        _ => 7,
    }
}

fn classify_variant(
    vid: String,
    assets: Vec<ArchiveAsset>,
    total_bytes: u64,
    specs: &SystemSpecs,
    cuda_num: i32,
    is_amd: bool,
    is_intel: bool,
) -> VariantOption {
    let has_cudart = assets.len() > 1;
    let mut opt = VariantOption {
        id: vid.clone(),
        total_size_mb: round1(total_bytes as f64 / 1_048_576.0),
        assets,
        compatible: true,
        ..Default::default()
    };
    let is_snap = is_snapdragon_hardware(&specs.cpu_name, &specs.gpu_name);

    if vid.contains("-cuda-") {
        opt.backend = "cuda".to_string();
        let cver = re_cuda_ver()
            .captures(&vid)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or("");
        let req_num = parse_major_minor(cver);
        if vid.ends_with("-arm64") {
            opt.label = if has_cudart {
                format!("NVIDIA CUDA {cver} ARM64 + Runtime (RTX / DGX Spark)")
            } else {
                format!("NVIDIA CUDA {cver} ARM64 (RTX / DGX Spark)")
            };
            opt.description = "Native ARM64 Blackwell CUDA acceleration for NVIDIA RTX Spark (N1X) & DGX Spark (GB10) — bundles llama.cpp + ARM64 cudart/cuBLAS.".to_string();
        } else {
            opt.label = if has_cudart {
                format!("NVIDIA CUDA {cver} + Runtime (cudart)")
            } else {
                format!("NVIDIA CUDA {cver}")
            };
            opt.description = "Full NVIDIA Tensor Core acceleration — bundles llama.cpp + NVIDIA cudart/cuBLAS libraries.".to_string();
        }
        if specs.gpu_backend != "cuda" {
            opt.compatible = false;
            opt.compat_note = "Requires an NVIDIA GPU with CUDA driver".to_string();
        } else if cuda_num > 0 && req_num > cuda_num {
            opt.compatible = false;
            opt.compat_note = format!(
                "Requires NVIDIA driver with CUDA {cver}+ (your driver supports up to CUDA {})",
                specs.cuda_max_ver
            );
        } else if cuda_num > 0 {
            opt.compat_note = format!(
                "Verified compatible with your NVIDIA CUDA {} driver",
                specs.cuda_max_ver
            );
        } else {
            opt.compat_note = format!("Compatible with NVIDIA drivers supporting CUDA {cver}+");
        }
    } else if vid.contains("opencl-adreno") || vid.contains("snapdragon") {
        opt.backend = "opencl".to_string();
        if vid.starts_with("win-") {
            opt.label = "Qualcomm Adreno OpenCL (Snapdragon X / X2)".to_string();
            opt.description = "Hardware-accelerated Qualcomm Adreno OpenCL kernels engineered for Snapdragon X Elite, X Plus, and X2 Elite Windows on ARM PCs.".to_string();
        } else {
            opt.label = "Qualcomm Snapdragon ARM64 (Linux)".to_string();
            opt.description = "Optimized Qualcomm Snapdragon Oryon + Adreno/Hexagon runtime for Linux ARM64 devices.".to_string();
        }
        if is_snap || specs.gpu_backend == "opencl" {
            opt.compat_note = "Verified for Qualcomm Snapdragon ARM64 hardware".to_string();
        } else if specs.gpu_backend == "cuda" {
            opt.compatible = false;
            opt.compat_note = "Intended for Qualcomm Snapdragon / Adreno ARM64 systems".to_string();
        } else {
            opt.compat_note = "Designed for Qualcomm Snapdragon / Adreno GPUs".to_string();
        }
    } else if vid.starts_with("macos-") {
        opt.backend = "metal".to_string();
        if vid.ends_with("arm64") {
            opt.label = "Apple Silicon Metal (arm64)".to_string();
            opt.description =
                "Native Apple Silicon GPU acceleration with Unified Memory zero-copy.".to_string();
            opt.compat_note = "Verified for Apple Silicon Macs (M1–M5)".to_string();
        } else {
            opt.label = "macOS Intel (x64)".to_string();
            opt.description = "Native x86_64 macOS build with Metal & Accelerate.".to_string();
            opt.compat_note = "Compatible with Intel Macs".to_string();
        }
    } else if vid.contains("-vulkan-") {
        opt.backend = "vulkan".to_string();
        opt.label = "Vulkan Universal GPU".to_string();
        opt.description = "Lightweight cross-vendor GPU runtime (works on NVIDIA, AMD Radeon, and Intel Arc without CUDA DLLs).".to_string();
        opt.compat_note = if specs.has_gpu {
            "Compatible lightweight GPU alternative".to_string()
        } else {
            "Requires Vulkan-capable GPU driver".to_string()
        };
    } else if vid.contains("-rocm-") {
        opt.backend = "rocm".to_string();
        opt.label = "AMD ROCm / HIP".to_string();
        opt.description = "Native AMD Radeon GPU acceleration via ROCm.".to_string();
        if is_amd {
            opt.compat_note = "Compatible with supported AMD Radeon GPUs".to_string();
        } else {
            opt.compatible = false;
            opt.compat_note = "Requires an AMD Radeon GPU with ROCm support".to_string();
        }
    } else if vid.contains("-sycl-") {
        opt.backend = "sycl".to_string();
        opt.label = "Intel SYCL GPU".to_string();
        opt.description = "Intel Arc / oneAPI SYCL GPU runtime.".to_string();
        if is_intel {
            opt.compat_note = "Compatible with Intel Arc / oneAPI drivers".to_string();
        } else {
            opt.compatible = false;
            opt.compat_note = "Requires Intel oneAPI / Arc GPU".to_string();
        }
    } else if vid.contains("-openvino-") {
        opt.backend = "openvino".to_string();
        opt.label = "Intel OpenVINO".to_string();
        opt.description = "Intel OpenVINO accelerated inference runtime.".to_string();
        opt.compat_note = "Optimized for Intel CPU/NPU/GPU hardware".to_string();
        if !is_intel && specs.gpu_backend == "cuda" {
            opt.compatible = false;
            opt.compat_note = "Intended for Intel OpenVINO systems".to_string();
        }
    } else {
        opt.backend = "cpu".to_string();
        opt.label = "CPU Multi-ISA (AVX2 / Zen4 / NEON)".to_string();
        opt.description =
            "Zero-GPU universal CPU build with automatic SIMD kernel dispatch.".to_string();
        opt.compat_note = "Runs on any system without GPU drivers".to_string();
    }

    opt
}

fn pick_best_recommended(opts: &mut [VariantOption], specs: &SystemSpecs) {
    if opts.is_empty() {
        return;
    }
    let mut best_idx: Option<usize> = None;
    match specs.gpu_backend.as_str() {
        "cuda" => {
            let mut best_cuda = -1;
            for (i, o) in opts.iter().enumerate() {
                if o.backend == "cuda" && o.compatible {
                    let ver = re_cuda_ver()
                        .captures(&o.id)
                        .and_then(|c| c.get(1))
                        .map(|m| parse_major_minor(m.as_str()))
                        .unwrap_or(0);
                    if ver > best_cuda {
                        best_cuda = ver;
                        best_idx = Some(i);
                    }
                }
            }
            if best_idx.is_none() {
                best_idx = opts
                    .iter()
                    .position(|o| o.backend == "vulkan" && o.compatible);
            }
        }
        "metal" => {
            best_idx = opts
                .iter()
                .position(|o| o.backend == "metal" && o.compatible);
        }
        "opencl" => {
            best_idx = opts
                .iter()
                .position(|o| o.backend == "opencl" && o.compatible)
                .or_else(|| {
                    opts.iter()
                        .position(|o| o.backend == "vulkan" && o.compatible)
                });
        }
        "vulkan" | "rocm" => {
            best_idx = opts
                .iter()
                .position(|o| o.backend == "vulkan" && o.compatible);
        }
        _ => {
            best_idx = opts
                .iter()
                .position(|o| o.backend == "cpu" && o.compatible);
        }
    }
    if best_idx.is_none() {
        best_idx = opts.iter().position(|o| o.compatible);
    }
    if let Some(idx) = best_idx {
        opts[idx].recommended = true;
    }
}

pub fn inspect_directory<F>(
    bin_path: &str,
    specs: &SystemSpecs,
    probe_version: F,
) -> DoctorReport
where
    F: Fn(&str) -> String,
{
    let mut rep = DoctorReport {
        binary_path: bin_path.to_string(),
        binary_dir: if bin_path.is_empty() {
            String::new()
        } else {
            Path::new(bin_path)
                .parent()
                .and_then(|p| p.to_str())
                .unwrap_or("")
                .to_string()
        },
        ..Default::default()
    };

    let Ok(st) = fs::metadata(bin_path) else {
        let mut comps = vec![
            ComponentCheck {
                id: "core".into(),
                label: "Core llama-server Engine".into(),
                present: false,
                required: true,
                detail: "Not installed yet — click Install below".into(),
            },
            ComponentCheck {
                id: "gpu".into(),
                label: "GPU Compute Backend".into(),
                present: false,
                required: specs.has_gpu,
                detail: format!(
                    "Expected {} backend for {}",
                    specs.gpu_backend.to_uppercase(),
                    if specs.gpu_name.trim().is_empty() {
                        "this system"
                    } else {
                        specs.gpu_name.as_str()
                    }
                ),
            },
        ];
        if specs.gpu_backend == "cuda" {
            comps.push(ComponentCheck {
                id: "cudart".into(),
                label: "NVIDIA CUDA Runtime (cudart)".into(),
                present: false,
                required: true,
                detail: "Bundled automatically with CUDA installer".into(),
            });
        }
        rep.components = comps;
        return rep;
    };
    if st.is_dir() {
        return rep;
    }

    rep.installed = true;
    let ver_out = probe_version(bin_path);
    let (btag, bnum, comp) = parse_llama_version_output(&ver_out);
    rep.installed_build = btag;
    rep.installed_build_num = bnum;
    rep.compiler_info = comp;

    let mut has_llama_lib = false;
    let mut cuda_lib = (String::new(), 0u64);
    let mut opencl_lib = (String::new(), 0u64);
    let mut npu_lib = String::new();
    let mut vulk_lib = (String::new(), 0u64);
    let mut rocm_lib = String::new();
    let mut metal_lib = String::new();
    let mut cudart_files = Vec::new();
    let mut cudart_bytes: u64 = 0;
    let mut has_cudart_dll = false;
    let mut has_cublas_dll = false;
    let mut mtmd = (String::new(), 0u64);
    let mut cpu_kernels = Vec::new();

    if let Ok(entries) = fs::read_dir(&rep.binary_dir) {
        for e in entries.flatten() {
            if !e.file_type().map(|t| !t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let low = name.to_lowercase();
            let sz = e.metadata().map(|m| m.len()).unwrap_or(0);

            if low.starts_with("llama.dll") || low.starts_with("libllama.") {
                has_llama_lib = true;
            }
            if low.contains("ggml-cuda") && is_shared_lib(&low) {
                cuda_lib = (name.clone(), sz);
            }
            if low.contains("ggml-opencl") && is_shared_lib(&low) {
                opencl_lib = (name.clone(), sz);
            }
            if (low.contains("ggml-qnn") || low.contains("ggml-hexagon")) && is_shared_lib(&low) {
                npu_lib = name.clone();
            }
            if low.contains("ggml-vulkan") && is_shared_lib(&low) {
                vulk_lib = (name.clone(), sz);
            }
            if (low.contains("ggml-rocm") || low.contains("ggml-hip")) && is_shared_lib(&low) {
                rocm_lib = name.clone();
            }
            if low.contains("ggml-metal") && is_shared_lib(&low) {
                metal_lib = name.clone();
            }
            if (low.starts_with("cudart64_") || low.starts_with("libcudart."))
                && is_shared_lib(&low)
            {
                has_cudart_dll = true;
                cudart_files.push(name.clone());
                cudart_bytes += sz;
            }
            if (low.starts_with("cublas64_")
                || low.starts_with("cublaslt64_")
                || low.starts_with("libcublas.")
                || low.starts_with("libcublaslt."))
                && is_shared_lib(&low)
            {
                has_cublas_dll = true;
                cudart_files.push(name.clone());
                cudart_bytes += sz;
            }
            if (low.starts_with("mtmd.") || low.starts_with("libmtmd.")) && is_shared_lib(&low) {
                mtmd = (name.clone(), sz);
            }
            if (low.starts_with("ggml-cpu") || low.starts_with("libggml-cpu"))
                && is_shared_lib(&low)
            {
                let mut tag = low.strip_prefix("lib").unwrap_or(&low);
                tag = tag.strip_prefix("ggml-cpu-").unwrap_or(tag);
                tag = tag.strip_suffix(".dll").unwrap_or(tag);
                tag = tag.strip_suffix(".so").unwrap_or(tag);
                tag = tag.strip_suffix(".dylib").unwrap_or(tag);
                cpu_kernels.push(tag.to_string());
            }
        }
    }

    cudart_files.sort();
    cpu_kernels.sort();

    let mut core_detail = Path::new(bin_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("llama-server")
        .to_string();
    if !rep.installed_build.is_empty() {
        core_detail.push_str(" · ");
        core_detail.push_str(&rep.installed_build);
    }
    if has_llama_lib {
        core_detail.push_str(" (+ core libs)");
    }

    let (gpu_present, gpu_detail, active_backend) = if !cuda_lib.0.is_empty() {
        (
            true,
            format!("{} ({:.1} MB)", cuda_lib.0, cuda_lib.1 as f64 / 1_048_576.0),
            "cuda".to_string(),
        )
    } else if !metal_lib.is_empty() || (specs.os == "darwin" && specs.gpu_backend == "metal") {
        (
            true,
            if metal_lib.is_empty() {
                "Apple Metal Unified Memory (built-in)".to_string()
            } else {
                metal_lib
            },
            "metal".to_string(),
        )
    } else if !opencl_lib.0.is_empty() {
        (
            true,
            format!(
                "{} ({:.1} MB · Adreno OpenCL)",
                opencl_lib.0,
                opencl_lib.1 as f64 / 1_048_576.0
            ),
            "opencl".to_string(),
        )
    } else if !npu_lib.is_empty() {
        (true, format!("{npu_lib} (Hexagon NPU)"), "npu".to_string())
    } else if !vulk_lib.0.is_empty() {
        (
            true,
            format!("{} ({:.1} MB)", vulk_lib.0, vulk_lib.1 as f64 / 1_048_576.0),
            "vulkan".to_string(),
        )
    } else if !rocm_lib.is_empty() {
        (true, rocm_lib, "rocm".to_string())
    } else {
        (
            false,
            "CPU-only build (no GPU offload library)".to_string(),
            "cpu".to_string(),
        )
    };
    rep.active_backend = active_backend;

    let mut checks = vec![
        ComponentCheck {
            id: "core".into(),
            label: "Core llama-server Engine".into(),
            present: true,
            required: true,
            detail: core_detail,
        },
        ComponentCheck {
            id: "gpu".into(),
            label: "GPU Compute Backend".into(),
            present: gpu_present,
            required: specs.has_gpu,
            detail: gpu_detail,
        },
    ];

    if !cuda_lib.0.is_empty() || (specs.gpu_backend == "cuda" && !gpu_present) {
        let cudart_ok = has_cudart_dll && has_cublas_dll;
        let detail = if cudart_ok {
            format!(
                "{} ({:.1} MB)",
                cudart_files.join(", "),
                cudart_bytes as f64 / 1_048_576.0
            )
        } else if !cudart_files.is_empty() {
            format!(
                "Incomplete ({} found, missing companion CUDA DLLs)",
                cudart_files.join(", ")
            )
        } else {
            "Missing cudart / cuBLAS DLLs — click Repair CUDA Runtime".to_string()
        };
        if !cuda_lib.0.is_empty() && !cudart_ok {
            rep.missing_cudart = true;
        }
        checks.push(ComponentCheck {
            id: "cudart".into(),
            label: "NVIDIA CUDA Runtime (cudart + cuBLAS)".into(),
            present: cudart_ok,
            required: !cuda_lib.0.is_empty(),
            detail,
        });
    }

    let mtmd_detail = if !mtmd.0.is_empty() {
        format!("{} ({:.1} MB · Vision/Audio)", mtmd.0, mtmd.1 as f64 / 1_048_576.0)
    } else {
        "Not bundled (text-only models still work)".to_string()
    };
    checks.push(ComponentCheck {
        id: "mtmd".into(),
        label: "Multimodal / Vision Runtime".into(),
        present: !mtmd.0.is_empty(),
        required: false,
        detail: mtmd_detail,
    });

    let cpu_detail = if cpu_kernels.is_empty() {
        "Built-in native CPU backend".to_string()
    } else {
        let n = cpu_kernels.len();
        let preview = &cpu_kernels[..n.min(4)];
        format!("{n} ISA kernels ({}…)", preview.join(", "))
    };
    checks.push(ComponentCheck {
        id: "cpu".into(),
        label: "CPU SIMD Dispatch Kernels".into(),
        present: true,
        required: false,
        detail: cpu_detail,
    });

    rep.components = checks;
    rep.healthy = rep.installed && !rep.missing_cudart;
    rep.installed_variant =
        detect_installed_variant(&rep.binary_dir, &rep.active_backend, &cudart_files, specs);
    rep
}

pub fn read_engine_manifest(dir: &str) -> Option<EngineManifest> {
    if dir.is_empty() {
        return None;
    }
    let raw = fs::read(Path::new(dir).join("engine-manifest.json")).ok()?;
    let m: EngineManifest = serde_json::from_slice(&raw).ok()?;
    if m.variant.trim().is_empty() {
        None
    } else {
        Some(m)
    }
}

pub fn write_engine_manifest(dir: &str, variant: &str, release_tag: &str) {
    if dir.is_empty() || variant.trim().is_empty() {
        return;
    }
    let m = EngineManifest {
        variant: variant.trim().to_lowercase(),
        release_tag: release_tag.trim().to_string(),
        installed_at: Utc::now().to_rfc3339(),
    };
    if let Ok(b) = serde_json::to_vec_pretty(&m) {
        let _ = fs::write(Path::new(dir).join("engine-manifest.json"), b);
    }
}

fn detect_installed_variant(
    dir: &str,
    active_backend: &str,
    cudart_files: &[String],
    specs: &SystemSpecs,
) -> String {
    if let Some(m) = read_engine_manifest(dir) {
        return m.variant.trim().to_lowercase();
    }
    let os = if specs.os.is_empty() {
        os_name()
    } else {
        specs.os.as_str()
    };
    let arch = if specs.arch.is_empty() {
        arch_name()
    } else {
        specs.arch.as_str()
    };
    let arch_suffix = if arch == "arm64" { "arm64" } else { "x64" };
    if os == "darwin" {
        return format!("macos-{arch_suffix}");
    }
    let prefix = if os == "windows" { "win-" } else { "ubuntu-" };
    match active_backend {
        "cuda" => {
            let has13 = cudart_files
                .iter()
                .any(|f| f.to_lowercase().contains("_13") || f.to_lowercase().contains(".so.13"));
            let has12 = cudart_files
                .iter()
                .any(|f| f.to_lowercase().contains("_12") || f.to_lowercase().contains(".so.12"));
            if has13 {
                format!("{prefix}cuda-13.5-{arch_suffix}")
            } else if has12 {
                if os == "windows" {
                    format!("win-cuda-12.4-{arch_suffix}")
                } else {
                    format!("ubuntu-cuda-12.8-{arch_suffix}")
                }
            } else {
                format!("{prefix}cuda-{arch_suffix}")
            }
        }
        "opencl" => {
            if os == "windows" {
                "win-opencl-adreno-arm64".into()
            } else {
                "linux-arm64-snapdragon".into()
            }
        }
        "vulkan" => format!("{prefix}vulkan-{arch_suffix}"),
        "rocm" => format!("{prefix}rocm-10.0-{arch_suffix}"),
        _ => {
            if os == "windows" {
                format!("win-cpu-{arch_suffix}")
            } else {
                format!("ubuntu-{arch_suffix}")
            }
        }
    }
}

pub fn variant_matches_installed(vid: &str, installed_var: &str) -> bool {
    if vid.is_empty() || installed_var.is_empty() {
        return false;
    }
    let v = vid.trim().to_lowercase();
    let iv = installed_var.trim().to_lowercase();
    if v == iv {
        return true;
    }
    (v.contains("-cuda-13.") && iv.contains("-cuda-13."))
        || (v.contains("-cuda-12.") && iv.contains("-cuda-12."))
}

fn is_shared_lib(low: &str) -> bool {
    low.ends_with(".dll")
        || low.ends_with(".dylib")
        || low.ends_with(".so")
        || low.contains(".so.")
}

impl Installer {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(InstallState {
                installing: false,
                progress_pct: 0.0,
                stage: String::new(),
                err_msg: String::new(),
                release_tag: String::new(),
                speed_mbps: 0.0,
                downloaded_mb: 0.0,
                total_mb: 0.0,
                current_asset: String::new(),
                asset_index: 0,
                asset_count: 0,
                cancel_tx: None,
                data_dir: String::new(),
            }),
            rel_cache: Mutex::new(RelCache {
                cached: None,
                fetched_at: None,
                fetching: false,
            }),
            ver_cache: Mutex::new(HashMap::new()),
            caps_cache: Mutex::new(HashMap::new()),
            doc_cache: Mutex::new(None),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(600))
                .build()
                .unwrap(),
        }
    }

    pub async fn set_data_dir(&self, dir: &str) {
        self.state.write().await.data_dir = dir.to_string();
    }

    fn probe_binary_version(&self, bin_path: &str) -> String {
        let Ok(st) = fs::metadata(bin_path) else {
            return String::new();
        };
        if st.is_dir() {
            return String::new();
        }
        let mod_nanos = st
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i128)
            .unwrap_or(0);
        let size = st.len();
        {
            let cache = self.ver_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ent) = cache.get(bin_path) {
                if ent.mod_nanos == mod_nanos && ent.size == size {
                    return ent.output.clone();
                }
            }
        }
        let res = verify_binary_loads(bin_path).0.trim().to_string();
        {
            let mut cache = self.ver_cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.insert(
                bin_path.to_string(),
                VersionCacheEntry {
                    mod_nanos,
                    size,
                    output: res.clone(),
                },
            );
        }
        res
    }

    pub fn probe_capabilities(&self, bin_path: &str) -> EngineCapabilities {
        let Ok(st) = fs::metadata(bin_path) else {
            return EngineCapabilities::safe_fallback();
        };
        if st.is_dir() {
            return EngineCapabilities::safe_fallback();
        }
        let mod_nanos = st
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i128)
            .unwrap_or(0);
        let size = st.len();
        {
            let cache = self.caps_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ent) = cache.get(bin_path) {
                if ent.mod_nanos == mod_nanos && ent.size == size {
                    return ent.caps.clone();
                }
            }
        }
        let mut cmd = Command::new(bin_path);
        cmd.arg("--help");
        hide_std_command(&mut cmd);
        let caps = match cmd.output() {
            Ok(out) => {
                let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
                if !out.stderr.is_empty() {
                    combined.push('\n');
                    combined.push_str(&String::from_utf8_lossy(&out.stderr));
                }
                if combined.trim().is_empty() {
                    EngineCapabilities::safe_fallback()
                } else {
                    parse_help_capabilities(&combined)
                }
            }
            Err(_) => EngineCapabilities::safe_fallback(),
        };
        let mut cache = self.caps_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.insert(
            bin_path.to_string(),
            CapsCacheEntry {
                mod_nanos,
                size,
                caps: caps.clone(),
            },
        );
        caps
    }

    fn inspect_cached(&self, bin_path: &str, specs: &SystemSpecs, bypass_cache: bool) -> DoctorReport {
        let key = format!(
            "{}|{}|{}|{}",
            bin_path, specs.os, specs.gpu_backend, specs.cuda_max_ver
        );
        let (mut dir_mod, mut bin_mod) = (0i128, 0i128);
        if !bin_path.is_empty() {
            if let Ok(st) = fs::metadata(bin_path) {
                bin_mod = st
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i128)
                    .unwrap_or(0);
            }
            if let Some(dir) = Path::new(bin_path).parent() {
                if let Ok(dst) = fs::metadata(dir) {
                    dir_mod = dst
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos() as i128)
                        .unwrap_or(0);
                }
            }
        }
        if !bypass_cache {
            let cache = self.doc_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref c) = *cache {
                if c.key == key
                    && c.dir_mod_nanos == dir_mod
                    && c.bin_mod_nanos == bin_mod
                    && c.checked_at.elapsed() < Duration::from_secs(4)
                {
                    return c.report.clone();
                }
            }
        }
        let rep = inspect_directory(bin_path, specs, |p| self.probe_binary_version(p));
        {
            let mut cache = self.doc_cache.lock().unwrap_or_else(|e| e.into_inner());
            *cache = Some(DoctorCacheEntry {
                key,
                checked_at: Instant::now(),
                dir_mod_nanos: dir_mod,
                bin_mod_nanos: bin_mod,
                report: rep.clone(),
            });
        }
        rep
    }

    async fn get_cached_release(self: &Arc<Self>, allow_blocking_fetch: bool) -> Option<GhRelease> {
        let need_bg = {
            let mut rc = self.rel_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let (Some(ref rel), Some(at)) = (&rc.cached, rc.fetched_at) {
                if at.elapsed() < Duration::from_secs(600) {
                    return Some(rel.clone());
                }
            }
            if allow_blocking_fetch {
                false
            } else if !rc.fetching {
                rc.fetching = true;
                true
            } else {
                false
            }
        };

        if allow_blocking_fetch {
            if let Ok(rel) = fetch_latest_full_release(&self.client).await {
                let mut rc = self.rel_cache.lock().unwrap_or_else(|e| e.into_inner());
                rc.cached = Some(rel.clone());
                rc.fetched_at = Some(Instant::now());
                return Some(rel);
            }
            return self
                .rel_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cached
                .clone();
        }

        if need_bg {
            let me = Arc::clone(self);
            tokio::spawn(async move {
                let res = fetch_latest_full_release(&me.client).await;
                let mut rc = me.rel_cache.lock().unwrap_or_else(|e| e.into_inner());
                rc.fetching = false;
                if let Ok(rel) = res {
                    rc.cached = Some(rel);
                    rc.fetched_at = Some(Instant::now());
                }
            });
        }

        self.rel_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cached
            .clone()
    }

    pub async fn get_status(self: &Arc<Self>, cfg: &Config, specs: &SystemSpecs) -> Status {
        self.build_status(cfg, specs, false).await
    }

    pub async fn get_detailed_status(self: &Arc<Self>, cfg: &Config, specs: &SystemSpecs) -> Status {
        self.build_status(cfg, specs, true).await
    }

    async fn build_status(
        self: &Arc<Self>,
        cfg: &Config,
        specs: &SystemSpecs,
        fetch_remote: bool,
    ) -> Status {
        let server_path = cfg.llama_server.clone();
        let specs_c = specs.clone();
        let me_doc = Arc::clone(self);
        let doc = tokio::task::spawn_blocking(move || {
            me_doc.inspect_cached(&server_path, &specs_c, fetch_remote)
        })
        .await
        .unwrap_or_default();

        let rel = self.get_cached_release(fetch_remote).await;

        let mut variants = Vec::new();
        let mut latest_tag = String::new();
        let mut latest_num = 0;
        let mut rec_variant = recommended_variant(specs);
        if let Some(ref r) = rel {
            latest_tag = r.tag_name.clone();
            latest_num = parse_build_number(&r.tag_name);
            variants = build_variant_catalog(r, specs);
            if let Some(v) = variants.iter().find(|v| v.recommended) {
                rec_variant = v.id.clone();
            }
        }

        let mut update_avail = false;
        let mut minor_update_tag = String::new();
        if doc.installed && doc.installed_build_num > 0 && latest_num > doc.installed_build_num {
            if latest_num - doc.installed_build_num >= 35 {
                update_avail = true;
            } else {
                minor_update_tag = latest_tag.clone();
            }
        }

        if doc.installed && !doc.installed_variant.is_empty() && !variants.is_empty() {
            for v in &mut variants {
                if variant_matches_installed(&v.id, &doc.installed_variant) {
                    v.installed = true;
                    v.up_to_date = !update_avail && doc.healthy;
                }
            }
            variants.sort_by(|a, b| {
                b.installed
                    .cmp(&a.installed)
                    .then_with(|| b.recommended.cmp(&a.recommended))
                    .then_with(|| b.compatible.cmp(&a.compatible))
                    .then_with(|| variant_priority(&a.backend).cmp(&variant_priority(&b.backend)))
            });
        }

        let known = if fetch_remote {
            let cfg_c = cfg.clone();
            let specs_k = specs.clone();
            let me_k = Arc::clone(self);
            let data_dir = me_k.state.read().await.data_dir.clone();
            tokio::task::spawn_blocking(move || {
                me_k.discover_known_binaries(&data_dir, &cfg_c, &specs_k)
            })
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        let st = self.state.read().await;
        Status {
            installed: doc.installed,
            path: cfg.llama_server.clone(),
            variant: rec_variant,
            installed_variant: doc.installed_variant.clone(),
            installing: st.installing,
            progress_pct: st.progress_pct,
            stage: st.stage.clone(),
            error: st.err_msg.clone(),
            release_tag: st.release_tag.clone(),
            speed_mbps: st.speed_mbps,
            downloaded_mb: st.downloaded_mb,
            total_mb: st.total_mb,
            current_asset: st.current_asset.clone(),
            asset_index: st.asset_index,
            asset_count: st.asset_count,
            latest_tag,
            latest_build_num: latest_num,
            update_available: update_avail,
            minor_update_tag,
            auto_install_wanted: false,
            gpu_name: specs.gpu_name.clone(),
            gpu_driver: specs.gpu_driver.clone(),
            cuda_max_ver: specs.cuda_max_ver.clone(),
            doctor: doc,
            variants,
            known_binaries: known,
        }
    }

    fn discover_known_binaries(
        &self,
        data_dir: &str,
        cfg: &Config,
        specs: &SystemSpecs,
    ) -> Vec<KnownBinary> {
        let bin_name = config::engine_binary_name();
        let mut cands: Vec<(&str, PathBuf)> = Vec::new();
        if !data_dir.is_empty() {
            cands.push((
                "Managed Studio Engine",
                Path::new(data_dir).join("engine").join(bin_name),
            ));
        }
        if !cfg.model_dir.is_empty() {
            cands.push((
                "Models Folder Engine",
                Path::new(&cfg.model_dir).join(bin_name),
            ));
        }
        if !cfg.llama_server.is_empty() {
            cands.push(("Configured Engine", PathBuf::from(&cfg.llama_server)));
        }

        let active_clean = cfg.llama_server.trim().to_lowercase();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (label, p) in cands {
            let clean = p.to_string_lossy().into_owned();
            let key = clean.to_lowercase();
            if !p.is_file() || !seen.insert(key.clone()) {
                continue;
            }
            let d = inspect_directory(&clean, specs, |bp| self.probe_binary_version(bp));
            out.push(KnownBinary {
                label: label.to_string(),
                path: clean,
                build: d.installed_build,
                variant: d.installed_variant,
                active: key == active_clean,
            });
        }
        out
    }

    pub async fn start_install<F>(
        self: &Arc<Self>,
        opts: InstallOptions,
        specs: SystemSpecs,
        on_complete: F,
    ) -> Result<(), String>
    where
        F: FnOnce(String) + Send + 'static,
    {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut st = self.state.write().await;
            if st.installing {
                return Err("engine installation already in progress".to_string());
            }
            st.installing = true;
            st.progress_pct = 2.0;
            st.stage = "Fetching latest official llama.cpp release…".to_string();
            st.err_msg.clear();
            st.speed_mbps = 0.0;
            st.downloaded_mb = 0.0;
            st.total_mb = 0.0;
            st.current_asset.clear();
            st.asset_index = 0;
            st.asset_count = 0;
            st.cancel_tx = Some(cancel_tx);
        }

        let variant = if opts.variant.trim().is_empty() {
            recommended_variant(&specs)
        } else {
            opts.variant.trim().to_string()
        };
        let managed_path = Path::new(&opts.data_dir).join("engine");
        let (target_dir, is_managed_dir) = if opts.target_dir.trim().is_empty() {
            (managed_path.to_string_lossy().into_owned(), true)
        } else {
            let td = opts.target_dir.trim().to_string();
            let is_m = !opts.data_dir.is_empty()
                && td.eq_ignore_ascii_case(managed_path.to_str().unwrap_or(""));
            (td, is_m)
        };

        let me = Arc::clone(self);
        tokio::spawn(async move {
            me.run_install(
                cancel_rx,
                target_dir,
                is_managed_dir,
                variant,
                opts.cudart_only,
                specs,
                on_complete,
            )
            .await;
        });
        Ok(())
    }

    pub async fn cancel_install(&self) -> bool {
        let st = self.state.read().await;
        if st.installing {
            if let Some(ref tx) = st.cancel_tx {
                let _ = tx.send(true);
                return true;
            }
        }
        false
    }

    async fn set_progress(&self, pct: f64, stage: String) {
        let mut st = self.state.write().await;
        st.progress_pct = round1(pct);
        st.stage = stage;
    }

    async fn fail(&self, err: &str, cancelled: bool) {
        let mut st = self.state.write().await;
        st.installing = false;
        st.cancel_tx = None;
        st.speed_mbps = 0.0;
        if cancelled {
            st.err_msg.clear();
            st.stage = "Cancelled".to_string();
        } else {
            st.err_msg = err.to_string();
            st.stage = "Failed".to_string();
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_install<F>(
        self: Arc<Self>,
        cancel_rx: watch::Receiver<bool>,
        target_dir: String,
        is_managed_dir: bool,
        variant: String,
        cudart_only: bool,
        specs: SystemSpecs,
        on_complete: F,
    ) where
        F: FnOnce(String) + Send + 'static,
    {
        let rel = match fetch_latest_full_release(&self.client).await {
            Ok(r) => r,
            Err(e) => {
                self.fail(&e, false).await;
                return;
            }
        };
        {
            let mut rc = self.rel_cache.lock().unwrap_or_else(|e| e.into_inner());
            rc.cached = Some(rel.clone());
            rc.fetched_at = Some(Instant::now());
        }

        let catalog = build_variant_catalog(&rel, &specs);
        let chosen_opt = catalog
            .into_iter()
            .find(|v| v.id.eq_ignore_ascii_case(&variant));
        let (chosen_id, assets) = if let Some(c) = chosen_opt {
            (c.id, c.assets)
        } else {
            match match_variant_assets(&rel, &variant) {
                Ok(a) => (variant.clone(), a),
                Err(e) => {
                    self.fail(&e, false).await;
                    return;
                }
            }
        };

        let download_list: Vec<ArchiveAsset> = assets
            .into_iter()
            .filter(|a| !cudart_only || a.role == "cudart")
            .collect();
        if download_list.is_empty() {
            let what = if cudart_only { "cudart" } else { "engine" };
            self.fail(
                &format!(
                    "no matching {what} archives found in release {} for variant {variant:?}",
                    rel.tag_name
                ),
                false,
            )
            .await;
            return;
        }

        let total_size: u64 = download_list.iter().map(|a| a.size).sum();
        {
            let mut st = self.state.write().await;
            st.release_tag = rel.tag_name.clone();
            st.total_mb = round1(total_size as f64 / 1_048_576.0);
            st.asset_count = download_list.len();
        }

        if let Err(e) = fs::create_dir_all(&target_dir) {
            self.fail(&e.to_string(), false).await;
            return;
        }

        let using_stage = !cudart_only;
        let stage_dir = if using_stage {
            let sd = format!("{target_dir}.staging");
            let _ = fs::remove_dir_all(&sd);
            if let Err(e) = fs::create_dir_all(&sd) {
                self.fail(&e.to_string(), false).await;
                return;
            }
            sd
        } else {
            target_dir.clone()
        };

        let mut done_bytes: u64 = 0;
        let asset_cnt = download_list.len();
        for (idx, a) in download_list.iter().enumerate() {
            if *cancel_rx.borrow() {
                if using_stage {
                    let _ = fs::remove_dir_all(&stage_dir);
                }
                self.fail("", true).await;
                return;
            }
            {
                let mut st = self.state.write().await;
                st.asset_index = idx + 1;
                st.current_asset = a.name.clone();
            }
            let label = format!(
                "[{}/{}] Downloading {} ({})…",
                idx + 1,
                asset_cnt,
                a.name,
                rel.tag_name
            );
            let pct = 5.0 + (done_bytes as f64 / (total_size.max(1) as f64)) * 78.0;
            self.set_progress(pct, label).await;

            let tmp_path = Path::new(&stage_dir).join(format!("{}.tmp", a.name));
            if let Err((err_s, is_cancel)) = self
                .download_archive(
                    &cancel_rx,
                    &a.url,
                    &tmp_path,
                    done_bytes,
                    total_size,
                    idx + 1,
                    asset_cnt,
                    &a.name,
                )
                .await
            {
                let _ = fs::remove_file(&tmp_path);
                if using_stage {
                    let _ = fs::remove_dir_all(&stage_dir);
                }
                self.fail(&err_s, is_cancel).await;
                return;
            }
            done_bytes += a.size;

            self.set_progress(
                85.0 + ((idx + 1) as f64 / asset_cnt as f64) * 8.0,
                format!("[{}/{}] Extracting {}…", idx + 1, asset_cnt, a.name),
            )
            .await;

            let tp_c = tmp_path.clone();
            let sd_c = stage_dir.clone();
            let is_zip = a.name.to_lowercase().ends_with(".zip");
            let ext_res = tokio::task::spawn_blocking(move || {
                let res = if is_zip {
                    extract_zip_flat(&tp_c, Path::new(&sd_c))
                } else {
                    extract_tar_gz_flat(&tp_c, Path::new(&sd_c))
                };
                let _ = fs::remove_file(&tp_c);
                res
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));

            if let Err(e) = ext_res {
                if using_stage {
                    let _ = fs::remove_dir_all(&stage_dir);
                }
                self.fail(&e, false).await;
                return;
            }
        }

        let bin_name = config::engine_binary_name();
        let final_bin: String;
        if using_stage {
            self.set_progress(95.0, "Verifying llama-server + runtime libraries…".into())
                .await;
            let mut staged_bin = Path::new(&stage_dir).join(bin_name);
            if !staged_bin.exists() {
                if let Some(found) = find_file_recursive(Path::new(&stage_dir), bin_name) {
                    staged_bin = found;
                } else {
                    let _ = fs::remove_dir_all(&stage_dir);
                    self.fail(
                        &format!("extracted archive did not contain {bin_name}"),
                        false,
                    )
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
            let (ver_out, verr) = tokio::task::spawn_blocking(move || verify_binary_loads(&sb_str))
                .await
                .unwrap_or_else(|e| (String::new(), Err(e.to_string())));
            if let Err(e) = verr {
                let _ = fs::remove_dir_all(&stage_dir);
                self.fail(
                    &format!(
                        "verification failed for {bin_name}: {e} ({})",
                        ver_out.trim()
                    ),
                    false,
                )
                .await;
                return;
            }

            self.set_progress(98.0, format!("Activating verified runtime in {target_dir}…"))
                .await;
            if is_managed_dir {
                clean_managed_engine_dir(Path::new(&target_dir));
            }
            if let Err(e) = copy_stage_into_target(Path::new(&stage_dir), Path::new(&target_dir)) {
                let _ = fs::remove_dir_all(&stage_dir);
                self.fail(
                    &format!(
                        "could not finalize install (if llama-server is currently running from {target_dir}, stop it first): {e}"
                    ),
                    false,
                )
                .await;
                return;
            }
            let _ = fs::remove_dir_all(&stage_dir);
            write_engine_manifest(&target_dir, &chosen_id, &rel.tag_name);
            let fb = Path::new(&target_dir).join(bin_name);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(m) = fs::metadata(&fb) {
                    let mut perm = m.permissions();
                    perm.set_mode(0o755);
                    let _ = fs::set_permissions(&fb, perm);
                }
            }
            final_bin = fb.to_string_lossy().into_owned();
        } else {
            let fb = Path::new(&target_dir).join(bin_name);
            if fb.exists() {
                self.set_progress(96.0, "Verifying repaired CUDA runtime…".into())
                    .await;
                let fb_c = fb.to_string_lossy().into_owned();
                let _ = tokio::task::spawn_blocking(move || verify_binary_loads(&fb_c)).await;
            }
            if read_engine_manifest(&target_dir).is_none() {
                write_engine_manifest(&target_dir, &chosen_id, &rel.tag_name);
            }
            final_bin = fb.to_string_lossy().into_owned();
        }

        self.ver_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&final_bin);
        *self.doc_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;

        if !cudart_only {
            on_complete(final_bin);
        }

        let mut st = self.state.write().await;
        st.installing = false;
        st.cancel_tx = None;
        st.speed_mbps = 0.0;
        st.progress_pct = 100.0;
        st.stage = if cudart_only {
            format!("CUDA Runtime (cudart) repaired ({})", rel.tag_name)
        } else {
            format!("Installed & verified {} ({variant})", rel.tag_name)
        };
        st.err_msg.clear();
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_archive(
        &self,
        cancel_rx: &watch::Receiver<bool>,
        url: &str,
        dest: &Path,
        base_done: u64,
        total_size: u64,
        idx: usize,
        count: usize,
        name: &str,
    ) -> Result<(), (String, bool)> {
        let resp = self
            .client
            .get(url)
            .header("User-Agent", "ForgeLlamaStudio/2.0")
            .send()
            .await
            .map_err(|e| (e.to_string(), false))?;
        if !resp.status().is_success() {
            return Err((
                format!("download failed for {name}: HTTP {}", resp.status().as_u16()),
                false,
            ));
        }
        let mut f = tokio::fs::File::create(dest)
            .await
            .map_err(|e| (e.to_string(), false))?;

        let mut stream = resp.bytes_stream();
        let mut written: u64 = 0;
        let mut win_bytes: u64 = 0;
        let mut last = Instant::now();
        while let Some(item) = stream.next().await {
            if *cancel_rx.borrow() {
                return Err(("cancelled".into(), true));
            }
            let chunk = item.map_err(|e| (e.to_string(), false))?;
            f.write_all(&chunk)
                .await
                .map_err(|e| (e.to_string(), false))?;
            written += chunk.len() as u64;
            win_bytes += chunk.len() as u64;
            let dt = last.elapsed();
            if dt >= Duration::from_millis(250) {
                let spd = (win_bytes as f64 / 1_048_576.0) / dt.as_secs_f64();
                last = Instant::now();
                win_bytes = 0;
                let pct = if total_size > 0 {
                    5.0 + ((base_done + written) as f64 / total_size as f64) * 78.0
                } else {
                    10.0
                };
                let mut st = self.state.write().await;
                st.progress_pct = round1(pct);
                st.speed_mbps = round1(spd);
                st.downloaded_mb = round1((base_done + written) as f64 / 1_048_576.0);
                st.stage = format!(
                    "[{idx}/{count}] Downloading {name} ({:.1} MB · {spd:.1} MB/s)…",
                    written as f64 / 1_048_576.0
                );
            }
        }
        f.flush().await.map_err(|e| (e.to_string(), false))?;
        Ok(())
    }
}

async fn fetch_latest_full_release(client: &reqwest::Client) -> Result<GhRelease, String> {
    let resp = client
        .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=8")
        .header("User-Agent", "ForgeLlamaStudio/2.0")
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!(
            "GitHub releases API returned HTTP {}",
            resp.status().as_u16()
        ));
    }
    let rels: Vec<GhRelease> = resp.json().await.map_err(|e| e.to_string())?;
    rels.into_iter()
        .find(|r| r.assets.len() >= 5)
        .ok_or_else(|| "no full official llama.cpp release found".to_string())
}

fn match_variant_assets(rel: &GhRelease, variant: &str) -> Result<Vec<ArchiveAsset>, String> {
    let mut main_asset: Option<&GhAsset> = None;
    let mut cudart_asset: Option<&GhAsset> = None;
    let needle = format!("-bin-{}.", variant.to_lowercase());
    for a in &rel.assets {
        let low = a.name.to_lowercase();
        if low.starts_with("llama-") && low.contains(&needle) {
            main_asset = Some(a);
        }
        if low.starts_with("cudart-llama") && low.contains(&needle) {
            cudart_asset = Some(a);
        }
    }
    let Some(ma) = main_asset else {
        return Err(format!(
            "no official llama.cpp binary found for platform variant {variant:?}"
        ));
    };
    let mut out = vec![ArchiveAsset {
        name: ma.name.clone(),
        size: ma.size,
        size_mb: round1(ma.size as f64 / 1_048_576.0),
        url: ma.browser_download_url.clone(),
        role: "engine".into(),
    }];
    if let Some(ca) = cudart_asset {
        out.push(ArchiveAsset {
            name: ca.name.clone(),
            size: ca.size,
            size_mb: round1(ca.size as f64 / 1_048_576.0),
            url: ca.browser_download_url.clone(),
            role: "cudart".into(),
        });
    }
    Ok(out)
}

pub(crate) fn verify_binary_loads(bin_path: &str) -> (String, Result<(), String>) {
    let dir = Path::new(bin_path).parent().unwrap_or_else(|| Path::new("."));
    let mut cmd = Command::new(bin_path);
    cmd.arg("--version").current_dir(dir);
    hide_std_command(&mut cmd);
    #[cfg(target_os = "macos")]
    cmd.env("DYLD_LIBRARY_PATH", dir);
    #[cfg(all(unix, not(target_os = "macos")))]
    cmd.env("LD_LIBRARY_PATH", dir);
    match cmd.output() {
        Ok(o) => {
            let mut combined = String::from_utf8_lossy(&o.stdout).into_owned();
            combined.push_str(&String::from_utf8_lossy(&o.stderr));
            if o.status.success() {
                (combined, Ok(()))
            } else {
                (combined, Err(format!("exit status {}", o.status)))
            }
        }
        Err(e) => (String::new(), Err(e.to_string())),
    }
}

pub(crate) fn clean_managed_engine_dir(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if !e.file_type().map(|t| !t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.ends_with(".gguf") || name.ends_with(".part") {
            continue;
        }
        let _ = fs::remove_file(e.path());
    }
}

pub(crate) fn copy_stage_into_target(stage_dir: &Path, target_dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(stage_dir).map_err(|e| e.to_string())?;
    for e in entries.flatten() {
        let src = e.path();
        let dst = target_dir.join(e.file_name());
        let meta = fs::symlink_metadata(&src).map_err(|e| e.to_string())?;
        if meta.file_type().is_dir() {
            continue;
        }
        #[cfg(unix)]
        if meta.file_type().is_symlink() {
            if let Ok(link_target) = fs::read_link(&src) {
                let _ = fs::remove_file(&dst);
                let _ = std::os::unix::fs::symlink(link_target, &dst);
            }
            continue;
        }
        let _ = fs::remove_file(&dst);
        if fs::rename(&src, &dst).is_err() {
            fs::copy(&src, &dst).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(crate) fn extract_zip_flat(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let f = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zr = ZipArchive::new(f).map_err(|e| e.to_string())?;
    for i in 0..zr.len() {
        let mut entry = zr.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(base) = Path::new(entry.name()).file_name() else {
            continue;
        };
        let target = dest_dir.join(base);
        let mut out = File::create(&target).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn extract_tar_gz_flat(tgz_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let f = File::open(tgz_path).map_err(|e| e.to_string())?;
    let gz = GzDecoder::new(f);
    let mut tr = Archive::new(gz);
    for entry_res in tr.entries().map_err(|e| e.to_string())? {
        let mut entry = entry_res.map_err(|e| e.to_string())?;
        let et = entry.header().entry_type();
        let entry_path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let Some(base) = entry_path.file_name().map(|s| s.to_os_string()) else {
            continue;
        };
        let target = dest_dir.join(&base);
        if et.is_symlink() {
            #[cfg(unix)]
            if let Ok(Some(link)) = entry.link_name() {
                if let Some(lb) = link.file_name() {
                    let _ = fs::remove_file(&target);
                    let _ = std::os::unix::fs::symlink(lb, &target);
                }
            }
            continue;
        }
        if et.is_hard_link() {
            if let Ok(Some(link)) = entry.link_name() {
                if let Some(lb) = link.file_name() {
                    let _ = fs::remove_file(&target);
                    let _ = fs::hard_link(dest_dir.join(lb), &target);
                }
            }
            continue;
        }
        if !et.is_file() {
            continue;
        }
        let mut out = File::create(&target).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Ok(mode) = entry.header().mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

pub(crate) fn find_file_recursive(root: &Path, name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, name) {
                return Some(found);
            }
        } else if p
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case(name))
            .unwrap_or(false)
        {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn mock_b13026_release() -> GhRelease {
        let asset = |name: &str, size: u64, url: &str| GhAsset {
            name: name.into(),
            size,
            browser_download_url: url.into(),
        };
        GhRelease {
            tag_name: "b13026".into(),
            assets: vec![
                asset("llama-b13026-bin-win-cuda-12.4-x64.zip", 375809638, "https://example.invalid/win-cuda-12.4.zip"),
                asset("cudart-llama-bin-win-cuda-12.4-x64.zip", 391433420, "https://example.invalid/cudart-win-12.4.zip"),
                asset("llama-b13026-bin-win-cuda-13.5-x64.zip", 235000000, "https://example.invalid/win-cuda-13.5.zip"),
                asset("cudart-llama-bin-win-cuda-13.5-x64.zip", 426000000, "https://example.invalid/cudart-win-13.5.zip"),
                asset("llama-b13026-bin-win-cuda-13.5-arm64.zip", 228000000, "https://example.invalid/win-cuda-13.5-arm64.zip"),
                asset("cudart-llama-bin-win-cuda-13.5-arm64.zip", 410000000, "https://example.invalid/cudart-win-cuda-13.5-arm64.zip"),
                asset("llama-b13026-bin-win-opencl-adreno-arm64.zip", 29000000, "https://example.invalid/win-opencl-adreno-arm64.zip"),
                asset("llama-b13026-bin-win-vulkan-arm64.zip", 34000000, "https://example.invalid/win-vulkan-arm64.zip"),
                asset("llama-b13026-bin-win-cpu-arm64.zip", 22000000, "https://example.invalid/win-cpu-arm64.zip"),
                asset("llama-b13026-bin-win-vulkan-x64.zip", 38692454, "https://example.invalid/win-vulkan.zip"),
                asset("llama-b13026-bin-win-rocm-10.0-x64.zip", 314887372, "https://example.invalid/win-rocm.zip"),
                asset("llama-b13026-bin-win-cpu-x64.zip", 25585254, "https://example.invalid/win-cpu.zip"),
                asset("llama-b13026-bin-macos-arm64.tar.gz", 17091788, "https://example.invalid/macos-arm64.tar.gz"),
                asset("llama-b13026-bin-macos-x64.tar.gz", 12792627, "https://example.invalid/macos-x64.tar.gz"),
                asset("llama-b13026-bin-ubuntu-cuda-12.8-x64.tar.gz", 229952716, "https://example.invalid/ubuntu-cuda-12.8.tar.gz"),
                asset("cudart-llama-b13026-bin-ubuntu-cuda-12.8-x64.tar.gz", 594332876, "https://example.invalid/cudart-ubuntu-12.8.tar.gz"),
                asset("llama-b13026-bin-ubuntu-cuda-13.5-arm64.tar.gz", 215000000, "https://example.invalid/ubuntu-cuda-13.5-arm64.tar.gz"),
                asset("cudart-llama-b13026-bin-ubuntu-cuda-13.5-arm64.tar.gz", 560000000, "https://example.invalid/cudart-ubuntu-cuda-13.5-arm64.tar.gz"),
                asset("llama-b13026-bin-linux-arm64-snapdragon.tar.gz", 27000000, "https://example.invalid/linux-arm64-snapdragon.tar.gz"),
                asset("llama-b13026-bin-ubuntu-vulkan-arm64.tar.gz", 31000000, "https://example.invalid/ubuntu-vulkan-arm64.tar.gz"),
                asset("llama-b13026-bin-ubuntu-arm64.tar.gz", 21000000, "https://example.invalid/ubuntu-arm64.tar.gz"),
                asset("llama-b13026-bin-ubuntu-vulkan-x64.tar.gz", 36595302, "https://example.invalid/ubuntu-vulkan.tar.gz"),
                asset("llama-b13026-bin-ubuntu-x64.tar.gz", 23802675, "https://example.invalid/ubuntu-x64.tar.gz"),
            ],
        }
    }

    #[test]
    fn test_parse_llama_version_output() {
        let out = "version: 1.1.1-dev (build 13019, commit 7f6ead10d)\nbuilt with Clang 22.1.8 for Windows x86_64";
        let (tag, num, comp) = parse_llama_version_output(out);
        assert_eq!(tag, "b13019");
        assert_eq!(num, 13019);
        assert_eq!(comp, "Clang 22.1.8 for Windows x86_64");
    }

    #[test]
    fn test_catalog_compatibility_windows_cuda_13_3() {
        let rel = mock_b13026_release();
        let specs = SystemSpecs {
            os: "windows".into(),
            arch: "amd64".into(),
            has_gpu: true,
            gpu_name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
            gpu_backend: "cuda".into(),
            gpu_driver: "610.47".into(),
            cuda_max_ver: "13.3".into(),
            ..Default::default()
        };
        let opts = build_variant_catalog(&rel, &specs);
        assert!(!opts.is_empty());
        assert_eq!(opts[0].id, "win-cuda-12.4-x64");
        assert!(opts[0].recommended && opts[0].compatible);
        assert_eq!(opts[0].assets.len(), 2);
        assert_eq!(opts[0].assets[0].role, "engine");
        assert_eq!(opts[0].assets[1].role, "cudart");
        let v135 = opts.iter().find(|o| o.id == "win-cuda-13.5-x64").unwrap();
        assert!(!v135.compatible);
    }

    #[test]
    fn test_catalog_macos_and_linux_cuda() {
        let rel = mock_b13026_release();
        let mac = build_variant_catalog(
            &rel,
            &SystemSpecs {
                os: "darwin".into(),
                arch: "arm64".into(),
                has_gpu: true,
                gpu_backend: "metal".into(),
                gpu_name: "Apple M3 Max".into(),
                ..Default::default()
            },
        );
        assert_eq!(mac[0].id, "macos-arm64");
        assert!(mac[0].recommended);

        let lin = build_variant_catalog(
            &rel,
            &SystemSpecs {
                os: "linux".into(),
                arch: "amd64".into(),
                has_gpu: true,
                gpu_backend: "cuda".into(),
                gpu_name: "RTX 4090".into(),
                cuda_max_ver: "13.0".into(),
                ..Default::default()
            },
        );
        assert_eq!(lin[0].id, "ubuntu-cuda-12.8-x64");
        assert!(lin[0].recommended && lin[0].assets.len() == 2);
    }

    #[test]
    fn test_dependency_doctor_detects_missing_and_healthy_cudart() {
        let dir = tempdir().unwrap();
        let bin = dir.path().join("llama-server.exe");
        fs::write(&bin, b"stub").unwrap();
        fs::write(dir.path().join("llama.dll"), b"stub").unwrap();
        fs::write(dir.path().join("ggml-cuda.dll"), b"stub").unwrap();
        let specs = SystemSpecs {
            os: "windows".into(),
            arch: "amd64".into(),
            has_gpu: true,
            gpu_backend: "cuda".into(),
            ..Default::default()
        };
        let fake_ver = |_: &str| "version: 1.1.1-dev (build 13019, commit 7f6ead10d)".to_string();
        let broken = inspect_directory(bin.to_str().unwrap(), &specs, fake_ver);
        assert!(broken.missing_cudart && !broken.healthy);

        fs::write(dir.path().join("cudart64_12.dll"), b"stub").unwrap();
        fs::write(dir.path().join("cublas64_12.dll"), b"stub").unwrap();
        fs::write(dir.path().join("cublasLt64_12.dll"), b"stub").unwrap();
        fs::write(dir.path().join("mtmd.dll"), b"stub").unwrap();
        let ok = inspect_directory(bin.to_str().unwrap(), &specs, fake_ver);
        assert!(!ok.missing_cudart && ok.healthy);
        assert_eq!(ok.installed_build, "b13019");
        assert_eq!(ok.active_backend, "cuda");
    }

    #[test]
    fn test_catalog_windows_and_linux_arm64_spark_and_snapdragon() {
        let rel = mock_b13026_release();
        let spark_win = build_variant_catalog(
            &rel,
            &SystemSpecs {
                os: "windows".into(),
                arch: "arm64".into(),
                has_gpu: true,
                unified_memory: true,
                cpu_name: "NVIDIA N1X ARM64".into(),
                gpu_name: "NVIDIA RTX Spark".into(),
                gpu_backend: "cuda".into(),
                cuda_max_ver: "13.5".into(),
                ..Default::default()
            },
        );
        assert_eq!(spark_win[0].id, "win-cuda-13.5-arm64");
        assert!(spark_win[0].recommended && spark_win[0].assets.len() == 2);

        let snap_win = build_variant_catalog(
            &rel,
            &SystemSpecs {
                os: "windows".into(),
                arch: "arm64".into(),
                has_gpu: true,
                unified_memory: true,
                cpu_name: "Snapdragon X2 Elite Oryon".into(),
                gpu_name: "Qualcomm Adreno X2 GPU".into(),
                gpu_backend: "opencl".into(),
                ..Default::default()
            },
        );
        assert_eq!(snap_win[0].id, "win-opencl-adreno-arm64");
        assert!(snap_win[0].recommended && snap_win[0].compatible);

        let dgx_spark = build_variant_catalog(
            &rel,
            &SystemSpecs {
                os: "linux".into(),
                arch: "arm64".into(),
                has_gpu: true,
                unified_memory: true,
                cpu_name: "NVIDIA Grace 20-Core".into(),
                gpu_name: "NVIDIA GB10".into(),
                gpu_backend: "cuda".into(),
                cuda_max_ver: "13.5".into(),
                ..Default::default()
            },
        );
        assert_eq!(dgx_spark[0].id, "ubuntu-cuda-13.5-arm64");
        assert!(dgx_spark[0].recommended && dgx_spark[0].assets.len() == 2);
    }

    #[test]
    fn test_installed_variant_inference_and_manifest() {
        let dir = tempdir().unwrap();
        let bin = dir.path().join("llama-server.exe");
        fs::write(&bin, b"stub").unwrap();
        fs::write(dir.path().join("ggml-cuda.dll"), b"stub").unwrap();
        fs::write(dir.path().join("cudart64_13.dll"), b"stub").unwrap();
        fs::write(dir.path().join("cublas64_13.dll"), b"stub").unwrap();
        let specs = SystemSpecs {
            os: "windows".into(),
            arch: "amd64".into(),
            has_gpu: true,
            gpu_backend: "cuda".into(),
            cuda_max_ver: "13.5".into(),
            ..Default::default()
        };
        let fake_ver = |_: &str| "version: 1.1.1-dev (build 13034, commit abc)".to_string();
        let doc = inspect_directory(bin.to_str().unwrap(), &specs, fake_ver);
        assert_eq!(doc.installed_variant, "win-cuda-13.5-x64");
        assert!(doc.healthy);
        assert!(variant_matches_installed("win-cuda-13.5-x64", &doc.installed_variant));

        write_engine_manifest(dir.path().to_str().unwrap(), "win-cuda-12.4-x64", "b13034");
        let doc2 = inspect_directory(bin.to_str().unwrap(), &specs, fake_ver);
        assert_eq!(doc2.installed_variant, "win-cuda-12.4-x64");
    }

    #[test]
    fn test_parse_help_capabilities() {
        let help = "
  --fit [on|off]
  --fit-target MiB
  -ncmoe, --n-cpu-moe N
  --moe-cache-mib N
  --load-mode MODE
  --lazy-mode MODE
  --spec-draft-model FNAME
  --spec-type TYPE
  --kv-unified
  --prio N
  --op-offload
  --repack
";
        let caps = parse_help_capabilities(help);
        assert!(caps.probed);
        assert!(caps.supports_fit && caps.supports_fit_target);
        assert!(caps.supports_ncmoe && caps.supports_moe_cache);
        assert!(caps.supports_load_mode && caps.supports_lazy_mode);
        assert!(caps.supports_spec_type && caps.supports_kv_unified);
        assert!(caps.supports_prio && caps.supports_op_offload && caps.supports_repack);

        let minimal = parse_help_capabilities("-ngl, --n-gpu-layers N\n--fit [on|off]");
        assert!(minimal.supports_fit);
        assert!(!minimal.supports_moe_cache);
        assert!(!minimal.supports_spec_type);
    }
}
