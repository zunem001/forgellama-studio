use crate::models::{detect_draft_spec_type, extract_quant_badge, is_auxiliary_gguf_name};
use crate::platform::{
    get_disk_space, is_nvidia_spark_hardware, is_snapdragon_hardware, round1, round2, SystemSpecs,
};
use futures_util::StreamExt;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use regex::Regex;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncSeekExt, AsyncWriteExt, BufWriter};
use tokio::sync::{watch, Notify};

const PARALLEL_THRESHOLD_BYTES: u64 = 64 * 1024 * 1024;
const PARALLEL_CHUNK_BYTES: u64 = 8 * 1024 * 1024;
const PARALLEL_WORKERS: usize = 4;

fn re_direct_repo() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:https?://(?:www\.)?huggingface\.co/)?([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)")
            .unwrap()
    })
}

fn re_valid_repo() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$").unwrap())
}

fn re_shard() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.+)-(\d{5})-of-(\d{5})\.gguf$").unwrap())
}

fn re_rec_quant() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^(UD-Q4_K_XL|UD-Q4_K_M|Q4_K_M|Q4_K_XL|MXFP4_MOE|UD-IQ4_XS|UD-Q5_K_XL|Q5_K_M|Q6_K|Q6_K_P|UD-Q6_K)$",
        )
        .unwrap()
    })
}

fn re_slug() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^a-z0-9]+").unwrap())
}

