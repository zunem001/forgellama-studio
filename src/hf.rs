use crate::models::extract_quant_badge;
use crate::platform::{
    get_disk_space, is_nvidia_spark_hardware, is_snapdragon_hardware, round1, round2, SystemSpecs,
};
use futures_util::StreamExt;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use regex::Regex;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{watch, Notify};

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
    RE.get_or_init(|| Regex::new(r"^(UD-Q4_K_XL|Q4_K_M|Q4_K_XL|Q5_K_M|Q6_K|Q6_K_P)$").unwrap())
}

fn re_slug() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^a-z0-9]+").unwrap())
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
    pub fit: String,
    pub fit_label: String,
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
    pub quants: Vec<QuantGroup>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct HfModelRaw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(default)]
    pipeline_tag: String,
    #[serde(rename = "lastModified", default)]
    last_modified: String,
    #[serde(default)]
    gated: serde_json::Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct HfLfs {
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct HfTreeNode {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    lfs: Option<HfLfs>,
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
    let mut req = client.get(url).header("User-Agent", "ForgeLlamaStudio/2.0");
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
        "https://huggingface.co/api/models?filter=gguf&sort={}&limit=28",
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
                if it.id.is_empty() || !seen.insert(it.id.clone()) {
                    continue;
                }
                items.push(to_search_item(it));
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

    let vram_gb = specs.vram_total_mib as f64 / 1024.0;
    let ram_gb = if specs.ram_total_gb > 0.0 {
        specs.ram_total_gb
    } else {
        16.0
    };
    let disk = get_disk_space(model_dir);
    let last_seg = repo.rsplit('/').next().unwrap_or(repo);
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
        let sz = n.lfs.as_ref().map(|l| l.size).filter(|&s| s > 0).unwrap_or(n.size);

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
        if low.starts_with("mtp-") || n.path.to_lowercase().starts_with("mtp/") {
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

    let mut quants = Vec::with_capacity(groups.len());
    for (key, mut files) in groups {
        files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        let mut total_bytes: u64 = 0;
        let mut all_installed = true;
        for f in &files {
            total_bytes += f.size;
            let lp = Path::new(model_dir).join(&f.file_name);
            let part_p = Path::new(model_dir).join(format!("{}.part", f.file_name));
            match fs::metadata(&lp) {
                Ok(m) if !m.is_dir() && !part_p.exists() => {
                    if f.size > 0 && m.len().abs_diff(f.size) > 1_048_576 {
                        all_installed = false;
                    }
                }
                _ => all_installed = false,
            }
        }
        let size_gb = round2(total_bytes as f64 / 1_073_741_824.0);
        let quant = extract_quant_badge(&key);
        let recommended = re_rec_quant().is_match(&quant);
        let (fit, fit_label) = if specs.has_gpu && vram_gb > 0.0 && (size_gb + 1.1) <= vram_gb {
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
        } else if !specs.unified_memory && (size_gb + 3.5) <= (vram_gb + ram_gb) {
            (
                "hybrid",
                if specs.has_gpu { "GPU + RAM" } else { "CPU + RAM" },
            )
        } else {
            ("too_large", "Exceeds RAM")
        };
        let fits_disk = disk.disk_free_gb <= 0.0 || (size_gb + 1.0) <= disk.disk_free_gb;
        quants.push(QuantGroup {
            id: key.clone(),
            quant,
            display_name: key,
            shard_count: files.len(),
            total_bytes,
            size_gb,
            recommended,
            fit: fit.into(),
            fit_label: fit_label.into(),
            fits_disk,
            installed: all_installed,
            files,
        });
    }

    quants.sort_by_key(|q| q.total_bytes);
    mmprojs.sort_by(|a, b| {
        mm_priority(&a.file_name)
            .cmp(&mm_priority(&b.file_name))
            .then_with(|| a.size.cmp(&b.size))
    });

    RepoDetail {
        ok: true,
        error: String::new(),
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
        quants,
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
        let stem = orig_file_name
            .strip_suffix(".gguf")
            .unwrap_or(orig_file_name);
        let save_as = format!("{stem}-{repo_slug}.gguf");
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

/* ---------- High-Speed Resumable Multi-File Download Manager ---------- */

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

struct DmState {
    jobs: Vec<DownloadJob>,
    token: String,
    stopped: bool,
}

pub struct DownloadManager {
    inner: Mutex<DmState>,
    notify: Notify,
}

impl DownloadManager {
    pub fn new(token: String) -> Arc<Self> {
        let dm = Arc::new(Self {
            inner: Mutex::new(DmState {
                jobs: Vec::new(),
                token,
                stopped: false,
            }),
            notify: Notify::new(),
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
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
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

        // Strip Authorization automatically when HuggingFace redirects to CDN mirrors
        let cli = reqwest::Client::builder()
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("too many redirects")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .unwrap();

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
                if size_bytes > 0 && info.len() == size_bytes {
                    let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                        j.files[idx].downloaded_bytes = size_bytes;
                        j.files[idx].done = true;
                        recalc_job_totals(j);
                    }
                    continue;
                }
            }

            let part_path = format!("{dest_path}.part");
            let mut resume_from: u64 = 0;
            if let Ok(info) = fs::metadata(&part_path) {
                if size_bytes > 0 && info.len() >= size_bytes {
                    let _ = fs::remove_file(&part_path);
                } else {
                    resume_from = info.len();
                }
            }

            let resp = match fetch_with_hf_redirect(&cli, &item_url, &token, resume_from).await {
                Ok(r) => r,
                Err(e) => {
                    run_err = Some(e);
                    break;
                }
            };
            let status_u16 = resp.status().as_u16();
            if status_u16 == 401 || status_u16 == 403 {
                run_err = Some(format!(
                    "access denied (HTTP {status_u16}) — this repo may be gated; add your Hugging Face token"
                ));
                break;
            }
            if status_u16 != 200 && status_u16 != 206 {
                run_err = Some(format!("unexpected HTTP {status_u16} from Hugging Face"));
                break;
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
                    .open(&part_path)
                    .await
            } else {
                tokio::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&part_path)
                    .await
            };
            let mut out_file = match open_res {
                Ok(mut f) => {
                    if is_partial {
                        let _ = f.seek(std::io::SeekFrom::Start(resume_from)).await;
                    }
                    f
                }
                Err(e) => {
                    run_err = Some(e.to_string());
                    break;
                }
            };

            let mut stream = resp.bytes_stream();
            let mut win_bytes: u64 = 0;
            let mut last_tick = Instant::now();
            while let Some(item) = stream.next().await {
                if *cancel_rx.borrow() {
                    break;
                }
                let chunk = match item {
                    Ok(c) => c,
                    Err(e) => {
                        run_err = Some(e.to_string());
                        break;
                    }
                };
                if let Err(e) = out_file.write_all(&chunk).await {
                    run_err = Some(e.to_string());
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
            let _ = out_file.sync_data().await;
            drop(out_file);

            let interrupted = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let stopped = g.stopped;
                if let Some(j) = g.jobs.iter_mut().find(|j| j.id == job_id) {
                    j.files[idx].downloaded_bytes = resume_from;
                    recalc_job_totals(j);
                    stopped || j.pause_requested || j.cancel_requested
                } else {
                    true
                }
            };
            if interrupted || run_err.is_some() {
                break;
            }
            if !verify_gguf_magic(&part_path) {
                let _ = fs::remove_file(&part_path);
                run_err = Some("downloaded file is not a valid GGUF binary (check repo permissions or HF token)".into());
                break;
            }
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
}

async fn fetch_with_hf_redirect(
    client: &reqwest::Client,
    url_str: &str,
    token: &str,
    resume_from: u64,
) -> Result<reqwest::Response, String> {
    // Use manual redirect hop handling (no auto-follow client) or custom no-auth forward:
    // Simpler & guaranteed auth-stripping across S3/XetHub/CloudFront redirects:
    let no_redir = reqwest::Client::builder()
        .redirect(Policy::none())
        .build()
        .unwrap();
    let _ = client;
    let mut cur = url_str.to_string();
    for _ in 0..10 {
        let mut req = no_redir.get(&cur).header("User-Agent", "ForgeLlamaStudio/2.0");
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
    }
}

fn verify_gguf_magic(path: &str) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && &magic == b"GGUF"
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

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
}
