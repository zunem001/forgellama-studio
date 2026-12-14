//! Curated local GGUF / Safetensors video model packs and hardware fit evaluator.

use crate::platform::{round1, round2, SystemSpecs};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoPackFile {
    pub role: String,
    pub repo_id: String,
    pub repo_path: String,
    pub save_rel_path: String,
    pub size_bytes: u64,
    pub required: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoPack {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub license: String,
    pub family: String,
    pub badge: String,
    pub recommended: bool,
    pub supports_t2v: bool,
    pub supports_i2v: bool,
    pub supports_end_frame: bool,
    pub supports_audio: bool,
    pub audio_optional: bool,
    pub sampling_method: String,
    pub steps: u32,
    pub cfg_scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sigmas: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_shift: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rng: Option<String>,
    pub size_multiple: u32,
    pub frame_step: u32,
    pub frame_offset: u32,
    pub default_fps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_fps: Option<u32>,
    pub default_frames: u32,
    pub default_width: u32,
    pub default_height: u32,
    #[serde(rename = "minVramGB")]
    pub min_vram_gb: f64,
    #[serde(rename = "minRamGB")]
    pub min_ram_gb: f64,
    pub files: Vec<VideoPackFile>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoPackFileStatus {
    pub role: String,
    pub repo_id: String,
    pub repo_path: String,
    pub save_rel_path: String,
    pub size_bytes: u64,
    #[serde(rename = "sizeGB")]
    pub size_gb: f64,
    pub installed: bool,
    pub active: bool,
    pub required: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoPackStatus {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub license: String,
    pub family: String,
    pub badge: String,
    pub recommended: bool,
    pub is_best_pick: bool,
    pub installed: bool,
    pub downloading: bool,
    #[serde(rename = "totalSizeGB")]
    pub total_size_gb: f64,
    #[serde(rename = "missingSizeGB")]
    pub missing_size_gb: f64,
    #[serde(rename = "sharedSavedGB")]
    pub shared_saved_gb: f64,
    pub fit: String,
    pub fit_label: String,
    pub fit_note: String,
    pub supports_t2v: bool,
    pub supports_i2v: bool,
    pub supports_end_frame: bool,
    pub supports_audio: bool,
    pub audio_optional: bool,
    pub sampling_method: String,
    pub steps: u32,
    pub cfg_scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sigmas: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_shift: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rng: Option<String>,
    pub size_multiple: u32,
    pub frame_step: u32,
    pub frame_offset: u32,
    pub default_fps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_fps: Option<u32>,
    pub default_frames: u32,
    pub default_width: u32,
    pub default_height: u32,
    #[serde(rename = "minVramGB")]
    pub min_vram_gb: f64,
    #[serde(rename = "minRamGB")]
    pub min_ram_gb: f64,
    pub files: Vec<VideoPackFileStatus>,
}

#[derive(Debug, Clone)]
pub struct ResolvedPackPaths {
    pub pack: VideoPack,
    pub diffusion_model: String,
    pub vae: String,
    pub audio_vae: Option<String>,
    pub t5xxl: Option<String>,
    pub llm: Option<String>,
    pub embeddings_connectors: Option<String>,
}

pub fn video_models_root(model_dir: &str) -> PathBuf {
    Path::new(model_dir).join("video-models")
}

pub fn pack_file_abs_path(model_dir: &str, save_rel_path: &str) -> PathBuf {
    video_models_root(model_dir).join(save_rel_path)
}

pub fn curated_packs() -> Vec<VideoPack> {
    vec![
        VideoPack {
            id: "fastwan22-5b".into(),
            name: "FastWan 2.2 Turbo 5B".into(),
            tagline: "3-Step Ultra-Fast · Text & Image to Video".into(),
            description: "Distilled 3-step Wan 2.2 5B model in GGUF Q6_K. Ideal balance of crisp motion, fast local renders, and 8 GB GPU + 16 GB RAM compatibility.".into(),
            license: "Apache 2.0".into(),
            family: "wan22".into(),
            badge: "3-Step Turbo".into(),
            recommended: true,
            supports_t2v: true,
            supports_i2v: true,
            supports_end_frame: false,
            supports_audio: false,
            audio_optional: false,
            sampling_method: "lcm".into(),
            steps: 3,
            cfg_scale: 1.0,
            sigmas: Some("1,0.757,0.522,0".into()),
            flow_shift: None,
            rng: None,
            size_multiple: 32,
            frame_step: 4,
            frame_offset: 1,
            default_fps: 16,
            fixed_fps: None,
            default_frames: 49,
            default_width: 832,
            default_height: 480,
            min_vram_gb: 6.0,
            min_ram_gb: 16.0,
            files: vec![
                VideoPackFile {
                    role: "diffusion_model".into(),
                    repo_id: "Green-Sky/FastWan2.2-TI2V-5B-FullAttn-GGUF".into(),
                    repo_path: "FastWan2.2-TI2V-5B-q6_k.gguf".into(),
                    save_rel_path: "fastwan22-5b/FastWan2.2-TI2V-5B-q6_k.gguf".into(),
                    size_bytes: 4_210_247_200,
                    required: true,
                },
                VideoPackFile {
                    role: "vae".into(),
                    repo_id: "Comfy-Org/Wan_2.2_ComfyUI_Repackaged".into(),
                    repo_path: "split_files/vae/wan2.2_vae.safetensors".into(),
                    save_rel_path: "shared/wan2.2_vae.safetensors".into(),
                    size_bytes: 1_409_400_960,
                    required: true,
                },
                VideoPackFile {
                    role: "t5xxl".into(),
                    repo_id: "city96/umt5-xxl-encoder-gguf".into(),
                    repo_path: "umt5-xxl-encoder-Q5_K_M.gguf".into(),
                    save_rel_path: "shared/umt5-xxl-encoder-Q5_K_M.gguf".into(),
                    size_bytes: 4_145_878_880,
                    required: true,
                },
            ],
        },
        VideoPack {
            id: "wan21-vace-1.3b".into(),
            name: "Wan 2.1 VACE 1.3B · Ultra-Light".into(),
            tagline: "Lightweight 4 GB+ VRAM · Text & Image to Video".into(),
            description: "Compact 1.3B GGUF video transformer designed for modest GPUs and laptops. Great for quick drafts and low-VRAM testing.".into(),
            license: "Apache 2.0".into(),
            family: "wan21".into(),
            badge: "4 GB+ Friendly".into(),
            recommended: false,
            supports_t2v: true,
            supports_i2v: true,
            supports_end_frame: false,
            supports_audio: false,
            audio_optional: false,
            sampling_method: "euler".into(),
            steps: 20,
            cfg_scale: 6.0,
            sigmas: None,
            flow_shift: Some(3.0),
            rng: None,
            size_multiple: 16,
            frame_step: 4,
            frame_offset: 1,
            default_fps: 16,
            fixed_fps: None,
            default_frames: 33,
            default_width: 832,
            default_height: 480,
            min_vram_gb: 4.0,
            min_ram_gb: 12.0,
            files: vec![
                VideoPackFile {
                    role: "diffusion_model".into(),
                    repo_id: "calcuis/wan-1.3b-gguf".into(),
                    repo_path: "wan2.1-v2-vace-1.3b-q5_0.gguf".into(),
                    save_rel_path: "wan21-vace-1.3b/wan2.1-v2-vace-1.3b-q5_0.gguf".into(),
                    size_bytes: 1_613_209_376,
                    required: true,
                },
                VideoPackFile {
                    role: "vae".into(),
                    repo_id: "Comfy-Org/Wan_2.1_ComfyUI_repackaged".into(),
                    repo_path: "split_files/vae/wan_2.1_vae.safetensors".into(),
                    save_rel_path: "shared/wan_2.1_vae.safetensors".into(),
                    size_bytes: 253_815_318,
                    required: true,
                },
                VideoPackFile {
                    role: "t5xxl".into(),
                    repo_id: "city96/umt5-xxl-encoder-gguf".into(),
                    repo_path: "umt5-xxl-encoder-Q5_K_M.gguf".into(),
                    save_rel_path: "shared/umt5-xxl-encoder-Q5_K_M.gguf".into(),
                    size_bytes: 4_145_878_880,
                    required: true,
                },
            ],
        },
        VideoPack {
            id: "wan22-ti2v-5b".into(),
            name: "Wan 2.2 Cinema 5B".into(),
            tagline: "High-Detail 20-Step · Text & Image to Video".into(),
            description: "Full 20-step Wan 2.2 TI2V 5B in Q5_K_M for higher visual coherence and camera physics than Turbo; shares the Wan 2.2 VAE & UMT5 encoder.".into(),
            license: "Apache 2.0".into(),
            family: "wan22".into(),
            badge: "Balanced Quality".into(),
            recommended: false,
            supports_t2v: true,
            supports_i2v: true,
            supports_end_frame: false,
            supports_audio: false,
            audio_optional: false,
            sampling_method: "euler".into(),
            steps: 20,
            cfg_scale: 5.0,
            sigmas: None,
            flow_shift: Some(5.0),
            rng: None,
            size_multiple: 32,
            frame_step: 4,
            frame_offset: 1,
            default_fps: 16,
            fixed_fps: None,
            default_frames: 49,
            default_width: 832,
            default_height: 480,
            min_vram_gb: 6.0,
            min_ram_gb: 16.0,
            files: vec![
                VideoPackFile {
                    role: "diffusion_model".into(),
                    repo_id: "QuantStack/Wan2.2-TI2V-5B-GGUF".into(),
                    repo_path: "Wan2.2-TI2V-5B-Q5_K_M.gguf".into(),
                    save_rel_path: "wan22-ti2v-5b/Wan2.2-TI2V-5B-Q5_K_M.gguf".into(),
                    size_bytes: 3_810_603_360,
                    required: true,
                },
                VideoPackFile {
                    role: "vae".into(),
                    repo_id: "Comfy-Org/Wan_2.2_ComfyUI_Repackaged".into(),
                    repo_path: "split_files/vae/wan2.2_vae.safetensors".into(),
                    save_rel_path: "shared/wan2.2_vae.safetensors".into(),
                    size_bytes: 1_409_400_960,
                    required: true,
                },
                VideoPackFile {
                    role: "t5xxl".into(),
                    repo_id: "city96/umt5-xxl-encoder-gguf".into(),
                    repo_path: "umt5-xxl-encoder-Q5_K_M.gguf".into(),
                    save_rel_path: "shared/umt5-xxl-encoder-Q5_K_M.gguf".into(),
                    size_bytes: 4_145_878_880,
                    required: true,
                },
            ],
        },
        VideoPack {
            id: "ltx23-distilled".into(),
            name: "LTX-2.3 Distilled 22B · Video + Audio".into(),
            tagline: "8-Step Joint Audio + Video · First/Last Frame".into(),
            description: "Lightricks LTX-2.3 distilled 22B GGUF with synchronized sound generation, start/end keyframe interpolation, and Gemma 3 12B text conditioning.".into(),
            license: "LTX Community".into(),
            family: "ltx23".into(),
            badge: "Video + Audio".into(),
            recommended: false,
            supports_t2v: true,
            supports_i2v: true,
            supports_end_frame: true,
            supports_audio: true,
            audio_optional: true,
            sampling_method: "euler".into(),
            steps: 8,
            cfg_scale: 1.0,
            sigmas: None,
            flow_shift: None,
            rng: None,
            size_multiple: 32,
            frame_step: 8,
            frame_offset: 1,
            default_fps: 24,
            fixed_fps: None,
            default_frames: 73,
            default_width: 768,
            default_height: 512,
            min_vram_gb: 8.0,
            min_ram_gb: 24.0,
            files: vec![
                VideoPackFile {
                    role: "diffusion_model".into(),
                    repo_id: "unsloth/LTX-2.3-GGUF".into(),
                    repo_path: "distilled-1.1/ltx-2.3-22b-distilled-1.1-Q4_K_M.gguf".into(),
                    save_rel_path: "ltx23-distilled/ltx-2.3-22b-distilled-1.1-Q4_K_M.gguf".into(),
                    size_bytes: 14_194_441_248,
                    required: true,
                },
                VideoPackFile {
                    role: "llm".into(),
                    repo_id: "unsloth/gemma-3-12b-it-GGUF".into(),
                    repo_path: "gemma-3-12b-it-Q4_K_M.gguf".into(),
                    save_rel_path: "shared/gemma-3-12b-it-Q4_K_M.gguf".into(),
                    size_bytes: 7_300_778_336,
                    required: true,
                },
                VideoPackFile {
                    role: "embeddings_connectors".into(),
                    repo_id: "unsloth/LTX-2.3-GGUF".into(),
                    repo_path: "text_encoders/ltx-2.3-22b-distilled_embeddings_connectors.safetensors".into(),
                    save_rel_path: "ltx23-distilled/ltx-2.3-22b-distilled_embeddings_connectors.safetensors".into(),
                    size_bytes: 2_312_144_712,
                    required: true,
                },
                VideoPackFile {
                    role: "vae".into(),
                    repo_id: "unsloth/LTX-2.3-GGUF".into(),
                    repo_path: "vae/ltx-2.3-22b-distilled_video_vae.safetensors".into(),
                    save_rel_path: "ltx23-distilled/ltx-2.3-22b-distilled_video_vae.safetensors".into(),
                    size_bytes: 1_452_256_522,
                    required: true,
                },
                VideoPackFile {
                    role: "audio_vae".into(),
                    repo_id: "unsloth/LTX-2.3-GGUF".into(),
                    repo_path: "vae/ltx-2.3-22b-distilled_audio_vae.safetensors".into(),
                    save_rel_path: "ltx23-distilled/ltx-2.3-22b-distilled_audio_vae.safetensors".into(),
                    size_bytes: 364_853_140,
                    required: false,
                },
            ],
        },
        VideoPack {
            id: "minimax-h3".into(),
            name: "MiniMax-H3 FL2VA · Cinema + Stereo Audio".into(),
            tagline: "Omni-Modal Cinema + Music/SFX · First/Last Frame".into(),
            description: "Flagship MiniMax-H3 joint stereo-audio + video transformer (pruned GGUF Q4_K_M) paired with the compact 4B P-H3 encoder for local CPU-offload renders.".into(),
            license: "MiniMax-H3".into(),
            family: "minimax_h3".into(),
            badge: "Flagship Audio+Video".into(),
            recommended: false,
            supports_t2v: true,
            supports_i2v: true,
            supports_end_frame: true,
            supports_audio: true,
            audio_optional: true,
            sampling_method: "euler".into(),
            steps: 20,
            cfg_scale: 1.0,
            sigmas: None,
            flow_shift: None,
            rng: Some("cpu".into()),
            size_multiple: 32,
            frame_step: 17,
            frame_offset: 5,
            default_fps: 24,
            fixed_fps: Some(24),
            default_frames: 56,
            default_width: 864,
            default_height: 480,
            min_vram_gb: 8.0,
            min_ram_gb: 28.0,
            files: vec![
                VideoPackFile {
                    role: "diffusion_model".into(),
                    repo_id: "leejet/MiniMax-H3-GGUF".into(),
                    repo_path: "minimax_h3_fl2va_pruned-Q4_K_M.gguf".into(),
                    save_rel_path: "minimax-h3/minimax_h3_fl2va_pruned-Q4_K_M.gguf".into(),
                    size_bytes: 11_420_663_904,
                    required: true,
                },
                VideoPackFile {
                    role: "llm".into(),
                    repo_id: "PrunaAI/P-H3-Image-Comfy".into(),
                    repo_path: "text_encoders/p-h3-image_text_encoder_int8_convrot.safetensors".into(),
                    save_rel_path: "minimax-h3/p-h3-image_text_encoder_int8_convrot.safetensors".into(),
                    size_bytes: 5_120_870_504,
                    required: true,
                },
                VideoPackFile {
                    role: "vae".into(),
                    repo_id: "Comfy-Org/MiniMax-H3".into(),
                    repo_path: "vae/minimax_h3_video_vae_int8_convrot.safetensors".into(),
                    save_rel_path: "minimax-h3/minimax_h3_video_vae_int8_convrot.safetensors".into(),
                    size_bytes: 2_811_065_184,
                    required: true,
                },
                VideoPackFile {
                    role: "audio_vae".into(),
                    repo_id: "Comfy-Org/MiniMax-H3".into(),
                    repo_path: "vae/minimax_h3_audio_vae_fp32.safetensors".into(),
                    save_rel_path: "minimax-h3/minimax_h3_audio_vae_fp32.safetensors".into(),
                    size_bytes: 605_254_808,
                    required: false,
                },
            ],
        },
    ]
}

pub fn find_pack(pack_id: &str) -> Option<VideoPack> {
    curated_packs().into_iter().find(|p| p.id == pack_id)
}

pub fn snap_dimension(val: u32, multiple: u32) -> u32 {
    let m = multiple.max(8);
    let rounded = ((val + m / 2) / m) * m;
    rounded.max(m * 4)
}

pub fn snap_frames(requested: u32, pack: &VideoPack) -> u32 {
    let step = pack.frame_step.max(1);
    let off = pack.frame_offset;
    let clamped = requested.max(off + step);
    let k = ((clamped.saturating_sub(off)) + step / 2) / step;
    (off + k * step).max(off + step)
}

pub fn resolve_dimensions(aspect: &str, quality: &str, pack: &VideoPack, _specs: &SystemSpecs) -> (u32, u32) {
    let hd = quality.eq_ignore_ascii_case("hd") || quality.eq_ignore_ascii_case("720p");
    let (raw_w, raw_h) = match (aspect, hd) {
        ("9:16", true) => (720, 1280),
        ("9:16", false) => (480, 832),
        ("1:1", true) => (768, 768),
        ("1:1", false) => (512, 512),
        (_, true) => (1280, 720),
        (_, false) => (pack.default_width, pack.default_height),
    };
    (
        snap_dimension(raw_w, pack.size_multiple),
        snap_dimension(raw_h, pack.size_multiple),
    )
}

pub fn is_pack_file_complete(path: &Path, expected_size: u64) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !path.is_file() || meta.len() <= 1024 {
        return false;
    }
    expected_size == 0 || meta.len() == expected_size
}

pub fn resolve_pack_paths(model_dir: &str, pack_id: &str) -> Result<ResolvedPackPaths, String> {
    let Some(pack) = find_pack(pack_id) else {
        return Err(format!("Unknown video model pack: {pack_id}"));
    };
    let mut diffusion_model = String::new();
    let mut vae = String::new();
    let mut audio_vae = None;
    let mut t5xxl = None;
    let mut llm = None;
    let mut embeddings_connectors = None;

    for f in &pack.files {
        let p = pack_file_abs_path(model_dir, &f.save_rel_path);
        let p_str = p.to_string_lossy().into_owned();
        if !is_pack_file_complete(&p, f.size_bytes) {
            if f.required {
                if p.is_file() {
                    let cur = p.metadata().map(|m| m.len()).unwrap_or(0);
                    return Err(format!(
                        "Incomplete/truncated model file '{}' ({} bytes, expected {}). Open Video Models and click Download Pack on '{}' to repair it.",
                        f.repo_path, cur, f.size_bytes, pack.name
                    ));
                }
                return Err(format!(
                    "Missing required model component '{}'. Download '{}' in Video Models first.",
                    f.repo_path, pack.name
                ));
            }
            continue;
        }
        match f.role.as_str() {
            "diffusion_model" => diffusion_model = p_str,
            "vae" => vae = p_str,
            "audio_vae" => audio_vae = Some(p_str),
            "t5xxl" => t5xxl = Some(p_str),
            "llm" => llm = Some(p_str),
            "embeddings_connectors" => embeddings_connectors = Some(p_str),
            _ => {}
        }
    }
    if diffusion_model.is_empty() || vae.is_empty() {
        return Err(format!("Pack '{}' is incomplete on disk.", pack.name));
    }
    Ok(ResolvedPackPaths {
        pack,
        diffusion_model,
        vae,
        audio_vae,
        t5xxl,
        llm,
        embeddings_connectors,
    })
}

fn evaluate_pack_fit(pack: &VideoPack, specs: &SystemSpecs) -> (&'static str, String, String, i32) {
    let vram_gb = if specs.has_gpu && specs.vram_total_mib > 0 {
        specs.vram_total_mib as f64 / 1024.0
    } else {
        0.0
    };
    let ram_gb = if specs.ram_total_gb > 0.0 {
        specs.ram_total_gb
    } else {
        16.0
    };

    if specs.unified_memory && specs.has_gpu {
        if vram_gb >= pack.min_vram_gb + 6.0 {
            let bonus = if pack.steps <= 8 { 120 } else { 100 };
            return (
                "fast",
                "⚡ Unified Fast Fit".into(),
                format!("Fits cleanly inside {:.0} GB Unified GPU Memory", vram_gb),
                bonus,
            );
        }
        if vram_gb >= pack.min_vram_gb {
            return (
                "offload",
                "◐ Unified Tight Fit".into(),
                "Fits unified memory — keep resolution at 480p".into(),
                60,
            );
        }
        return (
            "heavy",
            "⚠ Low Unified Memory".into(),
            format!("Needs ~{:.0} GB unified memory", pack.min_vram_gb),
            -200,
        );
    }

    if specs.has_gpu && vram_gb > 0.0 {
        let fast_fit = (vram_gb >= 12.0 && pack.min_vram_gb <= 6.0 && ram_gb >= pack.min_ram_gb)
            || (vram_gb >= pack.min_vram_gb && ram_gb >= pack.min_ram_gb && pack.steps <= 8 && pack.id == "fastwan22-5b");
        if fast_fit {
            return (
                "fast",
                "⚡ Fast Fit".into(),
                format!(
                    "{}-step Turbo + tiled VAE fits {:.0} GB GPU + {:.0} GB RAM",
                    pack.steps, vram_gb, ram_gb
                ),
                140,
            );
        }
        if vram_gb >= pack.min_vram_gb && ram_gb >= pack.min_ram_gb {
            return (
                "offload",
                "◐ Offload Fit".into(),
                format!(
                    "Runs smoothly with --offload-to-cpu ({:.0} GB VRAM + {:.0} GB RAM)",
                    vram_gb, ram_gb
                ),
                90,
            );
        }
        if vram_gb >= 4.0 && ram_gb >= (pack.min_ram_gb * 0.8) {
            return (
                "heavy",
                "⚠ Heavy RAM Spill".into(),
                format!(
                    "Recommended {:.0} GB VRAM / {:.0} GB RAM; use 480p Low-VRAM mode",
                    pack.min_vram_gb, pack.min_ram_gb
                ),
                20,
            );
        }
    }

    (
        "heavy",
        "⚠ CPU / Tight Memory".into(),
        format!(
            "Needs GPU ({:.0} GB+ VRAM) & {:.0} GB RAM for reasonable speed",
            pack.min_vram_gb, pack.min_ram_gb
        ),
        -100,
    )
}

pub fn evaluate_packs<F>(
    model_dir: &str,
    specs: &SystemSpecs,
    is_part_active: F,
) -> Vec<VideoPackStatus>
where
    F: Fn(&str) -> bool,
{
    let packs = curated_packs();
    let mut results: Vec<(i32, VideoPackStatus)> = Vec::with_capacity(packs.len());

    // Track already-installed shared files for storage savings badge
    let mut seen_installed_paths: HashSet<String> = HashSet::new();
    for p in &packs {
        for f in &p.files {
            let abs = pack_file_abs_path(model_dir, &f.save_rel_path);
            if is_pack_file_complete(&abs, f.size_bytes) {
                seen_installed_paths.insert(f.save_rel_path.clone());
            }
        }
    }

    for p in packs {
        let mut total_bytes: u64 = 0;
        let mut missing_bytes: u64 = 0;
        let mut shared_saved_bytes: u64 = 0;
        let mut all_required_installed = true;
        let mut any_downloading = false;
        let mut file_statuses = Vec::with_capacity(p.files.len());

        for f in &p.files {
            total_bytes += f.size_bytes;
            let abs = pack_file_abs_path(model_dir, &f.save_rel_path);
            let installed = is_pack_file_complete(&abs, f.size_bytes);
            let abs_s = abs.to_string_lossy();
            let active = is_part_active(&abs_s);
            if active {
                any_downloading = true;
            }
            if !installed {
                missing_bytes += f.size_bytes;
                if f.required {
                    all_required_installed = false;
                }
            } else if f.save_rel_path.starts_with("shared/") && seen_installed_paths.contains(&f.save_rel_path) {
                shared_saved_bytes += f.size_bytes;
            }
            file_statuses.push(VideoPackFileStatus {
                role: f.role.clone(),
                repo_id: f.repo_id.clone(),
                repo_path: f.repo_path.clone(),
                save_rel_path: f.save_rel_path.clone(),
                size_bytes: f.size_bytes,
                size_gb: round2(f.size_bytes as f64 / 1_073_741_824.0),
                installed,
                active,
                required: f.required,
            });
        }

        let (fit, fit_label, fit_note, mut score) = evaluate_pack_fit(&p, specs);
        if all_required_installed {
            score += 40;
        }
        if p.recommended {
            score += 20;
        }

        results.push((
            score,
            VideoPackStatus {
                id: p.id,
                name: p.name,
                tagline: p.tagline,
                description: p.description,
                license: p.license,
                family: p.family,
                badge: p.badge,
                recommended: p.recommended,
                is_best_pick: false,
                installed: all_required_installed,
                downloading: any_downloading,
                total_size_gb: round1(total_bytes as f64 / 1_073_741_824.0),
                missing_size_gb: round1(missing_bytes as f64 / 1_073_741_824.0),
                shared_saved_gb: round1(shared_saved_bytes as f64 / 1_073_741_824.0),
                fit: fit.to_string(),
                fit_label,
                fit_note,
                supports_t2v: p.supports_t2v,
                supports_i2v: p.supports_i2v,
                supports_end_frame: p.supports_end_frame,
                supports_audio: p.supports_audio,
                audio_optional: p.audio_optional,
                sampling_method: p.sampling_method,
                steps: p.steps,
                cfg_scale: p.cfg_scale,
                sigmas: p.sigmas,
                flow_shift: p.flow_shift,
                rng: p.rng,
                size_multiple: p.size_multiple,
                frame_step: p.frame_step,
                frame_offset: p.frame_offset,
                default_fps: p.default_fps,
                fixed_fps: p.fixed_fps,
                default_frames: p.default_frames,
                default_width: p.default_width,
                default_height: p.default_height,
                min_vram_gb: p.min_vram_gb,
                min_ram_gb: p.min_ram_gb,
                files: file_statuses,
            },
        ));
    }

    if let Some((best_idx, _)) = results
        .iter()
        .enumerate()
        .max_by_key(|(_, (score, _))| *score)
    {
        results[best_idx].1.is_best_pick = true;
    }

    results.into_iter().map(|(_, st)| st).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snap_dimensions_and_frames() {
        let fastwan = find_pack("fastwan22-5b").unwrap();
        assert_eq!(snap_dimension(480, 32), 480);
        assert_eq!(snap_dimension(700, 32), 704);
        assert_eq!(snap_frames(48, &fastwan), 49);
        assert_eq!(snap_frames(32, &fastwan), 33);

        let minimax = find_pack("minimax-h3").unwrap();
        assert_eq!(snap_frames(55, &minimax), 56);
    }

    #[test]
    fn test_evaluate_packs_8gb_rtx4060_picks_fastwan() {
        let td = tempfile::tempdir().unwrap();
        let specs = SystemSpecs {
            os: "windows".into(),
            arch: "amd64".into(),
            cpu_cores: 16,
            ram_total_gb: 31.3,
            gpu_name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
            gpu_backend: "cuda".into(),
            vram_total_mib: 8188,
            has_gpu: true,
            ..Default::default()
        };
        let evaluated = evaluate_packs(td.path().to_str().unwrap(), &specs, |_| false);
        assert_eq!(evaluated.len(), 5);
        let best = evaluated.iter().find(|p| p.is_best_pick).unwrap();
        assert_eq!(best.id, "fastwan22-5b");
        assert_eq!(best.fit, "fast");
        assert!(evaluated.iter().any(|p| p.id == "ltx23-distilled" && p.supports_audio));
        assert!(evaluated.iter().any(|p| p.id == "minimax-h3" && p.supports_end_frame));
    }

    #[test]
    fn test_is_pack_file_complete_rejects_truncated() {
        let td = tempfile::tempdir().unwrap();
        let fpath = td.path().join("vae.safetensors");
        std::fs::write(&fpath, vec![0u8; 2048]).unwrap();
        assert!(is_pack_file_complete(&fpath, 2048));
        assert!(!is_pack_file_complete(&fpath, 4096));
    }
}