fn is_non_llm_pipeline(tag: &str) -> bool {
    matches!(
        tag.trim().to_ascii_lowercase().as_str(),
        "text-to-image"
            | "image-to-image"
            | "text-to-video"
            | "image-to-video"
            | "image-text-to-video"
            | "video-to-video"
            | "text-to-audio"
            | "text-to-speech"
            | "automatic-speech-recognition"
            | "audio-to-audio"
    )
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchItem {
    pub id: String,
    pub author: String,
    pub name: String,
    pub downloads: u64,
    pub likes: u64,
    pub pipeline_tag: String,
    pub last_modified: String,
    pub gated: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub items: Vec<SearchItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoFile {
    pub path: String,
    pub file_name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub save_as: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MmprojItem {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub save_as: String,
    #[serde(default)]
    pub size: u64,
    #[serde(rename = "sizeMB", default)]
    pub size_mb: f64,
    #[serde(default)]
    pub installed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftItem {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub save_as: String,
    #[serde(default)]
    pub spec_type: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub size: u64,
    #[serde(rename = "sizeMB", default)]
    pub size_mb: f64,
    #[serde(default)]
    pub installed: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuantGroup {
    pub id: String,
    pub quant: String,
    pub display_name: String,
    pub shard_count: usize,
    pub total_bytes: u64,
    #[serde(rename = "sizeGB")]
    pub size_gb: f64,
    pub recommended: bool,
    pub is_best_pick: bool,
    pub secondary: bool,
    pub quality_tier: String,
    pub quality_label: String,
    pub bits_hint: f64,
    pub fit: String,
    pub fit_label: String,
    pub fit_with_mmproj: String,
    pub fit_label_with_mmproj: String,
    pub fit_no_mmproj: String,
    pub fit_label_no_mmproj: String,
    pub fits_disk: bool,
    pub installed: bool,
    pub files: Vec<RepoFile>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoDetail {
    pub ok: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub compat_warning: String,
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    pub pipeline_tag: String,
    pub gated: bool,
    pub url: String,
    #[serde(rename = "vramTotalGB")]
    pub vram_total_gb: f64,
    #[serde(rename = "ramTotalGB")]
    pub ram_total_gb: f64,
    #[serde(rename = "diskFreeGB")]
    pub disk_free_gb: f64,
    pub mmproj: Vec<MmprojItem>,
    pub drafts: Vec<DraftItem>,
    pub quants: Vec<QuantGroup>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HfModelRaw {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub likes: u64,
    #[serde(default)]
    pub pipeline_tag: String,
    #[serde(rename = "lastModified", default)]
    pub last_modified: String,
    #[serde(default)]
    pub gated: serde_json::Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HfLfs {
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HfTreeNode {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub lfs: Option<HfLfs>,
}

fn is_gated(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::String(s) => !s.is_empty() && s != "false",
        _ => true,
    }
}

fn to_search_item(m: HfModelRaw) -> SearchItem {
    let (author, name) = m
        .id
        .split_once('/')
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .unwrap_or_else(|| (m.id.clone(), m.id.clone()));
    SearchItem {
        id: m.id,
        author,
        name,
        downloads: m.downloads,
        likes: m.likes,
        pipeline_tag: m.pipeline_tag,
        last_modified: m.last_modified,
        gated: is_gated(&m.gated),
    }
}

async fn hf_get_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    token: &str,
) -> Result<T, String> {
    let mut req = client.get(url).header("User-Agent", "ForgeLlamaStudio/2.1");
    if !token.is_empty() {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {} from Hugging Face", status.as_u16()));
    }
    resp.json::<T>().await.map_err(|e| e.to_string())
}

fn query_escape(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

pub async fn search(query: &str, sort_by: &str, token: &str) -> SearchResponse {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(14))
        .build()
        .unwrap();
    let q = query.trim();
    let sort = match sort_by {
        "downloads" | "likes" | "lastModified" | "trendingScore" => sort_by,
        _ => "downloads",
    };

    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut direct_repo = String::new();
    if let Some(c) = re_direct_repo().captures(q) {
        let mut cand = c.get(1).unwrap().as_str().to_string();
        for cut in ["/tree/", "/blob/", "/resolve/"] {
            if let Some(idx) = cand.find(cut) {
                cand.truncate(idx);
            }
        }
        if re_valid_repo().is_match(&cand) {
            direct_repo = cand;
        }
    }

    if !direct_repo.is_empty() {
        if let Ok(one) = hf_get_json::<HfModelRaw>(
            &client,
            &format!("https://huggingface.co/api/models/{direct_repo}"),
            token,
        )
        .await
        {
            if !one.id.is_empty() {
                seen.insert(one.id.clone());
                items.push(to_search_item(one));
            }
        }
    }

    let search_term = if !direct_repo.is_empty() {
        direct_repo.rsplit('/').next().unwrap_or(q)
    } else {
        q
    };

    let mut u = format!(
        "https://huggingface.co/api/models?filter=gguf&sort={}&limit=36",
        query_escape(sort)
    );
    if sort != "trendingScore" {
        u.push_str("&direction=-1");
    }
    if !search_term.is_empty() {
        u.push_str("&search=");
        u.push_str(&query_escape(search_term));
    }

    match hf_get_json::<Vec<HfModelRaw>>(&client, &u, token).await {
        Err(e) if items.is_empty() => SearchResponse {
            ok: false,
            error: format!("Hugging Face search failed: {e}"),
            items: Vec::new(),
        },
        Err(_) => SearchResponse {
            ok: true,
            error: String::new(),
            items,
        },
        Ok(list) => {
            for it in list {
                if it.id.is_empty()
                    || is_non_llm_pipeline(&it.pipeline_tag)
                    || !seen.insert(it.id.clone())
                {
                    continue;
                }
                items.push(to_search_item(it));
                if items.len() >= 28 {
                    break;
                }
            }
            SearchResponse {
                ok: true,
                error: String::new(),
                items,
            }
        }
    }
}

pub async fn inspect_repo(
    repo_id: &str,
    model_dir: &str,
    token: &str,
    specs: &SystemSpecs,
) -> RepoDetail {
    let repo = repo_id.trim();
    if !re_valid_repo().is_match(repo) {
        return RepoDetail {
            ok: false,
            error: "Invalid repository format. Expected owner/repo.".into(),
            ..Default::default()
        };
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(14))
        .build()
        .unwrap();

    let meta_url = format!("https://huggingface.co/api/models/{repo}");
    let tree_url = format!("https://huggingface.co/api/models/{repo}/tree/main?recursive=true");
    let (meta_res, tree_res) = tokio::join!(
        hf_get_json::<HfModelRaw>(&client, &meta_url, token),
        hf_get_json::<Vec<HfTreeNode>>(&client, &tree_url, token),
    );
    let meta = match meta_res {
        Ok(m) => m,
        Err(e) => {
            return RepoDetail {
                ok: false,
                error: format!("Could not load {repo}: {e}"),
                ..Default::default()
            }
        }
    };
    let tree = match tree_res {
        Ok(t) => t,
        Err(e) => {
            return RepoDetail {
                ok: false,
                error: format!("Could not list files in {repo}: {e}"),
                ..Default::default()
            }
        }
    };

    analyze_repo_tree(meta, tree, model_dir, specs)
}

fn classify_quant_info(quant: &str) -> (&'static str, &'static str, f64, bool, i32) {
    let u = quant.to_uppercase();
    if u == "BF16" || u == "F16" || u == "F32" {
        return (
            "lossless",
            "Full 16/32-bit · Reference precision, massive VRAM required",
            if u == "F32" { 32.0 } else { 16.0 },
            true,
            2,
        );
    }
    if u.starts_with("Q8") || u.starts_with("UD-Q8") {
        return (
            "high",
            "8-bit Near-Lossless · Highest fidelity quantized weights",
            8.5,
            false,
            6,
        );
    }
    if u.starts_with("Q6") || u.starts_with("UD-Q6") {
        return (
            "high",
            "6-bit High · Virtually indistinguishable from full precision",
            6.5,
            false,
            8,
        );
    }
    if u.starts_with("Q5") || u.starts_with("UD-Q5") {
        return (
            "high",
            "5-bit High · Sharp coding & reasoning with lower VRAM",
            5.5,
            false,
            9,
        );
    }
    if u.starts_with("Q4")
        || u.starts_with("UD-Q4")
        || u.starts_with("IQ4")
        || u.starts_with("UD-IQ4")
        || u.starts_with("MXFP4")
    {
        return (
            "balanced",
            "4-bit Sweet Spot · Best quality, accuracy & tok/s balance",
            4.5,
            false,
            12,
        );
    }
    if u.starts_with("Q3")
        || u.starts_with("UD-Q3")
        || u == "IQ3_S"
        || u == "UD-IQ3_S"
        || u == "IQ3_M"
        || u == "UD-IQ3_M"
    {
        return (
            "compact",
            "3-bit Compact · Good quality when 4-bit is slightly large",
            3.4,
            false,
            7,
        );
    }
    if u.contains("IQ3_XXS") || u.contains("IQ3_XS") {
        return (
            "compact",
            "3-bit Tight · Compact reasoning, slightly softer recall",
            3.0,
            false,
            6,
        );
    }
    if u.starts_with("Q2")
        || u.starts_with("UD-Q2")
        || u.ends_with("IQ2_M")
        || u.ends_with("IQ2_S")
        || u.ends_with("IQ2_XS")
    {
        return (
            "compact",
            "2-bit Ultra-Compact · Fits smaller GPUs, mild quality loss",
            2.3,
            false,
            4,
        );
    }
    if u.contains("IQ2_XXS") {
        return (
            "extreme",
            "Sub-2-bit Extreme · Tight compression, degraded accuracy",
            2.0,
            true,
            2,
        );
    }
    if u.contains("IQ1") || u.starts_with("TQ") {
        return (
            "extreme",
            "1-bit Extreme · Severe quality loss, may loop or hallucinate",
            1.5,
            true,
            1,
        );
    }
    ("balanced", "Quantized GGUF weights", 4.5, false, 5)
}

fn eval_fit_for_size(
    total_gb: f64,
    vram_gb: f64,
    ram_gb: f64,
    specs: &SystemSpecs,
) -> (&'static str, &'static str) {
    let overhead = (total_gb * 0.14).max(1.4);
    if specs.has_gpu && vram_gb > 0.0 && (total_gb + overhead) <= vram_gb {
        let lbl = if specs.unified_memory {
            if specs.gpu_backend == "cuda"
                || is_nvidia_spark_hardware(&specs.cpu_name, &specs.gpu_name, &specs.arch)
            {
                "Spark CUDA"
            } else if specs.gpu_backend == "opencl"
                || is_snapdragon_hardware(&specs.cpu_name, &specs.gpu_name)
            {
                "Adreno GPU"
            } else {
                "Metal GPU"
            }
        } else {
            "Full GPU"
        };
        ("gpu", lbl)
    } else if !specs.unified_memory && (total_gb + 3.0) <= (vram_gb + ram_gb) {
        (
            "hybrid",
            if specs.has_gpu { "GPU + RAM" } else { "CPU + RAM" },
        )
    } else {
        ("too_large", "Exceeds RAM")
    }
}

fn fit_rank(fit: &str) -> i32 {
    match fit {
        "gpu" => 0,
        "hybrid" => 1,
        _ => 2,
    }
}

fn draft_label_and_prio(spec_type: &str, fn_name: &str) -> (&'static str, i32) {
    let low = fn_name.to_lowercase();
    let old_penalty = if low.contains("_old") || low.contains("-old") {
        -40
    } else {
        0
    };
    let quant_bonus = if low.contains("q8_0") {
        15
    } else if low.contains("q4_k") {
        10
    } else {
        5
    };
    let lbl = match spec_type {
        "draft-dspark" => "Spark / DFlash Speculative Draft (1.5–2× faster decode)",
        "draft-mtp" => "MTP Multi-Token Draft (faster speculative decode)",
        "draft-eagle3" => "EAGLE-3 Speculative Draft",
        "draft-dflash" => "DFlash Speculative Draft",
        _ => "Speculative Draft Helper",
    };
    (lbl, quant_bonus + old_penalty)
}

pub fn analyze_repo_tree(
    meta: HfModelRaw,
    tree: Vec<HfTreeNode>,
    model_dir: &str,
    specs: &SystemSpecs,
) -> RepoDetail {
    let repo = meta.id.trim().to_string();
    let compat_warning = if is_non_llm_pipeline(&meta.pipeline_tag) {
        format!(
            "Repository pipeline is '{}'. These are likely media/diffusion weights, not a chat LLM for llama-server.",
            meta.pipeline_tag
        )
    } else {
        String::new()
    };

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
    let disk = get_disk_space(model_dir);
    let last_seg = repo.rsplit('/').next().unwrap_or(&repo);
    let repo_slug = re_slug()
        .replace_all(
            &last_seg
                .strip_suffix("-GGUF")
                .unwrap_or(last_seg)
                .to_lowercase(),
            "-",
        )
        .trim_matches('-')
        .to_string();

    let mut mmprojs = Vec::new();
    let mut drafts_ranked: Vec<(i32, DraftItem)> = Vec::new();
    let mut groups: BTreeMap<String, Vec<RepoFile>> = BTreeMap::new();

    for n in tree {
        if n.kind != "file" || !n.path.to_lowercase().ends_with(".gguf") {
            continue;
        }
        let fn_name = Path::new(&n.path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&n.path)
            .to_string();
        let low = fn_name.to_lowercase();
        let path_low = n.path.to_lowercase();
        let sz = n.lfs.as_ref().map(|l| l.size).filter(|&s| s > 0).unwrap_or(n.size);

        if is_auxiliary_gguf_name(&low) || is_auxiliary_gguf_name(&path_low) {
            continue;
        }

        if low.contains("mmproj") {
            let (save_as, installed) =
                resolve_mmproj_save_name(model_dir, &fn_name, &repo_slug, sz);
            mmprojs.push(MmprojItem {
                path: n.path,
                file_name: fn_name,
                save_as,
                size: sz,
                size_mb: round1(sz as f64 / 1_048_576.0),
                installed,
            });
            continue;
        }

        if let Some(spec_type) =
            detect_draft_spec_type(&low).or_else(|| detect_draft_spec_type(&path_low))
        {
            let save_as = fn_name.clone();
            let installed = is_exact_local_file_installed(model_dir, &save_as, sz);
            let (lbl, prio) = draft_label_and_prio(spec_type, &fn_name);
            drafts_ranked.push((
                prio,
                DraftItem {
                    path: n.path,
                    file_name: fn_name,
                    save_as,
                    spec_type: spec_type.to_string(),
                    label: lbl.to_string(),
                    size: sz,
                    size_mb: round1(sz as f64 / 1_048_576.0),
                    installed,
                },
            ));
            continue;
        }

        let key = if let Some(caps) = re_shard().captures(&fn_name) {
            caps.get(1).unwrap().as_str().to_string()
        } else {
            fn_name.strip_suffix(".gguf").unwrap_or(&fn_name).to_string()
        };
        groups.entry(key).or_default().push(RepoFile {
            path: n.path,
            file_name: fn_name,
            save_as: String::new(),
            size: sz,
        });
    }

    mmprojs.sort_by(|a, b| {
        mm_priority(&a.file_name)
            .cmp(&mm_priority(&b.file_name))
            .then_with(|| a.size.cmp(&b.size))
    });
    drafts_ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.size.cmp(&b.1.size))
            .then_with(|| a.1.file_name.cmp(&b.1.file_name))
    });
    let drafts: Vec<DraftItem> = drafts_ranked.into_iter().map(|(_, d)| d).collect();

    let default_mm_gb = mmprojs
        .first()
        .map(|m| m.size as f64 / 1_073_741_824.0)
        .unwrap_or(0.0);

    // Filter out tiny stray non-shard .gguf artifacts when real weights (>=250 MB) are present
    let has_large_weights = groups
        .values()
        .any(|fs| fs.iter().map(|f| f.size).sum::<u64>() >= 250 * 1024 * 1024);

    struct QuantScored {
        group: QuantGroup,
        q_rank: i32,
        pick_score: i32,
        is_extreme_secondary: bool,
    }

    let mut scored: Vec<QuantScored> = Vec::with_capacity(groups.len());
    for (key, mut files) in groups {
        files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        let total_bytes: u64 = files.iter().map(|f| f.size).sum();
        if has_large_weights && files.len() == 1 && total_bytes > 0 && total_bytes < 80 * 1024 * 1024
        {
            continue;
        }
        let mut all_installed = true;
        for f in &files {
            if !is_exact_local_file_installed(model_dir, &f.file_name, f.size) {
                all_installed = false;
            }
        }
        let size_gb = round2(total_bytes as f64 / 1_073_741_824.0);
        let quant = extract_quant_badge(&key);
        let (q_tier, q_label, bits_hint, is_extreme_sec, q_rank) = classify_quant_info(&quant);

        let (fit_no_mm, lbl_no_mm) = eval_fit_for_size(size_gb, vram_gb, ram_gb, specs);
        let (fit_w_mm, lbl_w_mm) = if default_mm_gb > 0.0 {
            eval_fit_for_size(size_gb + default_mm_gb, vram_gb, ram_gb, specs)
        } else {
            (fit_no_mm, lbl_no_mm)
        };

        let active_fit = fit_w_mm;
        let active_lbl = lbl_w_mm;
        let fit_bonus = match active_fit {
            "gpu" => 1000,
            "hybrid" => 400,
            _ => -1000,
        };
        let sweet_bonus = if matches!(
            quant.as_str(),
            "UD-Q4_K_XL" | "Q4_K_M" | "UD-Q4_K_M" | "MXFP4_MOE" | "Q6_K"
        ) {
            30
        } else {
            0
        };
        let pick_score = fit_bonus + q_rank * 35 + sweet_bonus + (bits_hint * 2.0) as i32;
        let fits_disk = disk.disk_free_gb <= 0.0 || (size_gb + default_mm_gb + 1.0) <= disk.disk_free_gb;
        let recommended = q_rank >= 8 && active_fit != "too_large" && re_rec_quant().is_match(&quant);

        scored.push(QuantScored {
            group: QuantGroup {
                id: key.clone(),
                quant,
                display_name: key,
                shard_count: files.len(),
                total_bytes,
                size_gb,
                recommended,
                is_best_pick: false,
                secondary: is_extreme_sec,
                quality_tier: q_tier.to_string(),
                quality_label: q_label.to_string(),
                bits_hint,
                fit: active_fit.to_string(),
                fit_label: active_lbl.to_string(),
                fit_with_mmproj: fit_w_mm.to_string(),
                fit_label_with_mmproj: lbl_w_mm.to_string(),
                fit_no_mmproj: fit_no_mm.to_string(),
                fit_label_no_mmproj: lbl_no_mm.to_string(),
                fits_disk,
                installed: all_installed,
                files,
            },
            q_rank,
            pick_score,
            is_extreme_secondary: is_extreme_sec,
        });
    }

    // Also keep fit without mmproj available in `fit`/`fit_label` ONLY if mmproj toggled off?
    // Wait: store fit-without-mmproj in a clean way? Wait: let's check UI needs:
    // Primary `fit` holds realistic fit (including mmproj if mmproj exists), and wait — if user unchecks Vision Projector, UI needs `fitNoMmproj`?
    // Even simpler: compute fit cleanly in JS OR reuse `fit` + `fitWithMmproj`? Wait: if `fit` = no_mmproj and `fitWithMmproj` = with_mmproj, OR if we put `fit` = active default (`with_mmproj`) and compute dynamic fallback in JS too — actually setting `fit = fit_no_mm` vs `fit_w_mm` in Rust: wait, existing consumers check `q.fit` as accurate active fit! So keep `q.fit` = realistic default (`fit_w_mm`), AND when user unchecks `#chkIncludeMmproj`, UI can check `(q.sizeGB * 1.14).max(1.4)` against `repo.vramTotalGB` live, OR even better keep `q.fit` = `fit_w_mm` as required by Step 4!

    let has_practical_fitting = scored
        .iter()
        .any(|s| !s.is_extreme_secondary && s.group.fit != "too_large");

    if !has_practical_fitting {
        // Don't hide options in secondary if nothing else fits on user's machine!
        for s in &mut scored {
            if s.q_rank >= 2 {
                s.group.secondary = false;
            }
        }
    }

    // Choose single #1 best pick that fits in GPU+RAM, preferring practical non-secondary quants first
    let best_non_sec = scored
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.group.secondary && s.group.fit != "too_large" && s.group.fits_disk)
        .max_by_key(|(_, s)| s.pick_score);
    let best_fallback = if best_non_sec.is_none() {
        scored
            .iter()
            .enumerate()
            .filter(|(_, s)| s.group.fit != "too_large" && s.group.fits_disk)
            .max_by_key(|(_, s)| s.pick_score)
    } else {
        None
    };
    if let Some((best_idx, _)) = best_non_sec.or(best_fallback) {
        scored[best_idx].group.is_best_pick = true;
        scored[best_idx].group.recommended = true;
    }

    scored.sort_by(|a, b| {
        a.group
            .secondary
            .cmp(&b.group.secondary)
            .then_with(|| b.group.is_best_pick.cmp(&a.group.is_best_pick))
            .then_with(|| fit_rank(&a.group.fit).cmp(&fit_rank(&b.group.fit)))
            .then_with(|| b.q_rank.cmp(&a.q_rank))
            .then_with(|| a.group.total_bytes.cmp(&b.group.total_bytes))
    });

    let quants = scored.into_iter().map(|s| s.group).collect();

    RepoDetail {
        ok: true,
        error: String::new(),
        compat_warning,
        url: format!("https://huggingface.co/{}", meta.id),
        id: meta.id,
        downloads: meta.downloads,
        likes: meta.likes,
        pipeline_tag: meta.pipeline_tag,
        gated: is_gated(&meta.gated),
        vram_total_gb: round1(vram_gb),
        ram_total_gb: round1(ram_gb),
        disk_free_gb: disk.disk_free_gb,
        mmproj: mmprojs,
        drafts,
        quants,
    }
}

fn is_exact_local_file_installed(model_dir: &str, file_name: &str, expected_size: u64) -> bool {
    let lp = Path::new(model_dir).join(file_name);
    let part_p = Path::new(model_dir).join(format!("{file_name}.part"));
    match fs::metadata(&lp) {
        Ok(m) if !m.is_dir() && !part_p.exists() => {
            expected_size == 0 || m.len().abs_diff(expected_size) <= 1_048_576
        }
        _ => false,
    }
}

pub fn resolve_mmproj_save_name(
    model_dir: &str,
    orig_file_name: &str,
    repo_slug: &str,
    size: u64,
) -> (String, bool) {
    let existing = Path::new(model_dir).join(orig_file_name);
    if let Ok(info) = fs::metadata(&existing) {
        if size > 0 && info.len().abs_diff(size) <= 64 {
            return (orig_file_name.to_string(), true);
        }
    }
    let low = orig_file_name.to_lowercase();
    let is_generic = matches!(
        low.as_str(),
        "mmproj-f16.gguf" | "mmproj-bf16.gguf" | "mmproj-f32.gguf" | "mmproj-q8_0.gguf"
    );
    if is_generic || existing.exists() {
        let stem = orig_file_name
            .strip_suffix(".gguf")
            .unwrap_or(orig_file_name);
        let save_as = if repo_slug.is_empty() {
            orig_file_name.to_string()
        } else {
            format!("{stem}-{repo_slug}.gguf")
        };
        let alt = Path::new(model_dir).join(&save_as);
        if let Ok(alt_info) = fs::metadata(&alt) {
            if size > 0 && alt_info.len().abs_diff(size) <= 64 {
                return (save_as, true);
            }
        }
        return (save_as, false);
    }
    (orig_file_name.to_string(), false)
}

pub fn build_download_url(repo_id: &str, repo_path: &str) -> String {
    let segs: Vec<String> = repo_path
        .trim_start_matches('/')
        .split('/')
        .map(|s| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string())
        .collect();
    format!(
        "https://huggingface.co/{repo_id}/resolve/main/{}?download=true",
        segs.join("/")
    )
}

fn mm_priority(fn_name: &str) -> u8 {
    let u = fn_name.to_uppercase();
    if u.contains("F16") && !u.contains("BF16") {
        0
    } else if u.contains("BF16") {
        1
    } else {
        2
    }
}

/* ---------- High-Speed Parallel-Range & Resumable Multi-File Download Manager ---------- */

#[derive(Debug, Clone)]
pub struct DownloadFile {
    pub url: String,
    pub dest_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub downloaded_bytes: u64,
    pub done: bool,
}

pub struct DownloadJob {
    pub id: String,
    pub repo_id: String,
    pub title: String,
    pub quant: String,
    pub status: String,
    pub error: String,
    pub files: Vec<DownloadFile>,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub speed_mbps: f64,
    pub eta_sec: i64,
    pub current_idx: usize,
    pub pause_requested: bool,
    pub cancel_requested: bool,
    pub cancel_tx: Option<watch::Sender<bool>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadJobView {
    pub id: String,
    #[serde(rename = "repoId")]
    pub repo_id: String,
    pub title: String,
    pub quant: String,
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub progress_pct: f64,
    #[serde(rename = "speedMBps")]
    pub speed_mbps: f64,
    pub eta_sec: i64,
    pub current_file: usize,
    pub total_files: usize,
    pub current_file_name: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadsSummary {
    pub active_count: usize,
    #[serde(rename = "speedMBps")]
    pub speed_mbps: f64,
    pub progress_pct: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub active_title: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ParallelChunksState {
    total_bytes: u64,
    chunk_size: u64,
    done: BTreeSet<usize>,
}

struct DmState {
    jobs: Vec<DownloadJob>,
    token: String,
    stopped: bool,
}

pub struct DownloadManager {
    inner: Mutex<DmState>,
    notify: Notify,
    client: reqwest::Client,
}

impl DownloadManager {
    pub fn new(token: String) -> Arc<Self> {
        let client = reqwest::Client::builder()
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .connect_timeout(Duration::from_secs(20))
            .redirect(Policy::none())
            .build()
            .unwrap();
        let dm = Arc::new(Self {
            inner: Mutex::new(DmState {
                jobs: Vec::new(),
                token,
                stopped: false,
            }),
            notify: Notify::new(),
            client,
        });
        let bg = Arc::clone(&dm);
        tokio::spawn(async move { bg.worker_loop().await });
        dm
    }

    pub fn set_token(&self, t: &str) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .token = t.trim().to_string();
    }

    pub fn stop(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.stopped {
            return;
        }
        g.stopped = true;
        for j in &mut g.jobs {
            j.pause_requested = true;
            if let Some(ref tx) = j.cancel_tx {
                let _ = tx.send(true);
            }
        }
        self.notify.notify_one();
    }

    pub fn enqueue(
        &self,
        repo_id: String,
        title: String,
        quant: String,
        files: Vec<DownloadFile>,
    ) -> String {
        let first_dest = files.first().map(|f| f.dest_path.clone()).unwrap_or_default();
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let same_job = |j: &DownloadJob| -> bool {
            (j.repo_id == repo_id && j.quant == quant)
                || (!first_dest.is_empty()
                    && j.files
                        .first()
                        .map(|f| f.dest_path.eq_ignore_ascii_case(&first_dest))
                        .unwrap_or(false))
        };

        if let Some(existing) = g
            .jobs
            .iter_mut()
            .find(|j| same_job(j) && (j.status == "downloading" || j.status == "queued" || j.status == "paused"))
        {
            if existing.status == "paused" {
                existing.pause_requested = false;
                existing.cancel_requested = false;
                existing.error.clear();
                existing.status = "queued".into();
                let id = existing.id.clone();
                drop(g);
                self.notify.notify_one();
                return id;
            }
            return existing.id.clone();
        }

        // Replace stale failed/cancelled jobs for the exact same asset so retries don't stack duplicates.
        g.jobs
            .retain(|j| !(same_job(j) && (j.status == "error" || j.status == "cancelled")));

        let tot: u64 = files.iter().map(|f| f.size_bytes).sum();
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| (d.as_nanos() & 0xFFFF_FFFF) as u32)
            .unwrap_or(1);
        let id = format!("dl-{ns:x}");
        let job = DownloadJob {
            id: id.clone(),
            repo_id,
            title,
            quant,
            status: "queued".into(),
            error: String::new(),
            files,
            total_bytes: tot,
            downloaded_bytes: 0,
            speed_mbps: 0.0,
            eta_sec: 0,
            current_idx: 0,
            pause_requested: false,
            cancel_requested: false,
            cancel_tx: None,
        };
        g.jobs.insert(0, job);
        if g.jobs.len() > 24 {
            g.jobs.truncate(24);
        }
        drop(g);
        self.notify.notify_one();
        id
    }

    pub fn is_part_file_active(&self, full_path: &str) -> bool {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for j in &g.jobs {
            if j.status != "downloading" && j.status != "queued" && j.status != "paused" {
                continue;
            }
            for f in &j.files {
                if format!("{}.part", f.dest_path).eq_ignore_ascii_case(full_path) {
                    return true;
                }
            }
        }
        false
    }

    pub fn action(&self, job_id: &str, act: &str) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if act == "clear" {
            g.jobs
                .retain(|j| j.status != "completed" && j.status != "cancelled" && j.status != "error");
            return true;
        }
        let Some(target) = g.jobs.iter_mut().find(|j| j.id == job_id) else {
            return false;
        };
        match act {
            "pause" => {
                target.pause_requested = true;
                if target.status == "queued" {
                    target.status = "paused".into();
                }
                if let Some(ref tx) = target.cancel_tx {
                    let _ = tx.send(true);
                }
            }
            "resume" => {
                if target.status == "paused" || target.status == "error" {
                    target.pause_requested = false;
                    target.cancel_requested = false;
                    target.error.clear();
                    target.status = "queued".into();
                    self.notify.notify_one();
                }
            }
            "cancel" => {
                target.cancel_requested = true;
                target.pause_requested = false;
                if target.status != "downloading" {
                    target.status = "cancelled".into();
                    cleanup_parts(target);
                }
                if let Some(ref tx) = target.cancel_tx {
                    let _ = tx.send(true);
                }
            }
            _ => {}
        }
        true
    }

    pub fn list(&self) -> Vec<DownloadJobView> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.jobs
            .iter()
            .map(|j| {
                let pct = if j.total_bytes > 0 {
                    ((100.0 * j.downloaded_bytes as f64 / j.total_bytes as f64) * 10.0).round()
                        / 10.0
                } else {
                    0.0
                }
                .min(100.0);
                let cur_name = j
                    .files
                    .get(j.current_idx)
                    .map(|f| f.file_name.clone())
                    .unwrap_or_default();
                let cur_num = (j.current_idx + 1).min(j.files.len());
                DownloadJobView {
                    id: j.id.clone(),
                    repo_id: j.repo_id.clone(),
                    title: j.title.clone(),
                    quant: j.quant.clone(),
                    status: j.status.clone(),
                    error: j.error.clone(),
                    total_bytes: j.total_bytes,
                    downloaded_bytes: j.downloaded_bytes,
                    progress_pct: pct,
                    speed_mbps: round2(j.speed_mbps),
                    eta_sec: j.eta_sec,
                    current_file: cur_num,
                    total_files: j.files.len(),
                    current_file_name: cur_name,
                }
            })
            .collect()
    }

    pub fn summary(&self) -> DownloadsSummary {
        let jobs = self.list();
        let mut sum = DownloadsSummary::default();
        let mut cur: Option<&DownloadJobView> = None;
        for j in &jobs {
            if j.status == "downloading" || j.status == "queued" {
                sum.active_count += 1;
                if cur.is_none() || (cur.unwrap().status != "downloading" && j.status == "downloading") {
                    cur = Some(j);
                }
            }
        }
        if let Some(c) = cur {
            sum.speed_mbps = c.speed_mbps;
            sum.progress_pct = c.progress_pct;
            sum.active_title = c.title.clone();
        }
        sum
    }

    async fn worker_loop(self: Arc<Self>) {
        loop {
            let next_id: Option<String> = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if g.stopped {
                    return;
                }
                let found = g.jobs.iter_mut().rev().find(|j| j.status == "queued");
                if let Some(j) = found {
                    j.status = "downloading".into();
                    j.error.clear();
                    Some(j.id.clone())
                } else {
                    None
                }
            };
            if let Some(id) = next_id {
                self.run_job(&id).await;
            } else {
                tokio::select! {
                    _ = self.notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            }
        }
    }

    async fn run_job(&self, job_id: &str) {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (token, files_len) = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let tok = g.token.clone();
            let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) else {
                return;
            };
            j.cancel_tx = Some(cancel_tx);
            (tok, j.files.len())
        };

        let mut run_err: Option<String> = None;
        for idx in 0..files_len {
            let (stop_now, item_url, dest_path, mut size_bytes) = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let stopped = g.stopped;
                let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) else {
                    return;
                };
                j.current_idx = idx;
                let stop = stopped || j.pause_requested || j.cancel_requested;
                (
                    stop,
                    j.files[idx].url.clone(),
                    j.files[idx].dest_path.clone(),
                    j.files[idx].size_bytes,
                )
            };
            if stop_now {
                break;
            }
            if let Some(parent) = Path::new(&dest_path).parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(info) = fs::metadata(&dest_path) {
                if ((size_bytes > 0 && info.len() == size_bytes) || (size_bytes == 0 && info.len() > 1024))
                    && verify_downloaded_model_file(&dest_path, &dest_path).is_ok()
                {
                    let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                        j.files[idx].size_bytes = info.len();
                        j.files[idx].downloaded_bytes = info.len();
                        j.files[idx].done = true;
                        recalc_job_totals(j);
                    }
                    continue;
                }
            }

            let part_path = format!("{dest_path}.part");
            let chunks_meta_path = format!("{part_path}.chunks");

            // Probe redirect target & range support when total size is large
            let mut probed_total_len: u64 = 0;
            let can_parallel = if size_bytes >= PARALLEL_THRESHOLD_BYTES || fs::metadata(&chunks_meta_path).is_ok() {
                match resolve_final_url(&self.client, &item_url, &token).await {
                    Ok((final_url, send_auth)) => {
                        match probe_range_support(&self.client, &final_url, if send_auth { &token } else { "" }).await {
                            Ok((supports_range, probed_len)) => {
                                if probed_len > 0 {
                                    probed_total_len = probed_len;
                                    size_bytes = probed_len;
                                    let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                                    if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                                        j.files[idx].size_bytes = probed_len;
                                        recalc_job_totals(j);
                                    }
                                }
                                if supports_range && size_bytes >= PARALLEL_THRESHOLD_BYTES {
                                    Some((final_url, if send_auth { token.clone() } else { String::new() }, size_bytes))
                                } else {
                                    None
                                }
                            }
                            Err(_) => None,
                        }
                    }
                    Err(_) => None,
                }
            } else {
                None
            };

            if probed_total_len > 0 {
                if let Ok(info) = fs::metadata(&dest_path) {
                    if info.len() == probed_total_len
                        && verify_downloaded_model_file(&dest_path, &dest_path).is_ok()
                    {
                        let _ = fs::remove_file(&part_path);
                        let _ = fs::remove_file(&chunks_meta_path);
                        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                            j.files[idx].size_bytes = info.len();
                            j.files[idx].downloaded_bytes = info.len();
                            j.files[idx].done = true;
                            recalc_job_totals(j);
                        }
                        continue;
                    }
                }
            }

            if let Some((final_url, dl_tok, total_sz)) = can_parallel {
                if let Err(err) = self
                    .download_parallel_ranges(
                        job_id,
                        idx,
                        &final_url,
                        &dl_tok,
                        &part_path,
                        &chunks_meta_path,
                        total_sz,
                        cancel_rx.clone(),
                    )
                    .await
                {
                    run_err = Some(err);
                }
            } else {
                let _ = fs::remove_file(&chunks_meta_path);
                if let Err(err) = self
                    .download_single_stream(
                        job_id,
                        idx,
                        &item_url,
                        &token,
                        &part_path,
                        size_bytes,
                        cancel_rx.clone(),
                    )
                    .await
                {
                    run_err = Some(err);
                }
            }

            let interrupted = {
                let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let stopped = g.stopped;
                if let Some(j) = g.jobs.iter().find(|j| j.id == job_id) {
                    stopped || j.pause_requested || j.cancel_requested
                } else {
                    true
                }
            };
            if interrupted || run_err.is_some() {
                break;
            }
            if let Err(err_msg) = verify_downloaded_model_file(&part_path, &dest_path) {
                let _ = fs::remove_file(&part_path);
                let _ = fs::remove_file(&chunks_meta_path);
                run_err = Some(err_msg);
                break;
            }
            let _ = fs::remove_file(&chunks_meta_path);
            let _ = fs::remove_file(&dest_path);
            if let Err(e) = fs::rename(&part_path, &dest_path) {
                run_err = Some(e.to_string());
                break;
            }
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                j.files[idx].done = true;
                if j.files[idx].size_bytes > 0 {
                    j.files[idx].downloaded_bytes = j.files[idx].size_bytes;
                }
                recalc_job_totals(j);
            }
        }

        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let stopped = g.stopped;
        if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
            j.cancel_tx = None;
            j.speed_mbps = 0.0;
            j.eta_sec = 0;
            if j.cancel_requested {
                j.status = "cancelled".into();
                cleanup_parts(j);
            } else if j.pause_requested || stopped {
                j.status = "paused".into();
            } else if let Some(err) = run_err {
                j.status = "error".into();
                j.error = err;
            } else {
                j.status = "completed".into();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_parallel_ranges(
        &self,
        job_id: &str,
        idx: usize,
        final_url: &str,
        token: &str,
        part_path: &str,
        chunks_meta_path: &str,
        total_sz: u64,
        cancel_rx: watch::Receiver<bool>,
    ) -> Result<(), String> {
        let chunk_sz = PARALLEL_CHUNK_BYTES;
        let num_chunks = total_sz.div_ceil(chunk_sz) as usize;

        let mut cstate = if let Ok(raw) = fs::read_to_string(chunks_meta_path) {
            serde_json::from_str::<ParallelChunksState>(&raw)
                .ok()
                .filter(|c| c.total_bytes == total_sz && c.chunk_size == chunk_sz)
                .unwrap_or_default()
        } else {
            ParallelChunksState::default()
        };
        if cstate.total_bytes != total_sz || !Path::new(part_path).is_file() {
            cstate = ParallelChunksState {
                total_bytes: total_sz,
                chunk_size: chunk_sz,
                done: BTreeSet::new(),
            };
        }

        let f_handle = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .read(true)
            .truncate(false)
            .open(part_path)
            .map_err(|e| e.to_string())?;
        if f_handle.metadata().map(|m| m.len()).unwrap_or(0) != total_sz {
            f_handle.set_len(total_sz).map_err(|e| e.to_string())?;
        }
        let shared_file = Arc::new(f_handle);

        let initial_done_bytes: u64 = cstate
            .done
            .iter()
            .map(|&ci| chunk_len(ci, total_sz, chunk_sz))
            .sum();

        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                j.files[idx].size_bytes = total_sz;
                j.files[idx].downloaded_bytes = initial_done_bytes;
                recalc_job_totals(j);
            }
        }

        let pending: Vec<usize> = (0..num_chunks)
            .filter(|c| !cstate.done.contains(c))
            .collect();
        if pending.is_empty() {
            return Ok(());
        }

        let pending = Arc::new(pending);
        let next_pos = Arc::new(AtomicUsize::new(0));
        let done_set = Arc::new(Mutex::new(cstate));
        let bytes_counter = Arc::new(AtomicU64::new(initial_done_bytes));
        let err_flag = Arc::new(Mutex::new(None::<String>));
        let abort_flag = Arc::new(AtomicBool::new(false));

        let mut handles = Vec::with_capacity(PARALLEL_WORKERS);
        for _ in 0..PARALLEL_WORKERS {
            let cli = self.client.clone();
            let url = final_url.to_string();
            let tok = token.to_string();
            let pend = Arc::clone(&pending);
            let pos = Arc::clone(&next_pos);
            let ds = Arc::clone(&done_set);
            let bc = Arc::clone(&bytes_counter);
            let ef = Arc::clone(&err_flag);
            let af = Arc::clone(&abort_flag);
            let sf = Arc::clone(&shared_file);
            let mut crx = cancel_rx.clone();

            handles.push(tokio::spawn(async move {
                loop {
                    if *crx.borrow() || af.load(Ordering::Relaxed) {
                        break;
                    }
                    let wi = pos.fetch_add(1, Ordering::Relaxed);
                    if wi >= pend.len() {
                        break;
                    }
                    let ci = pend[wi];
                    let start = (ci as u64) * chunk_sz;
                    let len = chunk_len(ci, total_sz, chunk_sz);
                    let end = start + len - 1;

                    let mut req = cli
                        .get(&url)
                        .header("User-Agent", "ForgeLlamaStudio/2.1")
                        .header("Range", format!("bytes={start}-{end}"));
                    if !tok.is_empty() {
                        req = req.header("Authorization", format!("Bearer {tok}"));
                    }
                    let resp = tokio::select! {
                        r = req.send() => r,
                        _ = crx.changed() => break,
                    };
                    let resp = match resp {
                        Ok(r) => r,
                        Err(e) => {
                            *ef.lock().unwrap_or_else(|x| x.into_inner()) = Some(e.to_string());
                            af.store(true, Ordering::Relaxed);
                            break;
                        }
                    };
                    if resp.status().as_u16() != 206 {
                        *ef.lock().unwrap_or_else(|x| x.into_inner()) = Some(format!(
                            "unexpected HTTP {} on range chunk",
                            resp.status().as_u16()
                        ));
                        af.store(true, Ordering::Relaxed);
                        break;
                    }

                    let mut offset = start;
                    let mut stream = resp.bytes_stream();
                    let mut failed = false;
                    while let Some(item) = tokio::select! {
                        it = stream.next() => it,
                        _ = crx.changed() => None,
                    } {
                        if *crx.borrow() || af.load(Ordering::Relaxed) {
                            failed = true;
                            break;
                        }
                        let chunk = match item {
                            Ok(c) => c,
                            Err(e) => {
                                *ef.lock().unwrap_or_else(|x| x.into_inner()) = Some(e.to_string());
                                af.store(true, Ordering::Relaxed);
                                failed = true;
                                break;
                            }
                        };
                        let sf_c = Arc::clone(&sf);
                        let chunk_vec = chunk.to_vec();
                        let write_off = offset;
                        let wr = tokio::task::spawn_blocking(move || {
                            write_all_at(&sf_c, &chunk_vec, write_off)
                        })
                        .await
                        .map_err(|e| std::io::Error::other(e.to_string()))
                        .and_then(|r| r);

                        if let Err(e) = wr {
                            *ef.lock().unwrap_or_else(|x| x.into_inner()) = Some(e.to_string());
                            af.store(true, Ordering::Relaxed);
                            failed = true;
                            break;
                        }
                        offset += chunk.len() as u64;
                        bc.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                    }

                    if failed || *crx.borrow() || offset < start + len {
                        break;
                    }
                    ds.lock().unwrap_or_else(|x| x.into_inner()).done.insert(ci);
                }
            }));
        }

        // Progress reporter & periodic chunk-state flush
        let mut prev_bytes = initial_done_bytes;
        let mut last_tick = Instant::now();
        let mut last_save = Instant::now();

        loop {
            if *cancel_rx.borrow() || abort_flag.load(Ordering::Relaxed) {
                break;
            }
            let all_finished = handles.iter().all(|h| h.is_finished());
            let cur_bytes = bytes_counter.load(Ordering::Relaxed).min(total_sz);
            let dt = last_tick.elapsed();
            if dt >= Duration::from_millis(220) || all_finished {
                let delta = cur_bytes.saturating_sub(prev_bytes);
                prev_bytes = cur_bytes;
                let inst_mbps = if dt.as_secs_f64() > 0.01 {
                    (delta as f64 / 1_048_576.0) / dt.as_secs_f64()
                } else {
                    0.0
                };
                last_tick = Instant::now();
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                    j.files[idx].downloaded_bytes = cur_bytes;
                    recalc_job_totals(j);
                    if j.speed_mbps <= 0.0 {
                        j.speed_mbps = inst_mbps;
                    } else if inst_mbps > 0.0 {
                        j.speed_mbps = j.speed_mbps * 0.65 + inst_mbps * 0.35;
                    }
                    let rem = j.total_bytes.saturating_sub(j.downloaded_bytes);
                    if j.speed_mbps > 0.05 && rem > 0 {
                        j.eta_sec = ((rem as f64) / (j.speed_mbps * 1_048_576.0)) as i64;
                    } else {
                        j.eta_sec = 0;
                    }
                }
            }
            if last_save.elapsed() >= Duration::from_secs(1) {
                last_save = Instant::now();
                if let Ok(json_s) = serde_json::to_string(&*done_set.lock().unwrap_or_else(|x| x.into_inner())) {
                    let _ = fs::write(chunks_meta_path, json_s);
                }
            }
            if all_finished {
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }

        for h in handles {
            let _ = h.await;
        }
        let _ = shared_file.sync_data();
        if let Ok(json_s) = serde_json::to_string(&*done_set.lock().unwrap_or_else(|x| x.into_inner())) {
            let _ = fs::write(chunks_meta_path, json_s);
        }

        let cur_bytes = bytes_counter.load(Ordering::Relaxed).min(total_sz);
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                j.files[idx].downloaded_bytes = cur_bytes;
                recalc_job_totals(j);
            }
        }

        if let Some(err) = err_flag.lock().unwrap_or_else(|x| x.into_inner()).take() {
            return Err(err);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_single_stream(
        &self,
        job_id: &str,
        idx: usize,
        item_url: &str,
        token: &str,
        part_path: &str,
        mut size_bytes: u64,
        cancel_rx: watch::Receiver<bool>,
    ) -> Result<(), String> {
        let mut resume_from: u64 = 0;
        if let Ok(info) = fs::metadata(part_path) {
            if size_bytes > 0 && info.len() >= size_bytes {
                let _ = fs::remove_file(part_path);
            } else {
                resume_from = info.len();
            }
        }

        let resp = fetch_with_hf_redirect(&self.client, item_url, token, resume_from).await?;
        let status_u16 = resp.status().as_u16();
        if status_u16 == 401 || status_u16 == 403 {
            return Err(format!(
                "access denied (HTTP {status_u16}) — this repo may be gated; add your Hugging Face token"
            ));
        }
        if status_u16 != 200 && status_u16 != 206 {
            return Err(format!("unexpected HTTP {status_u16} from Hugging Face"));
        }

        let is_partial = status_u16 == 206;
        let content_len = resp.content_length().unwrap_or(0);
        if is_partial {
            if size_bytes == 0 && content_len > 0 {
                size_bytes = resume_from + content_len;
            }
        } else {
            resume_from = 0;
            if content_len > 0 {
                size_bytes = content_len;
            }
        }

        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                j.files[idx].size_bytes = size_bytes;
                j.files[idx].downloaded_bytes = resume_from;
                recalc_job_totals(j);
            }
        }

        let open_res = if is_partial {
            tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(part_path)
                .await
        } else {
            tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(part_path)
                .await
        };
        let mut out_file = open_res.map_err(|e| e.to_string())?;
        if is_partial {
            let _ = out_file.seek(std::io::SeekFrom::Start(resume_from)).await;
        }
        let mut writer = BufWriter::with_capacity(2 * 1024 * 1024, out_file);

        let mut stream = resp.bytes_stream();
        let mut win_bytes: u64 = 0;
        let mut last_tick = Instant::now();
        let mut stream_err: Option<String> = None;

        while let Some(item) = stream.next().await {
            if *cancel_rx.borrow() {
                break;
            }
            let chunk = match item {
                Ok(c) => c,
                Err(e) => {
                    stream_err = Some(e.to_string());
                    break;
                }
            };
            if let Err(e) = writer.write_all(&chunk).await {
                stream_err = Some(e.to_string());
                break;
            }
            resume_from += chunk.len() as u64;
            win_bytes += chunk.len() as u64;
            let dt = last_tick.elapsed();
            if dt >= Duration::from_millis(250) {
                let inst_mbps = (win_bytes as f64 / 1_048_576.0) / dt.as_secs_f64();
                win_bytes = 0;
                last_tick = Instant::now();
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                    j.files[idx].downloaded_bytes = resume_from;
                    recalc_job_totals(j);
                    if j.speed_mbps <= 0.0 {
                        j.speed_mbps = inst_mbps;
                    } else {
                        j.speed_mbps = j.speed_mbps * 0.65 + inst_mbps * 0.35;
                    }
                    let rem = j.total_bytes.saturating_sub(j.downloaded_bytes);
                    if j.speed_mbps > 0.05 && rem > 0 {
                        j.eta_sec = ((rem as f64) / (j.speed_mbps * 1_048_576.0)) as i64;
                    } else {
                        j.eta_sec = 0;
                    }
                }
            }
        }
        let _ = writer.flush().await;
        let inner_file = writer.into_inner();
        let _ = inner_file.sync_data().await;
        drop(inner_file);

        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
            j.files[idx].downloaded_bytes = resume_from;
            recalc_job_totals(j);
        }
        if let Some(e) = stream_err {
            return Err(e);
        }
        Ok(())
    }
}

