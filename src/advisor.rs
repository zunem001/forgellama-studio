use crate::platform::{
    is_nvidia_spark_hardware, is_snapdragon_hardware, round1, SystemSpecs,
};
use serde::Serialize;

#[derive(Clone)]
pub struct QuantOption {
    pub quant: &'static str,
    pub size_gb: f64,
    pub m_sub: &'static str,
}

#[derive(Clone)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub family: &'static str,
    pub repo_id: &'static str,
    pub category: &'static str,
    pub architecture: &'static str,
    pub active_params_b: f64,
    #[allow(dead_code)]
    pub total_params_b: f64,
    pub is_moe: bool,
    pub vision: bool,
    pub summary: &'static str,
    pub tags: &'static [&'static str],
    pub quants: &'static [QuantOption],
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub silicon_arch: String,
    pub cpu_name: String,
    pub cpu_cores: usize,
    #[serde(rename = "gpuName")]
    pub gpu_name: String,
    #[serde(rename = "gpuBackend")]
    pub gpu_backend: String,
    pub unified_memory: bool,
    #[serde(rename = "vramTotalGB")]
    pub vram_total_gb: f64,
    #[serde(rename = "ramTotalGB")]
    pub ram_total_gb: f64,
    #[serde(rename = "diskFreeGB")]
    pub disk_free_gb: f64,
    #[serde(rename = "fastGpuBudgetGB")]
    pub fast_gpu_budget_gb: f64,
    #[serde(rename = "hybridBudgetGB")]
    pub hybrid_budget_gb: f64,
    pub tier_name: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub id: String,
    pub name: String,
    pub family: String,
    #[serde(rename = "repoId")]
    pub repo_id: String,
    pub category: String,
    pub architecture: String,
    #[serde(rename = "isMoE")]
    pub is_moe: bool,
    pub vision: bool,
    pub summary: String,
    pub tags: Vec<String>,
    pub recommended_quant: String,
    pub quant_match: String,
    #[serde(rename = "sizeGB")]
    pub size_gb: f64,
    pub status: String,
    pub status_label: String,
    pub est_tok_per_sec: String,
    pub memory_note: String,
    pub footprint_pct: i32,
    pub fits_disk: bool,
    pub installed: bool,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub hardware: HardwareProfile,
    pub recommendations: Vec<Recommendation>,
}

pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        id: "gemma-4-e4b", name: "Gemma 4 E4B", family: "Google", repo_id: "unsloth/gemma-4-E4B-it-GGUF",
        category: "fast", architecture: "Dense 4B · Multimodal", active_params_b: 4.5, total_params_b: 4.5, is_moe: false, vision: true,
        summary: "Blazing-fast everyday assistant with 128K context, tool calling, and native vision.",
        tags: &["Fast", "128K ctx", "Vision"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 7.4, m_sub: "Q8_0" },
            QuantOption { quant: "Q6_K", size_gb: 5.8, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 3.6, m_sub: "Q4_K_M" },
        ],
    },
    CatalogEntry {
        id: "qwen3-5-9b", name: "Qwen 3.5 9B", family: "Alibaba", repo_id: "unsloth/Qwen3.5-9B-GGUF",
        category: "fast", architecture: "Dense 9B · Vision", active_params_b: 9.0, total_params_b: 9.0, is_moe: false, vision: true,
        summary: "High-accuracy 9B all-rounder balancing deep reasoning, strong coding, and native vision.",
        tags: &["All-Rounder", "Vision", "Tools"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 9.5, m_sub: "Q8_0" },
            QuantOption { quant: "Q6_K", size_gb: 7.4, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 5.7, m_sub: "Q4_K_M" },
            QuantOption { quant: "IQ3_M", size_gb: 4.3, m_sub: "IQ3_M" },
        ],
    },
    CatalogEntry {
        id: "qwen4-35b-a3b", name: "Qwen4 35B-A3B MoE", family: "Alibaba", repo_id: "unsloth/Qwen4-35B-A3B-GGUF",
        category: "reasoning", architecture: "MoE 35B · 3B Active", active_params_b: 3.0, total_params_b: 35.0, is_moe: true, vision: true,
        summary: "Frontier sparse MoE intelligence with only 3B active parameters — runs shockingly fast on 8GB GPU + 32GB RAM.",
        tags: &["Frontier MoE", "Vision+Video", "Reasoning"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 56.0, m_sub: "Q8_0" },
            QuantOption { quant: "UD-Q4_K_XL", size_gb: 33.8, m_sub: "UD-Q4_K_XL" },
            QuantOption { quant: "UD-Q3_K_XL", size_gb: 28.1, m_sub: "UD-Q3_K_XL" },
            QuantOption { quant: "UD-IQ2_M", size_gb: 24.8, m_sub: "UD-IQ2_M" },
        ],
    },
    CatalogEntry {
        id: "gemma-4-26b-a4b", name: "Gemma 4 26B-A4B MoE", family: "Google", repo_id: "unsloth/gemma-4-26B-A4B-it-GGUF",
        category: "reasoning", architecture: "MoE 26B · 4B Active", active_params_b: 4.0, total_params_b: 26.0, is_moe: true, vision: true,
        summary: "Compact high-efficiency Google MoE activating 4B parameters per token — great sweet spot for 16–32GB machines.",
        tags: &["MoE", "Multimodal", "Fast Hybrid"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 27.5, m_sub: "Q8_0" },
            QuantOption { quant: "UD-Q4_K_XL", size_gb: 17.6, m_sub: "UD-Q4_K_XL" },
            QuantOption { quant: "Q4_K_M", size_gb: 16.2, m_sub: "Q4_K_M" },
            QuantOption { quant: "UD-IQ3_S", size_gb: 12.9, m_sub: "IQ3_S" },
        ],
    },
    CatalogEntry {
        id: "qwen25-coder-7b", name: "Qwen 2.5 Coder 7B", family: "Alibaba", repo_id: "bartowski/Qwen2.5-Coder-7B-Instruct-GGUF",
        category: "coding", architecture: "Dense 7B · Code Specialist", active_params_b: 7.6, total_params_b: 7.6, is_moe: false, vision: false,
        summary: "Dedicated local IDE autocomplete, refactoring, and debugging powerhouse that fits completely inside 6–8GB GPUs.",
        tags: &["Coding", "FIM", "IDE Agent"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 8.1, m_sub: "Q8_0" },
            QuantOption { quant: "Q6_K", size_gb: 6.3, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 4.7, m_sub: "Q4_K_M" },
        ],
    },
    CatalogEntry {
        id: "deepseek-r1-8b", name: "DeepSeek-R1 Distill 8B", family: "DeepSeek", repo_id: "unsloth/DeepSeek-R1-Distill-Llama-8B-GGUF",
        category: "reasoning", architecture: "Dense 8B · Chain-of-Thought", active_params_b: 8.0, total_params_b: 8.0, is_moe: false, vision: false,
        summary: "Focused step-by-step math, logic, and code reasoning distilled from DeepSeek-R1.",
        tags: &["Reasoning", "Math", "Fast GPU"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 8.5, m_sub: "Q8_0" },
            QuantOption { quant: "Q6_K", size_gb: 6.6, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 4.9, m_sub: "Q4_K_M" },
        ],
    },
    CatalogEntry {
        id: "qwen3-14b", name: "Qwen 3 14B", family: "Alibaba", repo_id: "unsloth/Qwen3-14B-GGUF",
        category: "coding", architecture: "Dense 14B · Dual-Mode", active_params_b: 14.8, total_params_b: 14.8, is_moe: false, vision: false,
        summary: "Strong 14B dense reasoning & coding model ideal for 12–16GB GPUs or Apple Silicon 24GB+ Macs.",
        tags: &["Thinking", "Coding", "12-16GB VRAM"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 15.7, m_sub: "Q8_0" },
            QuantOption { quant: "Q6_K", size_gb: 12.1, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 9.0, m_sub: "Q4_K_M" },
        ],
    },
    CatalogEntry {
        id: "qwen3-8-27b", name: "Qwen 3.8 27B", family: "Alibaba", repo_id: "unsloth/Qwen3.8-27B-GGUF",
        category: "reasoning", architecture: "Dense 27B · Workstation", active_params_b: 27.0, total_params_b: 27.0, is_moe: false, vision: false,
        summary: "Heavyweight dense model excelling at complex architecture, synthesis, and multi-step engineering tasks.",
        tags: &["Workstation", "Deep Reasoning", "24GB+ VRAM"],
        quants: &[
            QuantOption { quant: "Q6_K", size_gb: 22.4, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 16.8, m_sub: "Q4_K_M" },
            QuantOption { quant: "IQ3_M", size_gb: 13.1, m_sub: "IQ3_M" },
        ],
    },
    CatalogEntry {
        id: "llama-3-2-3b", name: "Llama 3.2 3B Instruct", family: "Meta", repo_id: "bartowski/Llama-3.2-3B-Instruct-GGUF",
        category: "light", architecture: "Dense 3B · Ultra-Light", active_params_b: 3.2, total_params_b: 3.2, is_moe: false, vision: false,
        summary: "Runs instantaneously on practically any laptop, CPU-only machine, or 4GB GPU with minimal RAM usage.",
        tags: &["Ultra-Light", "CPU Friendly", "Instant"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 3.4, m_sub: "Q8_0" },
            QuantOption { quant: "Q6_K", size_gb: 2.6, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 2.0, m_sub: "Q4_K_M" },
        ],
    },
    CatalogEntry {
        id: "qwen3-1-7b", name: "Qwen 3 1.7B", family: "Alibaba", repo_id: "unsloth/Qwen3-1.7B-GGUF",
        category: "light", architecture: "Dense 1.7B · Edge", active_params_b: 1.7, total_params_b: 1.7, is_moe: false, vision: false,
        summary: "Tiny reasoning-capable model for low-RAM notebooks, instant summaries, and background automation.",
        tags: &["1.1 GB", "Any Hardware", "Thinking"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 1.8, m_sub: "Q8_0" },
            QuantOption { quant: "Q4_K_M", size_gb: 1.1, m_sub: "Q4_K_M" },
        ],
    },
    CatalogEntry {
        id: "mistral-small-24b", name: "Mistral Small 3.1 24B", family: "Mistral", repo_id: "bartowski/mistralai_Mistral-Small-3.1-24B-Instruct-2503-GGUF",
        category: "vision", architecture: "Dense 24B · Vision", active_params_b: 24.0, total_params_b: 24.0, is_moe: false, vision: true,
        summary: "Crisp European multimodal powerhouse with low-latency prose, vision understanding, and 128K context.",
        tags: &["Vision", "128K ctx", "16-24GB VRAM"],
        quants: &[
            QuantOption { quant: "Q6_K", size_gb: 19.7, m_sub: "Q6_K" },
            QuantOption { quant: "Q4_K_M", size_gb: 14.3, m_sub: "Q4_K_M" },
            QuantOption { quant: "IQ3_M", size_gb: 11.2, m_sub: "IQ3_M" },
        ],
    },
    CatalogEntry {
        id: "qwen3-coder-30b-a3b", name: "Qwen 3 Coder 30B-A3B MoE", family: "Alibaba", repo_id: "unsloth/Qwen3-Coder-30B-A3B-Instruct-GGUF",
        category: "coding", architecture: "MoE 30B · 3.3B Active", active_params_b: 3.3, total_params_b: 30.5, is_moe: true, vision: false,
        summary: "Blazing-fast sparse MoE software engineering model ideal for agentic coding on RTX Spark, Snapdragon 32GB+, and hybrid workstations.",
        tags: &["Agentic Code", "MoE 3B Active", "256K ctx"],
        quants: &[
            QuantOption { quant: "Q8_0", size_gb: 32.5, m_sub: "Q8_0" },
            QuantOption { quant: "UD-Q4_K_XL", size_gb: 17.8, m_sub: "UD-Q4_K_XL" },
            QuantOption { quant: "Q4_K_M", size_gb: 18.6, m_sub: "Q4_K_M" },
            QuantOption { quant: "IQ3_M", size_gb: 14.1, m_sub: "IQ3_M" },
        ],
    },
    CatalogEntry {
        id: "llama-3-3-70b", name: "Llama 3.3 70B Instruct", family: "Meta", repo_id: "bartowski/Llama-3.3-70B-Instruct-GGUF",
        category: "reasoning", architecture: "Dense 70B · Flagship", active_params_b: 70.0, total_params_b: 70.0, is_moe: false, vision: false,
        summary: "Flagship 70B dense intelligence tailored for 64GB–128GB RTX/DGX Spark, Apple Silicon Macs, and multi-GPU / 48GB+ rigs.",
        tags: &["Flagship 70B", "64GB+ Unified/VRAM"],
        quants: &[
            QuantOption { quant: "Q4_K_M", size_gb: 42.5, m_sub: "Q4_K_M" },
            QuantOption { quant: "IQ3_M", size_gb: 32.8, m_sub: "IQ3_M" },
        ],
    },
    CatalogEntry {
        id: "gpt-oss-120b", name: "GPT-OSS 120B MoE", family: "OpenAI", repo_id: "unsloth/gpt-oss-120b-GGUF",
        category: "reasoning", architecture: "MoE 120B · 5.1B Active", active_params_b: 5.1, total_params_b: 120.0, is_moe: true, vision: false,
        summary: "Massive 120B sparse reasoning flagship activating only 5.1B parameters per token — built for 64–128GB NVIDIA DGX/RTX Spark and Mac Studio.",
        tags: &["120B MoE", "Spark 128GB", "Frontier"],
        quants: &[
            QuantOption { quant: "UD-Q4_K_XL", size_gb: 63.4, m_sub: "UD-Q4_K_XL" },
            QuantOption { quant: "Q4_K_M", size_gb: 65.0, m_sub: "Q4_K_M" },
            QuantOption { quant: "UD-IQ3_XXS", size_gb: 52.8, m_sub: "IQ3" },
        ],
    },
];

