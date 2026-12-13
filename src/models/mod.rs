pub mod gguf;

use crate::config::{
    file_exists, normalize_flags, parse_context_from_flags, set_port_in_flags, Config,
    DEFAULT_GEMMA, DEFAULT_QWEN4_64K,
};
use crate::engine::EngineCapabilities;
use crate::optimizer::{optimize_for_model, OptimizeRequest};
use crate::platform::{get_disk_space, round2, SystemSpecs};
use chrono::{DateTime, Local};
pub use gguf::{format_context_short, inspect_gguf_header, GGUFMeta};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

fn re_shard() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.+)-(\d{5})-of-(\d{5})\.gguf$").unwrap())
}

fn re_quant() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[-_.])((?:UD-)?(?:IQ[1-4]_(?:XXS|XS|S|M|L|NL)|Q[2-8]_(?:K_(?:XXL|XL|L|M|S|P)|[01]|K))|MXFP4(?:_MOE)?|TQ[12]_0|BF16|F16|F32)(?:[-_.]|$)",
        )
        .unwrap()
    })
}

fn re_slug() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^a-z0-9]+").unwrap())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub quantization: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub architecture: String,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub max_context: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub block_count: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub expert_count: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub expert_used_count: u32,
    #[serde(rename = "kvBytesPerTokenF16", skip_serializing_if = "is_zero_u64", default)]
    pub kv_bytes_per_token_f16: u64,
    pub shard_count: usize,
    pub expected_shards: usize,
    pub complete: bool,
    pub files: Vec<String>,
    pub total_bytes: u64,
    #[serde(rename = "sizeGB")]
    pub size_gb: f64,
    pub last_modified: String,
    pub in_use: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub model_dir: String,
    pub drive: String,
    #[serde(rename = "diskFreeGB")]
    pub disk_free_gb: f64,
    #[serde(rename = "diskTotalGB")]
    pub disk_total_gb: f64,
    pub models: Vec<LocalModel>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub badge: String,
    pub context: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub max_context: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub block_count: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub expert_count: u32,
    #[serde(skip_serializing_if = "is_zero_u32", default)]
    pub expert_used_count: u32,
    #[serde(rename = "kvBytesPerTokenF16", skip_serializing_if = "is_zero_u64", default)]
    pub kv_bytes_per_token_f16: u64,
    #[serde(rename = "sizeGB")]
    pub size_gb: f64,
    pub vision: bool,
    pub flags: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub default_flags: String,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub customized: bool,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub strategy: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub optimization_note: String,
    pub available: bool,
    pub discovered: bool,
    pub primary_file: String,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}
fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

pub fn extract_quant_badge(name: &str) -> String {
    if let Some(cap) = re_quant().captures(name).and_then(|c| c.get(1)) {
        cap.as_str().to_uppercase()
    } else {
        "GGUF".to_string()
    }
}

pub fn detect_draft_spec_type(raw: &str) -> Option<&'static str> {
    let low = raw.to_lowercase();
    if low.contains("dspark") {
        Some("draft-dspark")
    } else if low.starts_with("mtp-")
        || low.contains("-mtp-")
        || low.contains("_mtp_")
        || low.contains("/mtp/")
    {
        Some("draft-mtp")
    } else if low.contains("eagle") {
        Some("draft-eagle3")
    } else if low.contains("dflash") {
        Some("draft-dflash")
    } else if low.contains("medusa") || low.starts_with("draft-") || low.contains("-draft-") {
        Some("draft-simple")
    } else {
        None
    }
}

pub fn is_auxiliary_gguf_name(raw: &str) -> bool {
    let low = raw.to_lowercase();
    low.contains("imatrix")
        || low.starts_with("lora")
        || low.contains("-lora-")
        || low.contains("adapter")
        || low.contains("tokenizer")
        || low.contains("vocab")
}

pub fn classify_gguf_kind(fn_name: &str, path: &str, meta: &GGUFMeta) -> &'static str {
    let low = fn_name.to_lowercase();
    let path_low = path.to_lowercase();
    if low.starts_with("mmproj") || low.contains("-mmproj") || low.contains("_mmproj") || meta.is_clip
    {
        return "mmproj";
    }
    if detect_draft_spec_type(&low).is_some()
        || detect_draft_spec_type(&path_low).is_some()
        || meta.is_draft
    {
        return "draft";
    }
    if is_auxiliary_gguf_name(&low)
        || is_auxiliary_gguf_name(&path_low)
        || meta.file_type_kind == "imatrix"
        || meta.file_type_kind == "adapter"
    {
        return "auxiliary";
    }
    "model"
}

fn format_mod_time(meta: &fs::Metadata) -> String {
    meta.modified()
        .ok()
        .map(|t| {
            let dt: DateTime<Local> = t.into();
            dt.format("%Y-%m-%d %H:%M").to_string()
        })
        .unwrap_or_default()
}