fn chunk_len(ci: usize, total_sz: u64, chunk_sz: u64) -> u64 {
    let start = (ci as u64) * chunk_sz;
    total_sz.saturating_sub(start).min(chunk_sz)
}

#[cfg(windows)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_write(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "zero bytes written",
            ));
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !buf.is_empty() {
        let n = file.write_at(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "zero bytes written",
            ));
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

async fn resolve_final_url(
    client: &reqwest::Client,
    url_str: &str,
    token: &str,
) -> Result<(String, bool), String> {
    let mut cur = url_str.to_string();
    for _ in 0..10 {
        let on_hf = cur.to_lowercase().contains("huggingface.co");
        let mut req = client.head(&cur).header("User-Agent", "ForgeLlamaStudio/2.1");
        if !token.is_empty() && on_hf {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if resp.status().is_redirection() {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "redirect missing Location header".to_string())?;
            cur = if loc.starts_with("http://") || loc.starts_with("https://") {
                loc.to_string()
            } else {
                let base = reqwest::Url::parse(&cur).map_err(|e| e.to_string())?;
                base.join(loc).map_err(|e| e.to_string())?.to_string()
            };
            continue;
        }
        return Ok((cur.clone(), cur.to_lowercase().contains("huggingface.co")));
    }
    Err("too many redirects".into())
}