pub fn evaluate(specs: &SystemSpecs, disk_free_gb: f64, installed_file_names: &[String]) -> Report {
    let vram_gb = specs.vram_total_mib as f64 / 1024.0;
    let ram_gb = if specs.ram_total_gb > 0.0 {
        specs.ram_total_gb
    } else {
        8.0
    };

    let mut fast_budget = 0.0;
    if specs.has_gpu && vram_gb > 1.5 {
        let reserve = if specs.unified_memory { 1.5 } else { 1.0 };
        fast_budget = (vram_gb - reserve).max(0.0);
    }

    let hybrid_budget = if specs.has_gpu && !specs.unified_memory {
        fast_budget + (ram_gb - 2.5).max(0.0) * 0.95
    } else if specs.unified_memory {
        fast_budget
    } else {
        (ram_gb - 4.0).max(0.0)
    };

    let (tier_name, summary) = classify_tier(specs, vram_gb, ram_gb, fast_budget, hybrid_budget);
    let hardware = HardwareProfile {
        os: specs.os.clone(),
        arch: specs.arch.clone(),
        silicon_arch: specs.silicon_arch.clone(),
        cpu_name: specs.cpu_name.clone(),
        cpu_cores: specs.cpu_cores,
        gpu_name: specs.gpu_name.clone(),
        gpu_backend: specs.gpu_backend.clone(),
        unified_memory: specs.unified_memory,
        vram_total_gb: round1(vram_gb),
        ram_total_gb: round1(ram_gb),
        disk_free_gb: round1(disk_free_gb),
        fast_gpu_budget_gb: round1(fast_budget),
        hybrid_budget_gb: round1(hybrid_budget),
        tier_name,
        summary,
    };

    let mut recs: Vec<Recommendation> = CATALOG
        .iter()
        .map(|c| {
            score_model(
                c,
                specs,
                vram_gb,
                ram_gb,
                fast_budget,
                hybrid_budget,
                disk_free_gb,
                installed_file_names,
            )
        })
        .collect();

    recs.sort_by(|a, b| b.score.cmp(&a.score));
    Report {
        hardware,
        recommendations: recs,
    }
}