pub fn scan_inventory<F>(
    model_dir: &str,
    running_cmd: &str,
    running_model_path: &str,
    is_active_part: Option<F>,
) -> Inventory
where
    F: Fn(&str) -> bool,
{
    let disk = get_disk_space(model_dir);
    let mut inv = Inventory {
        model_dir: model_dir.to_string(),
        drive: disk.drive,
        disk_free_gb: disk.disk_free_gb,
        disk_total_gb: disk.disk_total_gb,
        models: Vec::new(),
    };

    let Ok(entries) = fs::read_dir(model_dir) else {
        return inv;
    };

    struct ShardGroup {
        expected: usize,
        files: Vec<(String, fs::Metadata)>,
    }
    let mut groups: BTreeMap<String, ShardGroup> = BTreeMap::new();
    let mut singles: Vec<(String, fs::Metadata)> = Vec::new();
    let mut parts: Vec<(String, fs::Metadata)> = Vec::new();

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let low = name.to_lowercase();
        let meta = entry.metadata().ok();
        if low.ends_with(".gguf") {
            if let Some(caps) = re_shard().captures(&name) {
                let base = caps.get(1).unwrap().as_str().to_string();
                let exp = caps.get(3).unwrap().as_str().parse::<usize>().unwrap_or(1);
                let g = groups.entry(base).or_insert_with(|| ShardGroup {
                    expected: exp,
                    files: Vec::new(),
                });
                if let Some(m) = meta {
                    g.files.push((name, m));
                }
            } else if let Some(m) = meta {
                singles.push((name, m));
            }
        } else if low.ends_with(".gguf.part") {
            if let Some(m) = meta {
                parts.push((name, m));
            }
        }
    }

    for (base, mut g) in groups {
        g.files.sort_by(|a, b| a.0.cmp(&b.0));
        if g.files.is_empty() {
            continue;
        }
        let mut fnames = Vec::with_capacity(g.files.len());
        let mut tot: u64 = 0;
        let mut latest = String::new();
        let mut in_use = false;
        for (fn_name, m) in &g.files {
            fnames.push(fn_name.clone());
            tot += m.len();
            let mt = format_mod_time(m);
            if mt > latest {
                latest = mt;
            }
            if file_matches_running(fn_name, running_cmd, running_model_path) {
                in_use = true;
            }
        }
        let first_path = Path::new(model_dir).join(&fnames[0]);
        let g_meta = inspect_gguf_header(first_path.to_str().unwrap_or(""));
        let sc = fnames.len();
        inv.models.push(LocalModel {
            id: fnames[0].clone(),
            name: base.clone(),
            kind: "model".to_string(),
            quantization: extract_quant_badge(&base),
            architecture: g_meta.architecture,
            max_context: g_meta.max_context,
            block_count: g_meta.block_count,
            expert_count: g_meta.expert_count,
            expert_used_count: g_meta.expert_used_count,
            kv_bytes_per_token_f16: g_meta.kv_bytes_per_token_f16,
            shard_count: sc,
            expected_shards: g.expected,
            complete: sc >= g.expected,
            files: fnames,
            total_bytes: tot,
            size_gb: round2(tot as f64 / 1_073_741_824.0),
            last_modified: latest,
            in_use,
        });
    }

    singles.sort_by(|a, b| a.0.cmp(&b.0));
    for (fn_name, m) in singles {
        let fp = Path::new(model_dir).join(&fn_name);
        let g_meta = inspect_gguf_header(fp.to_str().unwrap_or(""));
        let kind = classify_gguf_kind(&fn_name, &fn_name, &g_meta).to_string();
        let meta_out = if kind == "model" {
            g_meta
        } else {
            GGUFMeta::default()
        };
        let stem = Path::new(&fn_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&fn_name)
            .to_string();
        let sz = m.len();
        inv.models.push(LocalModel {
            id: fn_name.clone(),
            name: stem,
            kind,
            quantization: extract_quant_badge(&fn_name),
            architecture: meta_out.architecture,
            max_context: meta_out.max_context,
            block_count: meta_out.block_count,
            expert_count: meta_out.expert_count,
            expert_used_count: meta_out.expert_used_count,
            kv_bytes_per_token_f16: meta_out.kv_bytes_per_token_f16,
            shard_count: 1,
            expected_shards: 1,
            complete: true,
            files: vec![fn_name.clone()],
            total_bytes: sz,
            size_gb: round2(sz as f64 / 1_073_741_824.0),
            last_modified: format_mod_time(&m),
            in_use: file_matches_running(&fn_name, running_cmd, running_model_path),
        });
    }

    for (fn_name, m) in parts {
        let full = Path::new(model_dir).join(&fn_name);
        if let Some(ref check) = is_active_part {
            if check(full.to_str().unwrap_or("")) {
                continue;
            }
        }
        let stem = fn_name.strip_suffix(".gguf.part").unwrap_or(&fn_name).to_string();
        let sz = m.len();
        inv.models.push(LocalModel {
            id: fn_name.clone(),
            name: stem,
            kind: "partial".to_string(),
            quantization: "Incomplete".to_string(),
            shard_count: 1,
            expected_shards: 1,
            complete: false,
            files: vec![fn_name],
            total_bytes: sz,
            size_gb: round2(sz as f64 / 1_073_741_824.0),
            last_modified: format_mod_time(&m),
            in_use: false,
            ..Default::default()
        });
    }

    inv
}