async fn probe_range_support(
    client: &reqwest::Client,
    url: &str,
    token: &str,
) -> Result<(bool, u64), String> {
    let mut req = client.head(url).header("User-Agent", "ForgeLlamaStudio/2.1");
    if !token.is_empty() {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if resp.status().is_success() {
        let hdr_len = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .or_else(|| resp.headers().get("x-linked-size"))
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let len = if hdr_len > 0 {
            hdr_len
        } else {
            resp.content_length().unwrap_or(0)
        };
        let ar = resp
            .headers()
            .get(reqwest::header::ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_ascii_lowercase().contains("bytes"))
            .unwrap_or(false);
        return Ok((ar, len));
    }
    Ok((false, 0))
}

async fn fetch_with_hf_redirect(
    client: &reqwest::Client,
    url_str: &str,
    token: &str,
    resume_from: u64,
) -> Result<reqwest::Response, String> {
    let mut cur = url_str.to_string();
    for _ in 0..10 {
        let mut req = client.get(&cur).header("User-Agent", "ForgeLlamaStudio/2.1");
        if !token.is_empty() && cur.to_lowercase().contains("huggingface.co") {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        if resume_from > 0 {
            req = req.header("Range", format!("bytes={resume_from}-"));
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if resp.status().is_redirection() {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "redirect missing Location header".to_string())?;
            cur = if loc.starts_with("http://") || loc.starts_with("https://") {
                loc.to_string()
            } else {
                let base = reqwest::Url::parse(&cur).map_err(|e| e.to_string())?;
                base.join(loc).map_err(|e| e.to_string())?.to_string()
            };
            continue;
        }
        return Ok(resp);
    }
    Err("too many redirects".into())
}

fn recalc_job_totals(job: &mut DownloadJob) {
    let mut tot = 0u64;
    let mut dl = 0u64;
    for f in &job.files {
        tot += f.size_bytes;
        dl += f.downloaded_bytes;
    }
    if tot > 0 {
        job.total_bytes = tot;
    }
    job.downloaded_bytes = dl;
}

fn cleanup_parts(job: &DownloadJob) {
    for f in &job.files {
        let _ = fs::remove_file(format!("{}.part", f.dest_path));
        let _ = fs::remove_file(format!("{}.part.chunks", f.dest_path));
    }
}

fn verify_gguf_magic(path: &str) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && &magic == b"GGUF"
}

fn verify_safetensors_header(path: &str) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let Ok(meta) = f.metadata() else {
        return false;
    };
    let file_len = meta.len();
    if file_len < 16 {
        return false;
    }
    let mut head = [0u8; 64];
    let n = f.read(&mut head).unwrap_or(0);
    if n < 10 {
        return false;
    }
    let header_len = u64::from_le_bytes(head[0..8].try_into().unwrap());
    let Some(header_end) = header_len.checked_add(8) else {
        return false;
    };
    if header_len < 2 || header_len > 100_000_000 || header_end > file_len {
        return false;
    }
    let first_non_ws = head[8..n].iter().copied().find(|b| !b.is_ascii_whitespace());
    if first_non_ws != Some(b'{') {
        return false;
    }
    let tail_start = header_end.saturating_sub(64).max(8);
    let tail_len = (header_end - tail_start) as usize;
    if f.seek(SeekFrom::Start(tail_start)).is_err() {
        return false;
    }
    let mut tail = vec![0u8; tail_len];
    if f.read_exact(&mut tail).is_err() {
        return false;
    }
    let last_non_ws = tail.iter().rev().copied().find(|b| !b.is_ascii_whitespace());
    last_non_ws == Some(b'}')
}