fn classify_tier(
    specs: &SystemSpecs,
    vram_gb: f64,
    ram_gb: f64,
    fast_budget: f64,
    hybrid_budget: f64,
) -> (String, String) {
    if specs.unified_memory {
        if specs.gpu_backend == "cuda"
            || is_nvidia_spark_hardware(&specs.cpu_name, &specs.gpu_name, &specs.arch)
        {
            if ram_gb >= 96.0 {
                return (
                    format!("NVIDIA Spark AI Workstation ({ram_gb:.0} GB Unified)"),
                    format!("Blackwell CUDA Unified Memory handles up to {fast_budget:.0} GB models directly on Tensor Cores — runs 35B MoE, 70B dense, and 120B flagship models effortlessly."),
                );
            }
            return (
                format!("NVIDIA RTX Spark ({ram_gb:.0} GB Unified CUDA)"),
                format!("Blackwell ARM64 CUDA Unified Memory runs 7B–35B MoE and 70B quantized models smoothly inside your {fast_budget:.0} GB GPU budget."),
            );
        }
        if specs.gpu_backend == "opencl"
            || is_snapdragon_hardware(&specs.cpu_name, &specs.gpu_name)
        {
            if ram_gb >= 48.0 {
                return (
                    format!("Snapdragon ARM Workstation ({ram_gb:.0} GB Unified)"),
                    format!("Qualcomm Oryon ARM64 + Adreno Unified Memory runs 7B–35B sparse MoE models efficiently inside {fast_budget:.0} GB shared GPU budget."),
                );
            }
            return (
                format!("Snapdragon ARM AI PC ({ram_gb:.0} GB Unified)"),
                "Qualcomm Oryon ARM64 + Adreno OpenCL runs 1.7B–14B dense and 26B–35B MoE models smoothly with ultra-low battery draw.".to_string(),
            );
        }
        if vram_gb >= 40.0 {
            return (
                format!("Apple Silicon Studio ({ram_gb:.0} GB Unified)"),
                format!("Metal Unified Memory handles up to {fast_budget:.0} GB models entirely on GPU — runs 27B–70B+ models smoothly."),
            );
        }
        if vram_gb >= 16.0 {
            return (
                format!("Apple Silicon Pro ({ram_gb:.0} GB Unified)"),
                format!("Metal Unified Memory runs 7B–24B dense and 26B–35B MoE models smoothly inside {fast_budget:.1} GB GPU budget."),
            );
        }
        return (
            format!("Apple Silicon ({ram_gb:.0} GB Unified)"),
            format!("Metal Unified Memory runs 1.7B–9B models effortlessly inside your {fast_budget:.1} GB GPU budget."),
        );
    }
    if specs.has_gpu && vram_gb >= 20.0 {
        return (
            format!("Workstation GPU ({vram_gb:.0} GB VRAM)"),
            format!("Runs 7B–32B models 100% in VRAM at peak speed, and large MoE/70B models via {hybrid_budget:.0} GB hybrid memory."),
        );
    }
    if specs.has_gpu && vram_gb >= 11.0 {
        return (
            format!("Enthusiast GPU ({vram_gb:.0} GB VRAM)"),
            "Runs 4B–14B dense models 100% on GPU, plus 26B–35B sparse MoE models via GPU+RAM hybrid.".to_string(),
        );
    }
    if specs.has_gpu && vram_gb >= 5.5 {
        if ram_gb >= 28.0 {
            return (
                format!("{vram_gb:.0} GB GPU + {ram_gb:.0} GB Hybrid Workstation"),
                format!("Runs 3B–9B dense models 100% on GPU at 40–90 tok/s, and 26B–35B sparse MoE models smoothly via GPU+RAM hybrid ({hybrid_budget:.0} GB budget)."),
            );
        }
        return (
            format!("Creator/Gaming GPU ({vram_gb:.0} GB VRAM)"),
            format!("Runs 1.7B–9B models 100% on GPU with crisp responsiveness inside {fast_budget:.1} GB VRAM budget."),
        );
    }
    (
        format!("CPU Workstation ({ram_gb:.0} GB RAM)"),
        format!("Runs 1.7B–8B quantized models directly on your {}-thread CPU with zero GPU requirement.", specs.cpu_cores),
    )
}