#[derive(Debug)]
pub struct DeleteError {
    #[allow(dead_code)]
    pub in_use: bool,
    pub status_code: u16,
    pub message: String,
}

pub fn delete_model<F>(
    model_dir: &str,
    primary_id: &str,
    inv: &Inventory,
    force_stop: bool,
    stop_server: Option<F>,
) -> Result<(Vec<String>, f64), DeleteError>
where
    F: FnOnce(),
{
    let safe_id = Path::new(primary_id)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let low = safe_id.to_lowercase();
    if safe_id.is_empty()
        || safe_id == "."
        || safe_id == ".."
        || (!low.ends_with(".gguf") && !low.ends_with(".gguf.part"))
        || primary_id.contains('/')
        || primary_id.contains('\\')
    {
        return Err(DeleteError {
            in_use: false,
            status_code: 400,
            message: "invalid model filename".to_string(),
        });
    }

    let Some(target) = inv.models.iter().find(|m| m.id.eq_ignore_ascii_case(safe_id)) else {
        return Err(DeleteError {
            in_use: false,
            status_code: 404,
            message: format!("model not found: {safe_id}"),
        });
    };

    if target.in_use {
        if !force_stop {
            return Err(DeleteError {
                in_use: true,
                status_code: 409,
                message: "model is currently loaded by the running server".to_string(),
            });
        }
        if let Some(stop) = stop_server {
            stop();
        }
    }

    let abs_dir = fs::canonicalize(model_dir).map_err(|e| DeleteError {
        in_use: false,
        status_code: 500,
        message: e.to_string(),
    })?;

    let mut freed_bytes: u64 = 0;
    let mut deleted = Vec::new();
    for fn_name in &target.files {
        let Some(clean) = Path::new(fn_name).file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let clow = clean.to_lowercase();
        if !clow.ends_with(".gguf") && !clow.ends_with(".gguf.part") {
            continue;
        }
        let full = abs_dir.join(clean);
        let Ok(canon) = fs::canonicalize(&full) else {
            continue;
        };
        if !canon.starts_with(&abs_dir) {
            continue;
        }
        if let Ok(info) = fs::metadata(&canon) {
            let sz = info.len();
            if let Err(e) = fs::remove_file(&canon) {
                return Err(DeleteError {
                    in_use: false,
                    status_code: 500,
                    message: e.to_string(),
                });
            }
            freed_bytes += sz;
            deleted.push(clean.to_string());
        }
    }
    Ok((deleted, round2(freed_bytes as f64 / 1_073_741_824.0)))
}

