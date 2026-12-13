//! Hardware- and weight-aware launch flag optimizer for llama-server.

use crate::engine::EngineCapabilities;
use crate::models::{format_context_short, GGUFMeta};
use crate::platform::{round1, round2, SystemSpecs};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OptimizeRequest {
    pub model_file: String,
    #[serde(default)]
    pub model_size_gb: f64,
    #[serde(default)]
    pub meta: GGUFMeta,
    #[serde(default)]
    pub mmproj_file: String,
    #[serde(default)]
    pub mmproj_size_gb: f64,
    #[serde(default)]
    pub draft_file: String,
    #[serde(default)]
    pub draft_spec_type: String,
    #[serde(default)]
    pub draft_size_gb: f64,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub alias: String,
    #[serde(default = "default_profile")]
    pub profile: String,
    #[serde(default)]
    pub target_context: Option<u32>,
}

fn default_port() -> u16 {
    9931
}
fn default_profile() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptimizeResult {
    pub flags: String,
    pub strategy: String,
    pub headline: String,
    pub badges: Vec<String>,
    pub explanation: Vec<String>,
    pub context: u32,
    pub kv_type: String,
    #[serde(rename = "estimatedVramGB")]
    pub estimated_vram_gb: f64,
    #[serde(rename = "estimatedRamGB")]
    pub estimated_ram_gb: f64,
    pub draft_used: bool,
}

fn quote_path_if_needed(p: &str) -> String {
    let trimmed = p.trim().trim_matches('"');
    if trimmed.contains(' ') || trimmed.contains('\t') {
        format!("\"{trimmed}\"")
    } else if !trimmed.is_empty() {
        format!("\"{trimmed}\"")
    } else {
        String::new()
    }
}

fn kv_multiplier(kv: &str) -> f64 {
    match kv {
        "q4_0" | "q4_1" => 0.31,
        "q8_0" => 0.54,
        _ => 1.0,
    }
}

fn estimate_kv_gb(meta: &GGUFMeta, ctx: u32, kv: &str) -> f64 {
    let bpt = if meta.kv_bytes_per_token_f16 > 0 {
        meta.kv_bytes_per_token_f16
    } else {
        163_840
    };
    (ctx as f64 * bpt as f64 * kv_multiplier(kv)) / 1_073_741_824.0
}

pub fn optimal_threads(specs: &SystemSpecs) -> (usize, usize) {
    let logical = specs.cpu_cores.max(2);
    let arch = specs.arch.as_str();
    if arch == "arm64" {
        let decode_t = ((logical * 3) / 4).clamp(4, 12);
        let batch_t = logical.clamp(4, 16);
        (decode_t, batch_t)
    } else if logical >= 8 {
        let decode_t = (logical / 2).clamp(4, 8);
        let batch_t = logical.clamp(4, 16);
        (decode_t, batch_t)
    } else {
        (logical.clamp(2, 8), logical.clamp(2, 16))
    }
}

fn sampling_defaults_for_arch(arch: &str) -> (&'static str, &'static str, &'static str) {
    let low = arch.to_lowercase();
    if low.contains("qwen") {
        ("1.0", "0.95", "20")
    } else if low.contains("gemma") {
        ("1.0", "0.95", "64")
    } else {
        ("0.8", "0.95", "40")
    }
}