#[allow(clippy::too_many_arguments)]
fn score_model(
    c: &CatalogEntry,
    specs: &SystemSpecs,
    vram_gb: f64,
    ram_gb: f64,
    fast_budget: f64,
    hybrid_budget: f64,
    disk_free_gb: f64,
    installed_files: &[String],
) -> Recommendation {
    let mut chosen = c.quants[c.quants.len() - 1].clone();
    let mut status = "unsupported";
    let mut status_label = "Needs More Memory";
    let mut score = 10;
    let mut mem_note = String::new();
    let mut footprint_pct = 100;

    if fast_budget > 0.0 {
        for q in c.quants {
            if q.size_gb <= fast_budget {
                chosen = q.clone();
                status = "effortless";
                status_label = "Effortless · 100% GPU";
                if specs.unified_memory {
                    if specs.gpu_backend == "cuda"
                        || is_nvidia_spark_hardware(&specs.cpu_name, &specs.gpu_name, &specs.arch)
                    {
                        status_label = "Effortless · Spark CUDA";
                    } else if specs.gpu_backend == "opencl"
                        || is_snapdragon_hardware(&specs.cpu_name, &specs.gpu_name)
                    {
                        status_label = "Effortless · Adreno GPU";
                    } else {
                        status_label = "Effortless · Metal GPU";
                    }
                }
                score = 100 - (q.size_gb - fast_budget * 0.65).abs() as i32;
                if c.category == "fast" || c.category == "coding" {
                    score += 6;
                }
                footprint_pct = ((q.size_gb / vram_gb.max(1.0)) * 100.0).round() as i32;
                footprint_pct = footprint_pct.clamp(8, 100);
                mem_note = format!("Fits 100% inside {vram_gb:.1} GB GPU memory");
                break;
            }
        }
    }

    if status == "unsupported" && hybrid_budget > 0.0 {
        let picked = c
            .quants
            .iter()
            .find(|q| {
                q.size_gb <= hybrid_budget
                    && (q.quant.contains("Q4_") || q.quant.contains("Q5_"))
            })
            .or_else(|| c.quants.iter().find(|q| q.size_gb <= hybrid_budget));
        if let Some(q) = picked {
            chosen = q.clone();
            if c.is_moe {
                status = "hybrid_smooth";
                status_label = "Smooth Hybrid MoE";
                score = 90;
                if specs.has_gpu {
                    mem_note = format!("Attention/KV on GPU + experts in {ram_gb:.0} GB RAM");
                } else {
                    mem_note = format!("Sparse {:.0}B active MoE on CPU + RAM", c.active_params_b);
                }
            } else if !specs.has_gpu && c.active_params_b <= 9.0 {
                status = "effortless";
                status_label = "Smooth on CPU";
                score = 84 - (c.active_params_b * 2.0) as i32;
                mem_note = format!(
                    "Runs smoothly on {} CPU threads ({:.1} GB RAM)",
                    specs.cpu_cores, chosen.size_gb
                );
            } else if c.active_params_b <= 16.0 {
                status = "hybrid_smooth";
                status_label = "Hybrid GPU + RAM";
                score = 68;
                mem_note = format!("Partial GPU offload + {:.1} GB host RAM", chosen.size_gb);
            } else {
                status = "stretch";
                status_label = "Heavy Offload (Slower)";
                score = 42;
                mem_note = format!(
                    "Requires {:.1} GB across GPU + RAM (slower decode)",
                    chosen.size_gb
                );
            }
            footprint_pct = ((chosen.size_gb / (ram_gb + vram_gb).max(1.0)) * 100.0).round() as i32;
            footprint_pct = footprint_pct.clamp(10, 100);
        }
    }

    if status == "unsupported" {
        mem_note = format!(
            "Needs ~{:.1} GB memory (detected {:.1} GB budget)",
            chosen.size_gb,
            fast_budget.max(hybrid_budget)
        );
    }

    let est = estimate_speed(c, specs, status);
    let fits_disk = disk_free_gb <= 0.0 || (chosen.size_gb + 1.0) <= disk_free_gb;
    let installed = match_installed(c, installed_files);
    if installed && score >= 60 {
        score += 5;
    }

    Recommendation {
        id: c.id.to_string(),
        name: c.name.to_string(),
        family: c.family.to_string(),
        repo_id: c.repo_id.to_string(),
        category: c.category.to_string(),
        architecture: c.architecture.to_string(),
        is_moe: c.is_moe,
        vision: c.vision,
        summary: c.summary.to_string(),
        tags: c.tags.iter().map(|s| (*s).to_string()).collect(),
        recommended_quant: chosen.quant.to_string(),
        quant_match: chosen.m_sub.to_string(),
        size_gb: chosen.size_gb,
        status: status.to_string(),
        status_label: status_label.to_string(),
        est_tok_per_sec: est,
        memory_note: mem_note,
        footprint_pct,
        fits_disk,
        installed,
        score,
    }
}