pub fn build_presets(cfg: &Config, specs: &SystemSpecs, caps: &EngineCapabilities) -> Vec<Preset> {
    let dir = &cfg.model_dir;
    let port = if cfg.server_port == 0 {
        9931
    } else {
        cfg.server_port
    };

    let qwen_file = "Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf";
    let gem_file = "Gemma-4-E4B-Uncensored-HauhauCS-Aggressive-Q6_K_P.gguf";

    let qwen_path = Path::new(dir).join(qwen_file);
    let resolved_mm = {
        let (m, _) = find_matching_mmproj(dir, "Qwen4-35B-A3B-UD-Q4_K_XL");
        if !m.is_empty() {
            m
        } else if file_exists(Path::new(dir).join("mmproj-F16.gguf").to_str().unwrap_or("")) {
            "mmproj-F16.gguf".to_string()
        } else if file_exists(Path::new(dir).join("mmproj-BF16.gguf").to_str().unwrap_or("")) {
            "mmproj-BF16.gguf".to_string()
        } else {
            String::new()
        }
    };
    let mm_path = Path::new(dir).join(&resolved_mm);
    let gem_path = Path::new(dir).join(gem_file);

    let qwen_exists = file_exists(qwen_path.to_str().unwrap_or(""));
    let mm_exists = !resolved_mm.is_empty() && file_exists(mm_path.to_str().unwrap_or(""));
    let gem_exists = file_exists(gem_path.to_str().unwrap_or(""));

    let qwen_gb = model_disk_size_gb(dir, qwen_file);
    let mm_gb = if mm_exists {
        model_disk_size_gb(dir, &resolved_mm)
    } else {
        0.0
    };
    let gem_gb = model_disk_size_gb(dir, gem_file);

    let mut list = Vec::new();
    if qwen_exists {
        let q_meta = inspect_gguf_header(qwen_path.to_str().unwrap_or(""));
        let q_max_ctx = if q_meta.max_context > 0 {
            q_meta.max_context
        } else {
            1_048_576
        };
        let q64_base = set_port_in_flags(DEFAULT_QWEN4_64K, port);
        let q_txt = q64_base.replacen(" --mmproj mmproj-F16.gguf", "", 1);
        let q64 = if mm_exists {
            q64_base.replacen(
                "--mmproj mmproj-F16.gguf",
                &format!("--mmproj \"{}\"", resolved_mm),
                1,
            )
        } else {
            q64_base
        };
        let q32 = q64.replacen("-c 64000", "-c 32000", 1);
        let q1m = q64.replacen("-c 64000", &format!("-c {q_max_ctx}"), 1);
        let tot_mm = if mm_exists {
            round2(qwen_gb + mm_gb)
        } else {
            qwen_gb
        };
        let max_lbl = format_context_short(q_max_ctx);
        list.push(Preset {
            id: "qwen4-64k".to_string(),
            name: "Qwen4 35B-A3B · Balanced".to_string(),
            subtitle: format!("Multimodal MoE · Native {max_lbl} max context"),
            badge: "Q4_K_XL".to_string(),
            context: 64000,
            max_context: q_max_ctx,
            block_count: q_meta.block_count,
            expert_count: q_meta.expert_count,
            expert_used_count: q_meta.expert_used_count,
            kv_bytes_per_token_f16: q_meta.kv_bytes_per_token_f16,
            size_gb: tot_mm,
            vision: mm_exists,
            flags: q64,
            available: qwen_exists && mm_exists,
            primary_file: qwen_file.to_string(),
            ..Default::default()
        });
        list.push(Preset {
            id: "qwen4-1m".to_string(),
            name: format!("Qwen4 35B-A3B · {max_lbl} Max"),
            subtitle: format!("Full {max_lbl} native context · Q4 KV compressed"),
            badge: "Q4_K_XL".to_string(),
            context: q_max_ctx,
            max_context: q_max_ctx,
            block_count: q_meta.block_count,
            expert_count: q_meta.expert_count,
            expert_used_count: q_meta.expert_used_count,
            kv_bytes_per_token_f16: q_meta.kv_bytes_per_token_f16,
            size_gb: tot_mm,
            vision: mm_exists,
            flags: q1m,
            available: qwen_exists && mm_exists,
            primary_file: qwen_file.to_string(),
            ..Default::default()
        });
        list.push(Preset {
            id: "qwen4-32k".to_string(),
            name: "Qwen4 35B-A3B · Fast (32K)".to_string(),
            subtitle: "Lower KV pressure · Multimodal".to_string(),
            badge: "Q4_K_XL".to_string(),
            context: 32000,
            max_context: q_max_ctx,
            block_count: q_meta.block_count,
            expert_count: q_meta.expert_count,
            expert_used_count: q_meta.expert_used_count,
            kv_bytes_per_token_f16: q_meta.kv_bytes_per_token_f16,
            size_gb: tot_mm,
            vision: mm_exists,
            flags: q32,
            available: qwen_exists && mm_exists,
            primary_file: qwen_file.to_string(),
            ..Default::default()
        });
        list.push(Preset {
            id: "qwen4-text".to_string(),
            name: "Qwen4 35B-A3B · Text Only".to_string(),
            subtitle: "No mmproj · +860 MB extra VRAM headroom".to_string(),
            badge: "Q4_K_XL".to_string(),
            context: 64000,
            max_context: q_max_ctx,
            block_count: q_meta.block_count,
            expert_count: q_meta.expert_count,
            expert_used_count: q_meta.expert_used_count,
            kv_bytes_per_token_f16: q_meta.kv_bytes_per_token_f16,
            size_gb: qwen_gb,
            vision: false,
            flags: q_txt,
            available: qwen_exists,
            primary_file: qwen_file.to_string(),
            ..Default::default()
        });
    }

    if gem_exists {
        let g_meta = inspect_gguf_header(gem_path.to_str().unwrap_or(""));
        let g_max_ctx = if g_meta.max_context > 0 {
            g_meta.max_context
        } else {
            131_072
        };
        let mut g_flags = set_port_in_flags(DEFAULT_GEMMA, port);
        let (gmm, _) = find_matching_mmproj(dir, "Gemma-4-E4B-Uncensored");
        if !gmm.is_empty() {
            g_flags.push_str(&format!(" --mmproj \"{gmm}\""));
        }
        list.push(Preset {
            id: "gemma-e4b".to_string(),
            name: "Gemma 4 E4B".to_string(),
            subtitle: format!(
                "100% GPU resident · Native {} max context",
                format_context_short(g_max_ctx)
            ),
            badge: "Q6_K_P".to_string(),
            context: 16384,
            max_context: g_max_ctx,
            block_count: g_meta.block_count,
            kv_bytes_per_token_f16: g_meta.kv_bytes_per_token_f16,
            size_gb: gem_gb,
            vision: !gmm.is_empty(),
            flags: g_flags,
            available: true,
            primary_file: gem_file.to_string(),
            ..Default::default()
        });
    }

    if let Ok(entries) = fs::read_dir(dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.file_type().map(|t| !t.is_dir()).unwrap_or(false))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for fn_name in names {
            let low = fn_name.to_lowercase();
            if !low.ends_with(".gguf") {
                continue;
            }
            if fn_name.eq_ignore_ascii_case(qwen_file) || fn_name.eq_ignore_ascii_case(gem_file) {
                continue;
            }
            let full_p = Path::new(dir).join(&fn_name);
            let d_meta = inspect_gguf_header(full_p.to_str().unwrap_or(""));
            if classify_gguf_kind(&fn_name, &fn_name, &d_meta) != "model" {
                continue;
            }
            let mut base = fn_name.strip_suffix(".gguf").unwrap_or(&fn_name).to_string();
            if let Some(caps) = re_shard().captures(&fn_name) {
                let idx = caps.get(2).unwrap().as_str().parse::<u32>().unwrap_or(1);
                if idx > 1 {
                    continue;
                }
                base = caps.get(1).unwrap().as_str().to_string();
            }
            let slug = re_slug()
                .replace_all(&base.to_lowercase(), "-")
                .trim_matches('-')
                .to_string();
            let alias = if slug.len() > 28 {
                slug[..28].trim_matches('-').to_string()
            } else {
                slug.clone()
            };
            let size_gb = model_disk_size_gb(dir, &fn_name);
            let (mm, mm_gb) = find_matching_mmproj(dir, &base);
            let draft_match = find_matching_draft(dir, &base);
            let (draft_file, draft_spec_type, draft_size_gb) = draft_match.unwrap_or_default();

            let opt = optimize_for_model(
                &OptimizeRequest {
                    model_file: fn_name.clone(),
                    model_size_gb: size_gb,
                    meta: d_meta.clone(),
                    mmproj_file: mm.clone(),
                    mmproj_size_gb: mm_gb,
                    draft_file,
                    draft_spec_type,
                    draft_size_gb,
                    port,
                    alias,
                    profile: "auto".to_string(),
                    target_context: None,
                },
                specs,
                caps,
            );
            let mut sub = opt.headline.clone();
            if !mm.is_empty() && !sub.contains("Vision") {
                sub.push_str(" · Vision");
            }
            if d_meta.max_context > 0 {
                sub.push_str(&format!(" · Max {} ctx", format_context_short(d_meta.max_context)));
            }
            list.push(Preset {
                id: format!("model-{slug}"),
                name: base.clone(),
                subtitle: sub,
                badge: extract_quant_badge(&base),
                context: opt.context,
                max_context: d_meta.max_context,
                block_count: d_meta.block_count,
                expert_count: d_meta.expert_count,
                expert_used_count: d_meta.expert_used_count,
                kv_bytes_per_token_f16: d_meta.kv_bytes_per_token_f16,
                size_gb,
                vision: !mm.is_empty(),
                flags: opt.flags,
                strategy: opt.strategy,
                optimization_note: opt.headline,
                available: true,
                discovered: true,
                primary_file: fn_name,
                ..Default::default()
            });
        }
    }

    let re_mm_flag = Regex::new(r#"(?i)--mmproj\s+(?:"([^"]+)"|'([^']+)'|(\S+))"#).unwrap();
    for p in &mut list {
        p.default_flags = p.flags.clone();
        if let Some(ov_raw) = cfg.preset_overrides.get(&p.id) {
            if !ov_raw.trim().is_empty() {
                let mut ov = set_port_in_flags(ov_raw.trim(), port);
                if !dir.is_empty() {
                    if let Some(caps) = re_mm_flag.captures(&ov) {
                        let cur_mm = caps
                            .get(1)
                            .or_else(|| caps.get(2))
                            .or_else(|| caps.get(3))
                            .map(|m| m.as_str())
                            .unwrap_or("");
                        let cur_exists = !cur_mm.is_empty()
                            && (Path::new(cur_mm).is_file() || Path::new(dir).join(cur_mm).is_file());
                        if !cur_exists {
                            let target_base = if !p.primary_file.is_empty() {
                                p.primary_file.as_str()
                            } else {
                                p.name.as_str()
                            };
                            let (mut healed, _) = find_matching_mmproj(dir, target_base);
                            if healed.is_empty() && p.id.starts_with("qwen4") {
                                if Path::new(dir).join("mmproj-F16.gguf").is_file() {
                                    healed = "mmproj-F16.gguf".to_string();
                                } else if Path::new(dir).join("mmproj-BF16.gguf").is_file() {
                                    healed = "mmproj-BF16.gguf".to_string();
                                }
                            }
                            if !healed.is_empty() {
                                ov = re_mm_flag
                                    .replacen(&ov, 1, &format!("--mmproj \"{healed}\""))
                                    .to_string();
                            }
                        }
                    }
                }
                p.customized = normalize_flags(&ov) != normalize_flags(&p.default_flags);
                if let c @ 1.. = parse_context_from_flags(&ov) {
                    p.context = c;
                }
                p.vision = ov.contains("--mmproj");
                p.flags = ov;
            }
        }
    }

    list
}