pub fn optimize_for_model(
    req: &OptimizeRequest,
    specs: &SystemSpecs,
    caps: &EngineCapabilities,
) -> OptimizeResult {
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
    let model_gb = req.model_size_gb.max(0.5);
    let mm_gb = if req.mmproj_file.trim().is_empty() {
        0.0
    } else {
        req.mmproj_size_gb.max(0.4)
    };
    let (decode_t, batch_t) = optimal_threads(specs);
    let profile = req.profile.trim().to_lowercase();

    // Target context resolution
    let raw_ctx = if let Some(explicit) = req.target_context.filter(|&c| c >= 1024) {
        explicit
    } else {
        match profile.as_str() {
            "safe" => 8_192,
            "speed" => 16_384,
            "balanced" => 32_768,
            "context" => 65_536,
            "maxctx" => req.meta.max_context.max(131_072),
            "unified" => 32_768,
            _ => {
                // Auto picks 32K when memory comfortably supports it, else 16K
                let est_kv32 = estimate_kv_gb(&req.meta, 32_768, "q4_0");
                if (specs.unified_memory && vram_gb >= model_gb + mm_gb + est_kv32 + 2.0)
                    || (!specs.unified_memory
                        && (vram_gb >= model_gb + mm_gb + est_kv32 + 1.5
                            || (vram_gb > 0.0 && ram_gb >= 24.0)))
                {
                    32_768
                } else {
                    16_384
                }
            }
        }
    };
    let ctx = if req.meta.max_context > 0 {
        raw_ctx.min(req.meta.max_context).max(2048.min(req.meta.max_context))
    } else {
        raw_ctx
    };

    let kv_q8_gb = estimate_kv_gb(&req.meta, ctx, "q8_0");
    let kv_q4_gb = estimate_kv_gb(&req.meta, ctx, "q4_0");

    let mut tokens: Vec<String> = Vec::new();
    tokens.push(format!("-m {}", quote_path_if_needed(&req.model_file)));
    if !req.mmproj_file.trim().is_empty() {
        tokens.push(format!("--mmproj {}", quote_path_if_needed(&req.mmproj_file)));
    }
    let port = if req.port == 0 { 9931 } else { req.port };
    tokens.push(format!("--port {port} --host 127.0.0.1"));
    if !req.alias.trim().is_empty() {
        tokens.push(format!("--alias {}", req.alias.trim()));
    }
    tokens.push("--jinja --parallel 1".to_string());

    let strategy: &str;
    let headline: String;
    let kv_type: &str;
    let mut badges: Vec<String> = Vec::new();
    let mut explanation: Vec<String> = Vec::new();
    let mut est_vram: f64;
    let est_ram: f64;

    let want_unified = (specs.unified_memory || profile == "unified") && specs.has_gpu;
    let is_moe = req.meta.expert_count >= 4;

    if want_unified {
        strategy = "unified";
        kv_type = if ctx >= 65_536 || (model_gb + mm_gb + kv_q8_gb + 2.0 > vram_gb && vram_gb > 0.0)
        {
            "q4_0"
        } else {
            "q8_0"
        };
        let kv_gb = if kv_type == "q4_0" { kv_q4_gb } else { kv_q8_gb };
        tokens.push("-ngl 99".into());
        if caps.supports_fit && profile == "safe" {
            tokens.push("--fit on".into());
        }
        tokens.push(format!(
            "-fa on -c {ctx} -ctk {kv_type} -ctv {kv_type} -b 2048 -ub 2048"
        ));
        if caps.supports_load_mode {
            tokens.push("--load-mode mmap".into());
        }
        if caps.supports_kv_unified {
            tokens.push("--kv-unified".into());
        }
        tokens.push(format!("-t {decode_t} -tb {batch_t}"));
        headline = format!(
            "Unified GPU Resident · {} ctx · {} KV",
            format_context_short(ctx),
            kv_type
        );
        badges.push("Unified GPU 100%".into());
        badges.push("Flash Attn".into());
        badges.push(format!("{} KV", kv_type.to_uppercase()));
        explanation.push(format!(
            "Offloaded all layers (-ngl 99) directly into shared unified memory with Flash Attention and 2048/2048 batching."
        ));
        est_vram = round1(model_gb + mm_gb + kv_gb + 0.6);
        est_ram = est_vram;
    } else if specs.has_gpu
        && vram_gb > 0.0
        && profile != "safe"
        && (model_gb + mm_gb + kv_q4_gb + 1.1 <= vram_gb)
    {
        strategy = "full-gpu";
        let fits_q8 = model_gb + mm_gb + kv_q8_gb + 1.1 <= vram_gb;
        kv_type = if fits_q8 && ctx <= 65_536 && profile != "maxctx" {
            "q8_0"
        } else {
            "q4_0"
        };
        let kv_gb = if kv_type == "q8_0" { kv_q8_gb } else { kv_q4_gb };
        let headroom = vram_gb - (model_gb + mm_gb + kv_gb);
        let ub = if headroom < 1.5 { 1024 } else { 2048 };

        tokens.push("-ngl 99".into());
        if caps.supports_fit {
            tokens.push("-fit off".into());
        }
        tokens.push(format!(
            "-fa on -c {ctx} -ctk {kv_type} -ctv {kv_type} -b 2048 -ub {ub} --cache-ram 0"
        ));
        if caps.supports_kv_unified {
            tokens.push("--kv-unified".into());
        }
        if caps.supports_prio {
            tokens.push("--prio 1".into());
        }
        tokens.push(format!("-t {decode_t} -tb {batch_t}"));

        headline = format!(
            "100% GPU Resident · {} ctx · {} KV",
            format_context_short(ctx),
            kv_type
        );
        badges.push("100% VRAM".into());
        badges.push("Flash Attn".into());
        badges.push(format!("{} KV", kv_type.to_uppercase()));
        badges.push(format!("ub {ub}"));
        explanation.push(format!(
            "Entire {:.1} GB model + KV cache fits inside {:.1} GB VRAM (-ngl 99) for maximum tok/s without PCIe/RAM spill.",
            model_gb + mm_gb,
            vram_gb
        ));
        est_vram = round1(model_gb + mm_gb + kv_gb + 0.6);
        est_ram = round1(0.8);
    } else if specs.has_gpu && vram_gb > 0.0 && is_moe {
        strategy = "moe-hybrid";
        kv_type = "q4_0";
        let block_count = req.meta.block_count.max(32);
        let overflow_gb = (model_gb + mm_gb + kv_q4_gb + 1.4 - vram_gb).max(0.2);
        let spill_frac = (overflow_gb / model_gb.max(1.0)).clamp(0.05, 1.0);
        let ncmoe = ((spill_frac * block_count as f64).ceil() as u32).clamp(1, block_count);

        if caps.supports_ncmoe {
            tokens.push("-ngl 99".into());
            if caps.supports_fit {
                tokens.push("-fit off".into());
            }
            tokens.push(format!("-ncmoe {ncmoe}"));
        } else if caps.supports_fit {
            tokens.push("--fit on".into());
        }

        let mut moe_cache_mib = 0u32;
        if caps.supports_moe_cache {
            let avail_for_cache_gb = (vram_gb - mm_gb - kv_q4_gb - 2.2).max(0.5);
            let raw_mib = avail_for_cache_gb * 1024.0 * 0.55;
            let rounded = ((raw_mib / 256.0).floor() as u32) * 256;
            moe_cache_mib = rounded.clamp(512, 4096);
            tokens.push(format!(
                "--moe-cache-mib {moe_cache_mib} --moe-cache-cpu-share 0.90"
            ));
        }

        if vram_gb <= 12.0 {
            let low_arch = req.meta.architecture.to_lowercase();
            if low_arch.contains("qwen") || low_arch.contains("gemma") {
                tokens.push(r#"-ot "per_layer_token_embd=CPU,token_embd.weight=CPU""#.into());
            } else {
                tokens.push(r#"-ot "token_embd.weight=CPU""#.into());
            }
        }

        tokens.push(format!(
            "-fa on -c {ctx} -ctk q4_0 -ctv q4_0 -b 2048 -ub 1024 --cache-ram 0"
        ));
        if caps.supports_load_mode {
            tokens.push("--load-mode mmap".into());
        }
        if caps.supports_lazy_mode {
            tokens.push("--lazy-mode on".into());
        }
        if caps.supports_kv_unified {
            tokens.push("--kv-unified".into());
        }
        tokens.push(format!("-t {decode_t} -tb {batch_t}"));
        if caps.supports_prio {
            tokens.push("--prio 1".into());
        }

        headline = format!(
            "MoE Hybrid Accelerator · -ncmoe {ncmoe}/{block_count} · {} ctx",
            format_context_short(ctx)
        );
        badges.push("MoE Attention on GPU".into());
        if moe_cache_mib > 0 {
            badges.push(format!("{} MiB Expert Cache", moe_cache_mib));
        }
        badges.push("Q4 KV".into());
        badges.push(format!("-t {decode_t} / -tb {batch_t}"));
        explanation.push(format!(
            "Pinned attention, routers & KV cache to GPU while streaming {} MoE layers via -ncmoe {ncmoe}.",
            req.meta.expert_count
        ));
        if moe_cache_mib > 0 {
            explanation.push(format!(
                "Enabled {moe_cache_mib} MiB GPU hot-expert cache (--moe-cache-mib) + 90% CPU fallback to boost sparse token throughput."
            ));
        }
        est_vram = round1((vram_gb - 0.7).max(2.0));
        est_ram = round1((overflow_gb + 1.0).max(2.0));
    } else if specs.has_gpu && vram_gb > 0.0 {
        strategy = "dense-hybrid";
        kv_type = "q4_0";
        if caps.supports_fit {
            tokens.push("--fit on".into());
        } else {
            tokens.push("-ngl auto".into());
        }
        if caps.supports_fit_target {
            tokens.push("--fit-target 512".into());
        }
        tokens.push(format!(
            "-fa on -c {ctx} -ctk q4_0 -ctv q4_0 -b 2048 -ub 512"
        ));
        if caps.supports_load_mode {
            tokens.push("--load-mode mmap".into());
        }
        if caps.supports_kv_unified {
            tokens.push("--kv-unified".into());
        }
        tokens.push(format!("-t {decode_t} -tb {batch_t}"));
        if caps.supports_prio {
            tokens.push("--prio 1".into());
        }

        headline = format!(
            "Auto-Fit GPU + RAM Hybrid · {} ctx · Q4 KV",
            format_context_short(ctx)
        );
        badges.push("Auto-Fit VRAM".into());
        badges.push("Q4 KV (-69% mem)".into());
        badges.push(format!("-t {decode_t} / -tb {batch_t}"));
        explanation.push(format!(
            "Dense {:.1} GB model exceeds {:.1} GB VRAM — enabled --fit on + q4_0 KV cache so maximum layers stay on GPU without CUDA OOM.",
            model_gb + mm_gb,
            vram_gb
        ));
        est_vram = round1((vram_gb - 0.6).max(2.0));
        est_ram = round1((model_gb + mm_gb + kv_q4_gb - est_vram + 1.2).max(2.0));
    } else {
        strategy = "cpu";
        kv_type = if ctx >= 32_768 { "q4_0" } else { "q8_0" };
        let kv_gb = if kv_type == "q4_0" { kv_q4_gb } else { kv_q8_gb };
        tokens.push(format!(
            "-ngl 0 -fa on -c {ctx} -ctk {kv_type} -ctv {kv_type} -b 1024 -ub 512 -t {decode_t} -tb {batch_t}"
        ));
        if caps.supports_prio {
            tokens.push("--prio 1".into());
        }
        headline = format!(
            "CPU AVX/NEON Tuned · {} ctx · -t {decode_t}",
            format_context_short(ctx)
        );
        badges.push(format!("-t {decode_t} Physical Threads"));
        badges.push(format!("{} KV", kv_type.to_uppercase()));
        explanation.push(format!(
            "Running on CPU with {decode_t} decode threads and {batch_t} prompt batch threads ({} KV).",
            kv_type
        ));
        est_vram = 0.0;
        est_ram = round1(model_gb + kv_gb + 1.2);
    }

    let mut draft_used = false;
    let draft_trim = req.draft_file.trim();
    if !draft_trim.is_empty()
        && caps.supports_spec_type
        && (specs.unified_memory || vram_gb >= req.draft_size_gb + 2.0)
    {
        let stype = if req.draft_spec_type.trim().is_empty() {
            "draft-simple"
        } else {
            req.draft_spec_type.trim()
        };
        tokens.push(format!(
            "--spec-draft-model {} --spec-type {stype} --spec-draft-ngl 99",
            quote_path_if_needed(draft_trim)
        ));
        draft_used = true;
        badges.push(format!("Draft: {stype}"));
        explanation.push(format!(
            "Attached companion draft model ({draft_trim}) via {stype} speculative decoding."
        ));
        est_vram = round2(est_vram + req.draft_size_gb);
    }

    let (temp, top_p, top_k) = sampling_defaults_for_arch(&req.meta.architecture);
    tokens.push(format!(
        "--temp {temp} --top-p {top_p} --top-k {top_k} --min-p 0.0 --metrics"
    ));

    let flags = tokens
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    OptimizeResult {
        flags,
        strategy: strategy.to_string(),
        headline,
        badges,
        explanation,
        context: ctx,
        kv_type: kv_type.to_string(),
        estimated_vram_gb: est_vram,
        estimated_ram_gb: est_ram,
        draft_used,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rtx_4060_specs() -> SystemSpecs {
        SystemSpecs {
            os: "windows".into(),
            arch: "amd64".into(),
            cpu_name: "AMD Ryzen 7 8845HS".into(),
            cpu_cores: 16,
            ram_total_gb: 31.3,
            gpu_name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
            gpu_backend: "cuda".into(),
            vram_total_mib: 8188,
            has_gpu: true,
            unified_memory: false,
            ..Default::default()
        }
    }

    fn modern_caps() -> EngineCapabilities {
        EngineCapabilities {
            supports_fit: true,
            supports_fit_target: true,
            supports_ncmoe: true,
            supports_moe_cache: true,
            supports_load_mode: true,
            supports_lazy_mode: true,
            supports_spec_type: true,
            supports_kv_unified: true,
            supports_prio: true,
            supports_op_offload: true,
            supports_repack: true,
            probed: true,
        }
    }

    #[test]
    fn test_optimizer_dense_4b_fits_full_gpu_on_8gb() {
        let specs = rtx_4060_specs();
        let caps = modern_caps();
        let res = optimize_for_model(
            &OptimizeRequest {
                model_file: "Gemma-4-E4B-Q4_K_M.gguf".into(),
                model_size_gb: 3.6,
                meta: GGUFMeta {
                    architecture: "gemma4".into(),
                    max_context: 131_072,
                    block_count: 34,
                    kv_bytes_per_token_f16: 65_536,
                    ..Default::default()
                },
                port: 9931,
                alias: "gemma".into(),
                profile: "auto".into(),
                ..Default::default()
            },
            &specs,
            &caps,
        );
        assert_eq!(res.strategy, "full-gpu");
        assert!(res.flags.contains("-ngl 99"));
        assert!(res.flags.contains("-fa on"));
        assert!(res.flags.contains("-ctk q8_0"));
        assert!(res.flags.contains("--kv-unified"));
        assert!(!res.flags.contains("-ncmoe"));
    }

    #[test]
    fn test_optimizer_moe_26b_uses_ncmoe_and_moe_cache_when_supported() {
        let specs = rtx_4060_specs();
        let caps = modern_caps();
        let res = optimize_for_model(
            &OptimizeRequest {
                model_file: "gemma-4-26B-A4B-it-UD-Q4_K_XL.gguf".into(),
                model_size_gb: 15.84,
                meta: GGUFMeta {
                    architecture: "gemma4moe".into(),
                    max_context: 262_144,
                    block_count: 42,
                    expert_count: 128,
                    kv_bytes_per_token_f16: 81_920,
                    ..Default::default()
                },
                port: 9931,
                alias: "gemma-moe".into(),
                profile: "auto".into(),
                ..Default::default()
            },
            &specs,
            &caps,
        );
        assert_eq!(res.strategy, "moe-hybrid");
        assert!(res.flags.contains("-ncmoe "));
        assert!(res.flags.contains("--moe-cache-mib "));
        assert!(res.flags.contains("--load-mode mmap"));
        assert!(res.flags.contains("-t 8 -tb 16"));
        assert!(res.flags.contains("-ot "));

        // Older binary without --moe-cache-mib must not receive unsupported flags
        let mut legacy = caps;
        legacy.supports_moe_cache = false;
        legacy.supports_load_mode = false;
        legacy.supports_lazy_mode = false;
        let res_leg = optimize_for_model(
            &OptimizeRequest {
                model_file: "gemma-4-26B-A4B-it-UD-Q4_K_XL.gguf".into(),
                model_size_gb: 15.84,
                meta: GGUFMeta {
                    architecture: "gemma4moe".into(),
                    block_count: 42,
                    expert_count: 128,
                    ..Default::default()
                },
                profile: "auto".into(),
                ..Default::default()
            },
            &specs,
            &legacy,
        );
        assert!(!res_leg.flags.contains("--moe-cache-mib"));
        assert!(!res_leg.flags.contains("--load-mode"));
    }

    #[test]
    fn test_optimizer_dense_27b_hybrid_uses_fit_on_and_q4_kv() {
        let specs = rtx_4060_specs();
        let caps = modern_caps();
        let res = optimize_for_model(
            &OptimizeRequest {
                model_file: "Qwen3.8-27B-Q4_K_M.gguf".into(),
                model_size_gb: 15.43,
                meta: GGUFMeta {
                    architecture: "qwen35".into(),
                    max_context: 262_144,
                    block_count: 64,
                    expert_count: 0,
                    ..Default::default()
                },
                profile: "auto".into(),
                ..Default::default()
            },
            &specs,
            &caps,
        );
        assert_eq!(res.strategy, "dense-hybrid");
        assert!(res.flags.contains("--fit on"));
        assert!(res.flags.contains("--fit-target 512"));
        assert!(res.flags.contains("-ctk q4_0"));
        assert!(!res.flags.contains("-ncmoe"));
    }

    #[test]
    fn test_optimizer_unified_spark_and_draft_booster() {
        let spark = SystemSpecs {
            os: "linux".into(),
            arch: "arm64".into(),
            cpu_name: "NVIDIA Grace 20-Core".into(),
            cpu_cores: 20,
            ram_total_gb: 128.0,
            gpu_name: "NVIDIA GB10".into(),
            gpu_backend: "cuda".into(),
            vram_total_mib: 112_640,
            has_gpu: true,
            unified_memory: true,
            ..Default::default()
        };
        let caps = modern_caps();
        let res = optimize_for_model(
            &OptimizeRequest {
                model_file: "Inkling-2-Mini-UD-Q4_K_XL.gguf".into(),
                model_size_gb: 16.42,
                draft_file: "dspark-Inkling-2-Mini-Q8_0.gguf".into(),
                draft_spec_type: "draft-dspark".into(),
                draft_size_gb: 0.47,
                profile: "auto".into(),
                ..Default::default()
            },
            &spark,
            &caps,
        );
        assert_eq!(res.strategy, "unified");
        assert!(res.draft_used);
        assert!(res.flags.contains("--spec-draft-model \"dspark-Inkling-2-Mini-Q8_0.gguf\""));
        assert!(res.flags.contains("--spec-type draft-dspark"));
    }

    #[test]
    fn test_optimizer_cpu_only() {
        let cpu = SystemSpecs {
            os: "windows".into(),
            arch: "amd64".into(),
            cpu_cores: 8,
            ram_total_gb: 16.0,
            has_gpu: false,
            ..Default::default()
        };
        let res = optimize_for_model(
            &OptimizeRequest {
                model_file: "Qwen3-1.7B-Q4_K_M.gguf".into(),
                model_size_gb: 1.1,
                profile: "auto".into(),
                ..Default::default()
            },
            &cpu,
            &EngineCapabilities::safe_fallback(),
        );
        assert_eq!(res.strategy, "cpu");
        assert!(res.flags.contains("-ngl 0"));
        assert!(res.flags.contains("-t 4 -tb 8"));
    }
}