fn estimate_speed(c: &CatalogEntry, specs: &SystemSpecs, status: &str) -> String {
    if status == "unsupported" {
        return "Too large".to_string();
    }
    let active = c.active_params_b.max(1.5);
    if status == "effortless" && specs.has_gpu {
        let mut bw = 240.0;
        if specs.unified_memory && specs.gpu_backend == "cuda" {
            bw = if specs.ram_total_gb >= 96.0 { 440.0 } else { 320.0 };
        } else if specs.unified_memory
            && (specs.gpu_backend == "opencl"
                || is_snapdragon_hardware(&specs.cpu_name, &specs.gpu_name))
        {
            bw = if specs.ram_total_gb >= 48.0 { 210.0 } else { 155.0 };
        } else if specs.gpu_backend == "cuda" && specs.vram_total_mib >= 20_000 {
            bw = 800.0;
        } else if specs.unified_memory && specs.ram_total_gb >= 48.0 {
            bw = 420.0;
        } else if specs.gpu_backend == "vulkan" {
            bw = 160.0;
        }
        let bytes_per_tok = active * 0.65;
        let tps = bw / bytes_per_tok;
        let mut lo = (tps * 0.65).max(12.0);
        let mut hi = (tps * 1.05).max(lo + 8.0);
        if hi > 160.0 {
            hi = 160.0;
            lo = lo.min(110.0);
        }
        return format!("~{lo:.0}–{hi:.0} tok/s");
    }

    let bw = if specs.cpu_cores >= 16 { 62.0 } else { 50.0 };
    let bytes_per_tok = active * 0.68;
    let mut tps = bw / bytes_per_tok;
    if status == "stretch" {
        tps *= 0.55;
    }
    let lo = (tps * 0.65).max(3.0);
    let hi = (tps * 1.05).max(lo + 4.0);
    format!("~{lo:.0}–{hi:.0} tok/s")
}