fn size_tokens_set(tokens: &[&str]) -> HashSet<String> {
    let mut out = HashSet::new();
    for &t in tokens {
        let is_scale = t.ends_with('b') && t.len() >= 2 && t.chars().any(|c| c.is_ascii_digit());
        if is_scale || matches!(t, "mini" | "flash" | "ultra" | "tiny" | "small" | "large") {
            out.insert(t.to_string());
        }
    }
    out
}

pub fn find_matching_mmproj(dir: &str, model_base: &str) -> (String, f64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (String::new(), 0.0);
    };
    let clean = re_slug()
        .replace_all(&model_base.to_lowercase(), " ")
        .trim()
        .to_string();
    let toks: Vec<&str> = clean.split_whitespace().collect();
    if toks.is_empty() {
        return (String::new(), 0.0);
    }
    let model_scales = size_tokens_set(&toks);
    let pair = if toks.len() >= 2 {
        format!("{}-{}", toks[0], toks[1])
    } else {
        toks[0].to_string()
    };
    let mut best: Option<(i32, String, f64)> = None;
    for e in entries.flatten() {
        if !e.file_type().map(|t| !t.is_dir()).unwrap_or(false) {
            continue;
        }
        let fn_name = e.file_name().to_string_lossy().into_owned();
        let low = fn_name.to_lowercase();
        if !low.ends_with(".gguf")
            || (!low.starts_with("mmproj") && !low.contains("-mmproj") && !low.contains("_mmproj"))
            || low == "mmproj-f16.gguf"
        {
            continue;
        }
        let mm_clean = re_slug()
            .replace_all(low.strip_suffix(".gguf").unwrap_or(&low), " ")
            .trim()
            .to_string();
        let mm_toks: Vec<&str> = mm_clean.split_whitespace().collect();
        let mm_scales = size_tokens_set(&mm_toks);
        if !mm_scales.is_empty() && !model_scales.is_empty() {
            let overlaps = mm_scales.iter().any(|s| model_scales.contains(s));
            if !overlaps {
                continue;
            }
        }
        let mut score = 0i32;
        if low.contains(&pair) {
            score += 40;
        }
        if toks[0].len() >= 4 && low.contains(toks[0]) {
            score += 20;
        }
        for t in toks.iter().skip(1).take(3) {
            if t.len() >= 2 && mm_toks.contains(t) {
                score += 12;
            }
        }
        if score >= 20 {
            if low.contains("f16") && !low.contains("bf16") {
                score += 3;
            }
            let sz_gb = e
                .metadata()
                .map(|m| round2(m.len() as f64 / 1_073_741_824.0))
                .unwrap_or(0.5);
            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                best = Some((score, fn_name, sz_gb));
            }
        }
    }
    if best.is_some() {
        return best.map(|(_, n, g)| (n, g)).unwrap_or_default();
    }

    // Fallback: if the folder contains exactly 1 runnable base model and a generic projector
    // (`mmproj-F16.gguf`, `mmproj-BF16.gguf`, `mmproj-Q8_0.gguf`), pair the best generic projector.
    let mut model_bases: HashSet<String> = HashSet::new();
    let mut generic_best: Option<(i32, String, f64)> = None;
    if let Ok(entries2) = fs::read_dir(dir) {
        for e in entries2.flatten() {
            if !e.file_type().map(|t| !t.is_dir()).unwrap_or(false) {
                continue;
            }
            let fn_name = e.file_name().to_string_lossy().into_owned();
            let low = fn_name.to_lowercase();
            if !low.ends_with(".gguf") {
                continue;
            }
            if matches!(low.as_str(), "mmproj-f16.gguf" | "mmproj-bf16.gguf" | "mmproj-q8_0.gguf") {
                let score = match low.as_str() {
                    "mmproj-f16.gguf" => 3,
                    "mmproj-bf16.gguf" => 2,
                    _ => 1,
                };
                let sz_gb = e
                    .metadata()
                    .map(|m| round2(m.len() as f64 / 1_073_741_824.0))
                    .unwrap_or(0.5);
                if generic_best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                    generic_best = Some((score, fn_name, sz_gb));
                }
                continue;
            }
            if detect_draft_spec_type(&fn_name).is_some()
                || is_auxiliary_gguf_name(&fn_name)
                || low.starts_with("mmproj")
                || low.contains("-mmproj")
                || low.contains("_mmproj")
            {
                continue;
            }
            let base = if let Some(caps) = re_shard().captures(&fn_name) {
                caps.get(1).unwrap().as_str().to_lowercase()
            } else {
                low.strip_suffix(".gguf").unwrap_or(&low).to_string()
            };
            model_bases.insert(base);
        }
    }
    if model_bases.len() == 1 {
        return generic_best.map(|(_, n, g)| (n, g)).unwrap_or_default();
    }
    (String::new(), 0.0)
}