pub(crate) fn verify_downloaded_model_file(part_path: &str, dest_path: &str) -> Result<(), String> {
    let lower = dest_path.to_ascii_lowercase();
    if lower.ends_with(".gguf") {
        if verify_gguf_magic(part_path) {
            return Ok(());
        }
        return Err(
            "downloaded file is not a valid GGUF binary (check repo permissions or HF token)".into(),
        );
    }
    if lower.ends_with(".safetensors") {
        if verify_safetensors_header(part_path) {
            return Ok(());
        }
        return Err(
            "downloaded file is not a valid Safetensors binary (check repo permissions or HF token)"
                .into(),
        );
    }
    let Ok(mut f) = fs::File::open(part_path) else {
        return Err("downloaded model file is missing or unreadable".into());
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len == 0 {
        return Err("downloaded model file is empty".into());
    }
    let mut buf = [0u8; 64];
    let n = f.read(&mut buf).unwrap_or(0);
    let prefix = String::from_utf8_lossy(&buf[..n]).trim_start().to_ascii_lowercase();
    if prefix.starts_with("<!doctype")
        || prefix.starts_with("<html")
        || prefix.starts_with("<head")
        || prefix.starts_with("version https://git-lfs.github.com/spec/")
    {
        return Err("downloaded file is an HTML error page or LFS pointer instead of model binary".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{header, HeaderMap, StatusCode},
        response::Response,
        routing::get,
        Router,
    };
    use tempfile::tempdir;
    use tokio::net::TcpListener;

    #[test]
    fn test_resolve_mmproj_collision_safe_naming() {
        let dir = tempdir().unwrap();
        let dir_s = dir.path().to_str().unwrap();
        fs::write(dir.path().join("mmproj-F16.gguf"), vec![0u8; 100]).unwrap();

        let (save_same, inst_same) =
            resolve_mmproj_save_name(dir_s, "mmproj-F16.gguf", "qwen4-35b", 100);
        assert!(inst_same && save_same == "mmproj-F16.gguf");

        let (save_diff, inst_diff) =
            resolve_mmproj_save_name(dir_s, "mmproj-F16.gguf", "gemma-4-e4b", 500);
        assert!(!inst_diff && save_diff == "mmproj-F16-gemma-4-e4b.gguf");
    }

    #[test]
    fn test_inspect_repo_filters_imatrix_and_separates_dspark_drafts() {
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
        let td = tempdir().unwrap();
        let md = td.path().to_str().unwrap();
        let node = |path: &str, sz: u64| HfTreeNode {
            kind: "file".into(),
            path: path.into(),
            size: sz,
            lfs: Some(HfLfs { size: sz }),
        };

        // 1. Inkling-2-Mini: dspark-* files must move to drafts, NOT quants; best_pick cannot be 1-bit!
        let inkling = analyze_repo_tree(
            HfModelRaw {
                id: "unsloth/Inkling-2-Mini-GGUF".into(),
                pipeline_tag: "image-text-to-text".into(),
                ..Default::default()
            },
            vec![
                node("dspark/dspark-Inkling-2-Mini-BF16.gguf", 644_245_094),
                node("dspark-Inkling-2-Mini-Q8_0_Old.gguf", 397_284_475),
                node("dspark-Inkling-2-Mini-Q8_0.gguf", 504_658_657),
                node("Inkling-2-Mini-UD-IQ1_S.gguf", 7_763_153_715),
                node("Inkling-2-Mini-UD-IQ2_XXS.gguf", 8_482_560_409),
                node("Inkling-2-Mini-UD-Q4_K_M.gguf", 16_610_785_689),
                node("mmproj-F16.gguf", 644_245_094),
            ],
            md,
            &specs,
        );
        assert!(inkling.compat_warning.is_empty());
        assert_eq!(inkling.drafts.len(), 3);
        assert_eq!(inkling.drafts[0].file_name, "dspark-Inkling-2-Mini-Q8_0.gguf");
        assert!(inkling.quants.iter().all(|q| !q.display_name.contains("dspark")));
        let best = inkling.quants.iter().find(|q| q.is_best_pick).unwrap();
        assert!(!best.secondary);
        assert_eq!(best.quant, "UD-Q4_K_M");
        assert_eq!(inkling.quants[0].quant, "UD-Q4_K_M");
        assert!(!best.fit_no_mmproj.is_empty());
        assert!(!best.fit_label_no_mmproj.is_empty());
        assert!(inkling
            .quants
            .iter()
            .find(|q| q.quant == "UD-IQ1_S")
            .unwrap()
            .secondary);

        // 2. Qwen3.8-27B: imatrix_unsloth dropped, MTP in drafts, 6.71GB+mmproj does NOT falsely claim Full GPU on 8GB!
        let qwen38 = analyze_repo_tree(
            HfModelRaw {
                id: "unsloth/Qwen3.8-27B-GGUF".into(),
                pipeline_tag: "image-text-to-text".into(),
                ..Default::default()
            },
            vec![
                node("imatrix_unsloth.gguf", 10_485_760),
                node("MTP/mtp-Qwen3.8-27B-Q4_0.gguf", 1_374_389_534),
                node("Qwen3.8-27B-UD-IQ1_S.gguf", 6_195_490_324),
                node("Qwen3.8-27B-UD-IQ2_XXS.gguf", 7_204_807_639),
                node("Qwen3.8-27B-Q4_K_M.gguf", 16_567_835_033),
                node("mmproj-F16.gguf", 927_570_329),
            ],
            md,
            &specs,
        );
        assert!(qwen38.quants.iter().all(|q| !q.display_name.contains("imatrix")));
        assert_eq!(qwen38.drafts.len(), 1);
        assert_eq!(qwen38.drafts[0].spec_type, "draft-mtp");
        let i2xxs = qwen38.quants.iter().find(|q| q.quant == "UD-IQ2_XXS").unwrap();
        assert_ne!(i2xxs.fit_with_mmproj, "gpu");
        assert_eq!(qwen38.quants.iter().find(|q| q.is_best_pick).unwrap().quant, "Q4_K_M");
    }

    #[tokio::test]
    async fn test_parallel_range_download_and_resume() {
        // Serve a synthetic 70 MiB GGUF-prefixed payload over HTTP supporting HEAD + Range 206
        let payload_len = (70 * 1024 * 1024) + 12345usize;
        let mut data = vec![0xABu8; payload_len];
        data[..4].copy_from_slice(b"GGUF");
        for (i, b) in data[4..].iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        let shared_data = Arc::new(data);

        let app = Router::new().route(
            "/test.gguf",
            get({
                let d = Arc::clone(&shared_data);
                move |headers: HeaderMap| {
                    let data = Arc::clone(&d);
                    async move {
                        let total = data.len();
                        if let Some(rng) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
                            if let Some(spec) = rng.strip_prefix("bytes=") {
                                if let Some((a_s, b_s)) = spec.split_once('-') {
                                    let start: usize = a_s.parse().unwrap_or(0);
                                    let end: usize = b_s.parse().unwrap_or(total - 1).min(total - 1);
                                    let slice = data[start..=end].to_vec();
                                    return Response::builder()
                                        .status(StatusCode::PARTIAL_CONTENT)
                                        .header(header::ACCEPT_RANGES, "bytes")
                                        .header(
                                            header::CONTENT_RANGE,
                                            format!("bytes {start}-{end}/{total}"),
                                        )
                                        .header(header::CONTENT_LENGTH, slice.len())
                                        .body(Body::from(slice))
                                        .unwrap();
                                }
                            }
                        }
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::ACCEPT_RANGES, "bytes")
                            .header(header::CONTENT_LENGTH, total)
                            .body(Body::from((*data).clone()))
                            .unwrap()
                    }
                }
            }),
        );

        let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = ln.local_addr().unwrap();
        let srv_handle = tokio::spawn(async move {
            let _ = axum::serve(ln, app).await;
        });

        let td = tempdir().unwrap();
        let dest = td.path().join("test-parallel.gguf");
        let dm = DownloadManager::new(String::new());
        let _job_id = dm.enqueue(
            "test/repo".into(),
            "Parallel Test".into(),
            "Q4_K_M".into(),
            vec![DownloadFile {
                url: format!("http://{addr}/test.gguf"),
                dest_path: dest.to_string_lossy().into_owned(),
                file_name: "test-parallel.gguf".into(),
                size_bytes: payload_len as u64,
                downloaded_bytes: 0,
                done: false,
            }],
        );

        for _ in 0..100 {
            let jobs = dm.list();
            if jobs[0].status == "completed" {
                break;
            }
            assert_ne!(jobs[0].status, "error", "err: {}", jobs[0].error);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(dm.list()[0].status, "completed");
        let written = fs::read(&dest).unwrap();
        assert_eq!(written.len(), payload_len);
        assert_eq!(&written[..4], b"GGUF");
        assert_eq!(written, *shared_data);
        assert!(!td.path().join("test-parallel.gguf.part.chunks").exists());

        dm.stop();
        srv_handle.abort();
    }

    #[test]
    fn test_verify_downloaded_model_file_gguf_and_safetensors() {
        let dir = tempdir().unwrap();

        let good_gguf = dir.path().join("model.gguf");
        fs::write(&good_gguf, b"GGUF\x03\x00\x00\x00testpayload").unwrap();
        let p_gguf = good_gguf.to_str().unwrap();
        assert!(verify_downloaded_model_file(p_gguf, p_gguf).is_ok());

        let bad_gguf = dir.path().join("bad.gguf");
        fs::write(&bad_gguf, b"<!doctype html><html>error</html>").unwrap();
        let p_bad_gguf = bad_gguf.to_str().unwrap();
        assert!(verify_downloaded_model_file(p_bad_gguf, p_bad_gguf).is_err());

        // Valid safetensors: 8-byte little-endian header_len + space-padded JSON header + tensor bytes
        let hdr = br#"{"vae.weight":{"dtype":"BF16","shape":[2],"data_offsets":[0,4]}}   "#;
        let mut st_bytes = (hdr.len() as u64).to_le_bytes().to_vec();
        st_bytes.extend_from_slice(hdr);
        st_bytes.extend_from_slice(&[0u8; 16]);
        let good_st = dir.path().join("wan2.2_vae.safetensors");
        fs::write(&good_st, &st_bytes).unwrap();
        let p_good_st = good_st.to_str().unwrap();
        assert!(verify_downloaded_model_file(p_good_st, p_good_st).is_ok());

        // HTML error masquerading as .safetensors must fail
        let html_st = dir.path().join("html_err.safetensors");
        fs::write(&html_st, b"<!DOCTYPE html><html>401 Unauthorized</html>").unwrap();
        let p_html_st = html_st.to_str().unwrap();
        assert!(verify_downloaded_model_file(p_html_st, p_html_st).is_err());

        // Git LFS pointer masquerading as .safetensors must fail
        let lfs_st = dir.path().join("lfs.safetensors");
        fs::write(
            &lfs_st,
            b"version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 123\n",
        )
        .unwrap();
        let p_lfs_st = lfs_st.to_str().unwrap();
        assert!(verify_downloaded_model_file(p_lfs_st, p_lfs_st).is_err());

        // Truncated safetensors (declared header extends beyond file length) must fail
        let mut trunc = (4096u64).to_le_bytes().to_vec();
        trunc.extend_from_slice(br#"{"a":{}}"#);
        let trunc_st = dir.path().join("trunc.safetensors");
        fs::write(&trunc_st, &trunc).unwrap();
        let p_trunc = trunc_st.to_str().unwrap();
        assert!(verify_downloaded_model_file(p_trunc, p_trunc).is_err());
    }

    #[test]
    fn test_enqueue_deduplicates_active_and_replaces_errored_jobs() {
        let dm = DownloadManager {
            inner: Mutex::new(DmState {
                jobs: Vec::new(),
                token: String::new(),
                stopped: false,
            }),
            client: reqwest::Client::new(),
            notify: Notify::new(),
        };

        let sample_files = || {
            vec![DownloadFile {
                url: "https://example.com/a.safetensors".into(),
                dest_path: "D:/models/shared/wan2.2_vae.safetensors".into(),
                file_name: "wan2.2_vae.safetensors".into(),
                size_bytes: 1_000,
                downloaded_bytes: 0,
                done: false,
            }]
        };

        let id1 = dm.enqueue(
            "video:fastwan22-5b".into(),
            "FastWan 2.2 Turbo 5B".into(),
            "3-Step Turbo".into(),
            sample_files(),
        );
        let id2 = dm.enqueue(
            "video:fastwan22-5b".into(),
            "FastWan 2.2 Turbo 5B".into(),
            "3-Step Turbo".into(),
            sample_files(),
        );
        assert_eq!(id1, id2);
        assert_eq!(dm.list().len(), 1);

        // Simulate failed download, then enqueue again -> replaces old error instead of stacking 2 cards
        {
            let mut g = dm.inner.lock().unwrap();
            g.jobs[0].status = "error".into();
            g.jobs[0].error = "network timeout".into();
        }
        let id3 = dm.enqueue(
            "video:fastwan22-5b".into(),
            "FastWan 2.2 Turbo 5B".into(),
            "3-Step Turbo".into(),
            sample_files(),
        );
        assert_ne!(id3, id1);
        let jobs = dm.list();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, id3);
        assert_eq!(jobs[0].status, "queued");
    }

    #[tokio::test]
    async fn test_probe_range_support_parses_head_content_length() {
        let app = Router::new().route(
            "/head-test.bin",
            axum::routing::head(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::CONTENT_LENGTH, "1409400960")
                    .body(Body::empty())
                    .unwrap()
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let (ar, len) = probe_range_support(&client, &format!("http://{addr}/head-test.bin"), "")
            .await
            .unwrap();
        assert!(ar);
        assert_eq!(len, 1_409_400_960);
        h.abort();
    }
}