fn match_installed(c: &CatalogEntry, installed_files: &[String]) -> bool {
    if installed_files.is_empty() {
        return false;
    }
    let last = c.repo_id.rsplit('/').next().unwrap_or("");
    let mut stem = last.to_lowercase();
    stem = stem.strip_suffix("-gguf").unwrap_or(&stem).to_string();
    stem = stem.strip_suffix("-it").unwrap_or(&stem).to_string();
    stem = stem.strip_suffix("-instruct").unwrap_or(&stem).to_string();
    let tokens: Vec<&str> = stem
        .split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.len() < 2 {
        return false;
    }
    let (key1, key2) = (tokens[0], tokens[1]);
    for fn_name in installed_files {
        let low = fn_name.to_lowercase();
        if low.contains("mmproj") {
            continue;
        }
        if low.contains(key1) && low.contains(key2) {
            if tokens.len() >= 3 && tokens[2].len() >= 2 && !low.contains(tokens[2]) {
                continue;
            }
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_evaluate_across_hardware_profiles() {
        let profiles = [
            (
                "8GB CPU-only notebook",
                SystemSpecs {
                    os: "windows".into(),
                    arch: "amd64".into(),
                    cpu_name: "Intel Core i5".into(),
                    cpu_cores: 8,
                    ram_total_gb: 8.0,
                    gpu_backend: "cpu".into(),
                    ..Default::default()
                },
                50.0,
                2,
            ),
            (
                "8GB RTX 4060 Laptop + 32GB RAM",
                SystemSpecs {
                    os: "windows".into(),
                    arch: "amd64".into(),
                    cpu_name: "AMD Ryzen 7 8845HS".into(),
                    cpu_cores: 16,
                    ram_total_gb: 31.3,
                    gpu_name: "RTX 4060 Laptop GPU".into(),
                    gpu_backend: "cuda".into(),
                    has_gpu: true,
                    vram_total_mib: 8188,
                    ..Default::default()
                },
                140.0,
                6,
            ),
            (
                "16GB Apple Silicon MacBook Pro",
                SystemSpecs {
                    os: "darwin".into(),
                    arch: "arm64".into(),
                    cpu_name: "Apple M3 Pro".into(),
                    cpu_cores: 12,
                    ram_total_gb: 16.0,
                    gpu_name: "Apple M3 Pro (Metal)".into(),
                    gpu_backend: "metal".into(),
                    has_gpu: true,
                    unified_memory: true,
                    vram_total_mib: 12288,
                    ..Default::default()
                },
                200.0,
                5,
            ),
            (
                "24GB RTX 4090 Desktop + 64GB RAM",
                SystemSpecs {
                    os: "linux".into(),
                    arch: "amd64".into(),
                    cpu_name: "AMD Ryzen 9 9950X".into(),
                    cpu_cores: 32,
                    ram_total_gb: 64.0,
                    gpu_name: "RTX 4090".into(),
                    gpu_backend: "cuda".into(),
                    has_gpu: true,
                    vram_total_mib: 24576,
                    ..Default::default()
                },
                500.0,
                10,
            ),
            (
                "64GB Apple Silicon Mac Studio",
                SystemSpecs {
                    os: "darwin".into(),
                    arch: "arm64".into(),
                    cpu_name: "Apple M2 Max".into(),
                    cpu_cores: 12,
                    ram_total_gb: 64.0,
                    gpu_name: "Apple M2 Max (Metal)".into(),
                    gpu_backend: "metal".into(),
                    has_gpu: true,
                    unified_memory: true,
                    vram_total_mib: 49152,
                    ..Default::default()
                },
                800.0,
                11,
            ),
            (
                "128GB NVIDIA DGX/RTX Spark ARM64",
                SystemSpecs {
                    os: "windows".into(),
                    arch: "arm64".into(),
                    silicon_arch: "NVIDIA Spark ARM64".into(),
                    cpu_name: "NVIDIA N1X ARM64".into(),
                    cpu_cores: 20,
                    ram_total_gb: 128.0,
                    gpu_name: "NVIDIA RTX Spark".into(),
                    gpu_backend: "cuda".into(),
                    has_gpu: true,
                    unified_memory: true,
                    vram_total_mib: 111411,
                    ..Default::default()
                },
                1000.0,
                13,
            ),
            (
                "32GB Qualcomm Snapdragon X2 Elite ARM64",
                SystemSpecs {
                    os: "windows".into(),
                    arch: "arm64".into(),
                    silicon_arch: "Snapdragon ARM64".into(),
                    cpu_name: "Snapdragon X2 Elite Oryon".into(),
                    cpu_cores: 18,
                    ram_total_gb: 32.0,
                    gpu_name: "Qualcomm Adreno X2 GPU".into(),
                    gpu_backend: "opencl".into(),
                    has_gpu: true,
                    unified_memory: true,
                    vram_total_mib: 21299,
                    ..Default::default()
                },
                500.0,
                9,
            ),
        ];

        for (name, specs, disk_free, min_smooth) in profiles {
            let rep = evaluate(
                &specs,
                disk_free,
                &["Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf".to_string()],
            );
            assert!(!rep.hardware.tier_name.is_empty(), "{name}: empty tier");
            assert_eq!(rep.recommendations.len(), CATALOG.len(), "{name}: count mismatch");
            let mut smooth = 0;
            for r in &rep.recommendations {
                if r.status == "effortless" || r.status == "hybrid_smooth" {
                    smooth += 1;
                }
                assert!(!r.recommended_quant.is_empty() && r.size_gb > 0.0);
            }
            assert!(smooth >= min_smooth, "{name}: smooth={smooth} < {min_smooth}");
        }
    }
}