pub fn find_matching_draft(dir: &str, model_base: &str) -> Option<(String, String, f64)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    let clean = re_slug()
        .replace_all(&model_base.to_lowercase(), " ")
        .trim()
        .to_string();
    let toks: Vec<&str> = clean.split_whitespace().collect();
    if toks.is_empty() {
        return None;
    }
    let mut best: Option<(i32, String, String, f64)> = None;
    for e in entries.flatten() {
        if !e.file_type().map(|t| !t.is_dir()).unwrap_or(false) {
            continue;
        }
        let fn_name = e.file_name().to_string_lossy().into_owned();
        if !fn_name.to_lowercase().ends_with(".gguf") {
            continue;
        }
        let Some(spec_type) = detect_draft_spec_type(&fn_name) else {
            continue;
        };
        let low = fn_name.to_lowercase();
        let mut hits = 0i32;
        for t in toks.iter().take(4) {
            if t.len() >= 3 && low.contains(t) {
                hits += 1;
            }
        }
        if hits == 0 {
            continue;
        }
        let mut score = hits * 10;
        if low.contains("_old") || low.contains("-old") {
            score -= 50;
        }
        if low.contains("q8_0") {
            score += 5;
        }
        let sz_gb = e
            .metadata()
            .map(|m| round2(m.len() as f64 / 1_073_741_824.0))
            .unwrap_or(0.5);
        if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, fn_name, spec_type.to_string(), sz_gb));
        }
    }
    best.map(|(_, n, st, gb)| (n, st, gb))
}

pub fn model_disk_size_gb(dir: &str, first_file: &str) -> f64 {
    let full = Path::new(dir).join(first_file);
    let Ok(info) = fs::metadata(&full) else {
        return 0.0;
    };
    if let Some(caps) = re_shard().captures(first_file) {
        let base_str = caps.get(1).unwrap().as_str();
        let mut sum: u64 = 0;
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                if !e.file_type().map(|t| !t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(ecaps) = re_shard().captures(&name) {
                    if ecaps.get(1).unwrap().as_str() == base_str {
                        if let Ok(fi) = e.metadata() {
                            sum += fi.len();
                        }
                    }
                }
            }
        }
        return round2(sum as f64 / 1_073_741_824.0);
    }
    round2(info.len() as f64 / 1_073_741_824.0)
}

fn file_matches_running(fn_name: &str, running_cmd: &str, running_model_path: &str) -> bool {
    if fn_name.is_empty() {
        return false;
    }
    let low = fn_name.to_lowercase();
    (!running_cmd.is_empty() && running_cmd.to_lowercase().contains(&low))
        || (!running_model_path.is_empty() && running_model_path.to_lowercase().contains(&low))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::tempdir;

    #[test]
    fn test_scan_and_delete_multi_shard_and_in_use_guard() {
        let td = tempdir().unwrap();
        let dir = td.path().to_str().unwrap();
        for fn_name in [
            "TestModel-Q4_K_M-00001-of-00002.gguf",
            "TestModel-Q4_K_M-00002-of-00002.gguf",
            "ActiveModel-Q6_K.gguf",
            "mmproj-F16.gguf",
            "not-a-model.txt",
        ] {
            fs::write(td.path().join(fn_name), b"GGUF12345678").unwrap();
        }

        let inv = scan_inventory(
            dir,
            "llama-server -m ActiveModel-Q6_K.gguf --port 9931",
            "",
            None::<fn(&str) -> bool>,
        );
        assert_eq!(inv.models.len(), 3);

        let err_in_use = delete_model(dir, "ActiveModel-Q6_K.gguf", &inv, false, None::<fn()>)
            .err()
            .unwrap();
        assert!(err_in_use.in_use);
        assert_eq!(err_in_use.status_code, 409);

        let err_trav = delete_model(dir, "../not-a-model.txt", &inv, false, None::<fn()>)
            .err()
            .unwrap();
        assert_eq!(err_trav.status_code, 400);

        let (del, _) = delete_model(
            dir,
            "TestModel-Q4_K_M-00001-of-00002.gguf",
            &inv,
            false,
            None::<fn()>,
        )
        .unwrap();
        assert_eq!(del.len(), 2);
        for f in del {
            assert!(!td.path().join(f).exists());
        }
    }

    #[test]
    fn test_preset_overrides_persistence_and_auto_fit_discovered_flags() {
        let td = tempdir().unwrap();
        let dir = td.path().to_str().unwrap().to_string();
        let fn_name = "Inkling-2-Mini-Uncensored-AD-IQ1_M.gguf";
        fs::write(td.path().join(fn_name), b"GGUF12345678").unwrap();
        // Auxiliary & draft GGUF files must NOT become standalone runnable presets
        fs::write(td.path().join("imatrix_unsloth.gguf"), b"GGUF12345678").unwrap();
        fs::write(td.path().join("dspark-Inkling-2-Mini-Q8_0.gguf"), b"GGUF12345678").unwrap();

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
        let caps = EngineCapabilities {
            supports_fit: true,
            supports_fit_target: true,
            supports_ncmoe: true,
            supports_moe_cache: true,
            supports_spec_type: true,
            ..Default::default()
        };

        let mut cfg = Config {
            model_dir: dir,
            server_port: 9931,
            ..Default::default()
        };
        let presets = build_presets(&cfg, &specs, &caps);
        assert_eq!(presets.len(), 1);
        let p = &presets[0];
        assert_eq!(p.primary_file, fn_name);
        assert!(p.flags.contains("--spec-draft-model \"dspark-Inkling-2-Mini-Q8_0.gguf\""));
        assert!(p.flags.contains("--spec-type draft-dspark"));
        assert!(!p.customized);

        let custom_flags = p.flags.replacen(&format!("-c {}", p.context), "-c 65536", 1);
        cfg.preset_overrides = HashMap::from([(p.id.clone(), custom_flags)]);
        let presets2 = build_presets(&cfg, &specs, &caps);
        let p2 = &presets2[0];
        assert!(p2.customized);
        assert_eq!(p2.context, 65536);
        assert!(p2.flags.contains("-c 65536"));
    }

    #[test]
    fn test_quant_badge_classification_and_mmproj_scoping() {
        assert_eq!(extract_quant_badge("dspark-Inkling-2-Mini-Q8_0_Old"), "Q8_0");
        assert_eq!(extract_quant_badge("gemma-4-26B-A4B-it-MXFP4_MOE"), "MXFP4_MOE");
        assert_eq!(extract_quant_badge("Qwen4-35B-A3B-UD-Q4_K_XL"), "UD-Q4_K_XL");
        assert_eq!(extract_quant_badge("Gemma-4-E4B-Q6_K_P"), "Q6_K_P");
        assert_eq!(extract_quant_badge("imatrix_unsloth"), "GGUF");

        let meta = GGUFMeta::default();
        assert_eq!(classify_gguf_kind("dspark-Inkling-2-Mini-Q8_0.gguf", "", &meta), "draft");
        assert_eq!(classify_gguf_kind("mtp-Qwen3.8-27B-Q4_0.gguf", "MTP/mtp-Qwen3.8-27B-Q4_0.gguf", &meta), "draft");
        assert_eq!(classify_gguf_kind("imatrix_unsloth.gguf", "", &meta), "auxiliary");
        assert_eq!(classify_gguf_kind("mmproj-BF16.gguf", "", &meta), "mmproj");
        assert_eq!(classify_gguf_kind("Qwen3.8-27B-Q4_K_M.gguf", "", &meta), "model");

        let td = tempdir().unwrap();
        let d = td.path().to_str().unwrap();
        fs::write(td.path().join("mmproj-F16-gemma-4-26b-a4b-it.gguf"), b"GGUF").unwrap();
        fs::write(td.path().join("mmproj-F16-gemma-4-e4b-it.gguf"), b"GGUF").unwrap();
        let (matched, _) = find_matching_mmproj(d, "gemma-4-E4B-it-Q4_K_M");
        assert_eq!(matched, "mmproj-F16-gemma-4-e4b-it.gguf");
    }

    #[test]
    fn test_qwen4_builtin_presets_detect_scoped_mmproj() {
        let td = tempdir().unwrap();
        let dir = td.path().to_str().unwrap().to_string();
        fs::write(
            td.path().join("Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf"),
            b"GGUF12345678",
        )
        .unwrap();
        fs::write(
            td.path().join("Qwen4-35B-A3B-UD-Q4_K_XL-00002-of-00002.gguf"),
            b"GGUF12345678",
        )
        .unwrap();
        fs::write(td.path().join("mmproj-F16-qwen4-35b-a3b.gguf"), b"GGUF12345678").unwrap();

        let specs = SystemSpecs::default();
        let caps = EngineCapabilities::safe_fallback();
        let mut cfg = Config {
            model_dir: dir,
            server_port: 9931,
            ..Default::default()
        };
        let presets = build_presets(&cfg, &specs, &caps);
        for id in ["qwen4-64k", "qwen4-1m", "qwen4-32k"] {
            let p = presets.iter().find(|x| x.id == id).unwrap();
            assert!(p.available, "preset {id} should be available");
            assert!(p.vision, "preset {id} should have vision");
            assert!(
                p.flags.contains("--mmproj \"mmproj-F16-qwen4-35b-a3b.gguf\""),
                "preset {id} flags missing scoped mmproj: {}",
                p.flags
            );
        }
        let text_only = presets.iter().find(|x| x.id == "qwen4-text").unwrap();
        assert!(!text_only.vision);
        assert!(!text_only.flags.contains("--mmproj"));

        // Stale override pointing to missing mmproj-F16.gguf self-heals to scoped mmproj
        cfg.preset_overrides.insert(
            "qwen4-64k".to_string(),
            "-m Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf --mmproj mmproj-F16.gguf --port 9931 -c 64000"
                .to_string(),
        );
        let healed_presets = build_presets(&cfg, &specs, &caps);
        let p_healed = healed_presets.iter().find(|x| x.id == "qwen4-64k").unwrap();
        assert!(p_healed
            .flags
            .contains("--mmproj \"mmproj-F16-qwen4-35b-a3b.gguf\""));
    }
}
