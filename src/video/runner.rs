//! Subprocess video generation runner (`sd-cli -M vid_gen`), progress tracking, image decoding & gallery.

use crate::platform::{self, round1, round2, SystemSpecs};
use crate::video::catalog::{resolve_dimensions, snap_frames, ResolvedPackPaths, VideoPack};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{broadcast, watch, RwLock};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateVideoReq {
    pub pack_id: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub negative_prompt: String,
    #[serde(default = "default_aspect")]
    pub aspect: String,
    #[serde(default = "default_quality")]
    pub quality: String,
    #[serde(default)]
    pub duration_sec: Option<u32>,
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub frames: Option<u32>,
    #[serde(default)]
    pub steps: Option<u32>,
    #[serde(default)]
    pub cfg_scale: Option<f64>,
    #[serde(default)]
    pub seed: Option<i64>,
    #[serde(default)]
    pub enable_audio: Option<bool>,
    #[serde(default)]
    pub memory_mode: Option<String>,
    #[serde(default)]
    pub init_image_data_url: Option<String>,
    #[serde(default)]
    pub end_image_data_url: Option<String>,
    #[serde(default)]
    pub pause_llm: Option<bool>,
    #[serde(default)]
    pub resume_llm_after: Option<bool>,
}

fn default_mode() -> String {
    "t2v".into()
}
fn default_aspect() -> String {
    "16:9".into()
}
fn default_quality() -> String {
    "fast".into()
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoJobState {
    pub generating: bool,
    pub stage: String,
    pub pack_id: String,
    pub pack_name: String,
    pub mode: String,
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fps: u32,
    pub steps_done: u32,
    pub steps_total: u32,
    pub progress_pct: f64,
    pub elapsed_sec: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_sec: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub output_file: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub paused_llm_for_render: bool,
    pub log_tail: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoGalleryItem {
    pub file_name: String,
    pub pack_id: String,
    pub pack_name: String,
    pub mode: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub negative_prompt: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub fps: u32,
    pub steps: u32,
    pub cfg_scale: f64,
    pub seed: i64,
    pub has_audio: bool,
    #[serde(rename = "sizeMB")]
    pub size_mb: f64,
    pub duration_sec: f64,
    pub created_at: String,
    pub render_sec: f64,
}

#[derive(Default)]
struct RunnerInner {
    state: VideoJobState,
    started_at: Option<Instant>,
    child_pid: Option<u32>,
    cancel_tx: Option<watch::Sender<bool>>,
    log_ring: VecDeque<String>,
}

pub struct VideoRunner {
    data_dir: RwLock<String>,
    inner: RwLock<RunnerInner>,
}

fn re_step_progress() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\b(\d{1,3})/(\d{1,3})\b").unwrap())
}

pub fn videos_dir(data_dir: &str) -> PathBuf {
    Path::new(data_dir).join("videos")
}

pub fn safe_video_path(data_dir: &str, name: &str) -> Option<PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return None;
    }
    let low = trimmed.to_lowercase();
    if !(low.ends_with(".mp4") || low.ends_with(".webm") || low.ends_with(".avi")) {
        return None;
    }
    Some(videos_dir(data_dir).join(trimmed))
}

pub fn content_type_for_video(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.ends_with(".mp4") {
        "video/mp4"
    } else if low.ends_with(".webm") {
        "video/webm"
    } else {
        "video/x-msvideo"
    }
}

fn decode_base64_clean(input: &str) -> Result<Vec<u8>, String> {
    const TABLE: [i8; 256] = {
        let mut t = [-1i8; 256];
        let mut i = 0u8;
        while i < 26 {
            t[(b'A' + i) as usize] = i as i8;
            t[(b'a' + i) as usize] = (i + 26) as i8;
            i += 1;
        }
        let mut d = 0u8;
        while d < 10 {
            t[(b'0' + d) as usize] = (d + 52) as i8;
            d += 1;
        }
        t[b'+' as usize] = 62;
        t[b'/' as usize] = 63;
        t
    };

    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return Err("Invalid base64 image length.".into());
    }
    let max_out = (bytes.len() / 4) * 3;
    if max_out > 24 * 1024 * 1024 {
        return Err("Uploaded frame exceeds 24 MiB limit.".into());
    }

    let mut out = Vec::with_capacity(max_out);
    for chunk in bytes.chunks_exact(4) {
        let pad = (chunk[2] == b'=') as usize + (chunk[3] == b'=') as usize;
        let v0 = TABLE[chunk[0] as usize];
        let v1 = TABLE[chunk[1] as usize];
        let v2 = if chunk[2] == b'=' {
            0
        } else {
            TABLE[chunk[2] as usize]
        };
        let v3 = if chunk[3] == b'=' {
            0
        } else {
            TABLE[chunk[3] as usize]
        };
        if v0 < 0 || v1 < 0 || (chunk[2] != b'=' && v2 < 0) || (chunk[3] != b'=' && v3 < 0) {
            return Err("Invalid base64 characters in image data.".into());
        }
        let val = ((v0 as u32) << 18) | ((v1 as u32) << 12) | ((v2 as u32) << 6) | (v3 as u32);
        out.push(((val >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((val >> 8) & 0xFF) as u8);
        }
        if pad < 1 {
            out.push((val & 0xFF) as u8);
        }
    }
    Ok(out)
}

pub fn decode_data_url_image(data_url: &str) -> Result<(Vec<u8>, &'static str), String> {
    let trimmed = data_url.trim();
    let Some(rest) = trimmed.strip_prefix("data:image/") else {
        return Err("Invalid image data URL (expected data:image/...).".into());
    };
    let Some(comma_idx) = rest.find(',') else {
        return Err("Malformed base64 image data URL.".into());
    };
    let meta = rest[..comma_idx].to_lowercase();
    if !meta.contains(";base64") {
        return Err("Only base64-encoded image data URLs are supported.".into());
    }
    let payload = &rest[comma_idx + 1..];
    let bytes = decode_base64_clean(payload)?;
    if bytes.len() < 12 {
        return Err("Image file is empty or too small.".into());
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok((bytes, "png"))
    } else if bytes.starts_with(b"\xFF\xD8\xFF") {
        Ok((bytes, "jpg"))
    } else if &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Ok((bytes, "webp"))
    } else {
        Err("Unsupported image bytes (expected PNG, JPEG, or WebP).".into())
    }
}

pub fn parse_sd_progress_line(line: &str) -> (Option<&'static str>, Option<(u32, u32)>) {
    let low = line.to_lowercase();
    let stage = if low.contains("umt5")
        || low.contains("t5xxl")
        || low.contains("encode_prompt")
        || low.contains("encoding condition")
        || low.contains("tokenizing")
        || low.contains("get_learned_condition")
    {
        Some("Encoding prompt…")
    } else if low.contains("sampling")
        || low.contains("it/s")
        || low.contains("s/it")
        || low.contains("denois")
    {
        Some("Denoising frames…")
    } else if low.contains("decode_first_stage")
        || low.contains("decoding latent")
        || low.contains("vae decode")
        || low.contains("decoding video")
    {
        Some("Decoding video frames…")
    } else if low.contains("save result video")
        || low.contains("encoding video")
        || low.contains("ffmpeg")
    {
        Some("Encoding MP4 video…")
    } else if low.contains("detected model family")
        || low.contains("diffusion model weights")
        || low.contains("initializing backend")
        || low.contains("gguf v")
        || low.contains("parse '")
        || low.contains("loading tensors")
        || low.contains("loading model")
        || low.contains("loading weight")
    {
        Some("Loading model weights…")
    } else {
        None
    };

    let steps = if low.contains("sampling")
        || low.contains("s/it")
        || low.contains("it/s")
        || line.contains('|')
    {
        re_step_progress().captures(line).and_then(|c| {
            let cur = c.get(1)?.as_str().parse::<u32>().ok()?;
            let tot = c.get(2)?.as_str().parse::<u32>().ok()?;
            if tot > 0 && tot <= 250 && cur <= tot {
                Some((cur, tot))
            } else {
                None
            }
        })
    } else {
        None
    };
    (stage, steps)
}

#[allow(clippy::too_many_arguments)]
pub fn build_sd_cli_args(
    req: &GenerateVideoReq,
    pack: &VideoPack,
    paths: &ResolvedPackPaths,
    specs: &SystemSpecs,
    out_path: &str,
    init_img_path: Option<&str>,
    end_img_path: Option<&str>,
    seed: i64,
) -> Vec<String> {
    let (w, h) = resolve_dimensions(&req.aspect, &req.quality, pack, specs);
    let fps = pack.fixed_fps.unwrap_or_else(|| req.fps.unwrap_or(pack.default_fps).clamp(8, 30));
    let requested_frames = req
        .frames
        .unwrap_or_else(|| req.duration_sec.map(|s| s.saturating_mul(fps)).unwrap_or(pack.default_frames));
    let frames = snap_frames(requested_frames, pack);
    let steps = req.steps.unwrap_or(pack.steps).clamp(1, 100);
    let cfg = req.cfg_scale.unwrap_or(pack.cfg_scale);

    let mut args = vec![
        "-M".to_string(),
        "vid_gen".to_string(),
        "--diffusion-model".to_string(),
        paths.diffusion_model.clone(),
        "--vae".to_string(),
        paths.vae.clone(),
    ];

    if let Some(t5) = &paths.t5xxl {
        args.push("--t5xxl".into());
        args.push(t5.clone());
    }
    if let Some(llm) = &paths.llm {
        args.push("--llm".into());
        args.push(llm.clone());
    }
    if let Some(conn) = &paths.embeddings_connectors {
        args.push("--embeddings-connectors".into());
        args.push(conn.clone());
    }

    let want_audio = req.enable_audio.unwrap_or(pack.supports_audio);
    if want_audio {
        if let Some(av) = &paths.audio_vae {
            args.push("--audio-vae".into());
            args.push(av.clone());
        }
    }

    args.push("-p".into());
    args.push(req.prompt.trim().to_string());

    let neg = if req.negative_prompt.trim().is_empty() {
        "worst quality, low quality, blurry, jittery, distorted anatomy, watermark, static frame"
    } else {
        req.negative_prompt.trim()
    };
    args.push("-n".into());
    args.push(neg.to_string());

    args.push("--sampling-method".into());
    args.push(pack.sampling_method.clone());
    args.push("--steps".into());
    args.push(steps.to_string());
    args.push("--cfg-scale".into());
    args.push(format!("{cfg:.2}"));

    if let Some(sig) = &pack.sigmas {
        args.push("--sigmas".into());
        args.push(sig.clone());
    }
    if let Some(fs_val) = pack.flow_shift {
        args.push("--flow-shift".into());
        args.push(format!("{fs_val:.1}"));
    }
    if let Some(rng_val) = &pack.rng {
        args.push("--rng".into());
        args.push(rng_val.clone());
    }

    args.push("-W".into());
    args.push(w.to_string());
    args.push("-H".into());
    args.push(h.to_string());
    args.push("--video-frames".into());
    args.push(frames.to_string());
    args.push("--fps".into());
    args.push(fps.to_string());
    args.push("-s".into());
    args.push(seed.to_string());

    if let Some(i_path) = init_img_path {
        args.push("-i".into());
        args.push(i_path.to_string());
    }
    if let Some(e_path) = end_img_path {
        args.push("--end-img".into());
        args.push(e_path.to_string());
    }

    // Hardware-aware VRAM / offload optimization
    let vram_gb = if specs.has_gpu && specs.vram_total_mib > 0 {
        specs.vram_total_mib as f64 / 1024.0
    } else {
        0.0
    };
    let mem_mode = req.memory_mode.as_deref().unwrap_or("auto");
    let low_vram = mem_mode == "low-vram" || (!specs.unified_memory && vram_gb <= 16.0);

    args.push("--vae-tiling".into());
    args.push("--flash-attn".into());
    args.push("off,diffusion=on".into());

    if low_vram {
        args.push("--vae-tile-size".into());
        args.push("256x256".into());
        args.push("--temporal-tiling".into());
        args.push("--offload-to-cpu".into());
        if specs.has_gpu && !specs.unified_memory {
            args.push("--max-vram".into());
            args.push("-1".into());
        }
    } else if pack.min_vram_gb + 4.0 > vram_gb && !specs.unified_memory {
        args.push("--offload-to-cpu".into());
    }

    args.push("-o".into());
    args.push(out_path.to_string());
    args.push("-v".into());

    args
}

pub fn list_gallery(data_dir: &str) -> Vec<VideoGalleryItem> {
    let dir = videos_dir(data_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for e in entries.flatten() {
        if !e.file_type().map(|t| !t.is_dir()).unwrap_or(false) {
            continue;
        }
        let fn_name = e.file_name().to_string_lossy().into_owned();
        let low = fn_name.to_lowercase();
        if !(low.ends_with(".mp4") || low.ends_with(".webm") || low.ends_with(".avi")) {
            continue;
        }
        let sidecar = dir.join(format!("{fn_name}.json"));
        let size_mb = round1(
            e.metadata().map(|m| m.len() as f64 / 1_048_576.0).unwrap_or(0.0),
        );
        if let Ok(raw) = fs::read_to_string(&sidecar) {
            if let Ok(mut meta) = serde_json::from_str::<VideoGalleryItem>(&raw) {
                meta.file_name = fn_name;
                meta.size_mb = size_mb;
                items.push(meta);
                continue;
            }
        }
        items.push(VideoGalleryItem {
            file_name: fn_name,
            pack_name: "Local Video".into(),
            size_mb,
            created_at: String::new(),
            ..Default::default()
        });
    }
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.file_name.cmp(&a.file_name)));
    items
}

pub fn delete_video(data_dir: &str, name: &str) -> Result<(), String> {
    let Some(path) = safe_video_path(data_dir, name) else {
        return Err("Invalid video filename.".into());
    };
    if path.exists() {
        fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    let sidecar = videos_dir(data_dir).join(format!("{name}.json"));
    if sidecar.exists() {
        let _ = fs::remove_file(&sidecar);
    }
    Ok(())
}

impl VideoRunner {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            data_dir: RwLock::new(String::new()),
            inner: RwLock::new(RunnerInner::default()),
        })
    }

    pub async fn set_data_dir(&self, data_dir: &str) {
        *self.data_dir.write().await = data_dir.to_string();
    }

    pub async fn job_state(&self) -> VideoJobState {
        let g = self.inner.read().await;
        let mut st = g.state.clone();
        if st.generating {
            if let Some(t) = g.started_at {
                st.elapsed_sec = round1(t.elapsed().as_secs_f64());
            }
        }
        st
    }

    pub async fn gallery(&self) -> Vec<VideoGalleryItem> {
        let dir = self.data_dir.read().await.clone();
        tokio::task::spawn_blocking(move || list_gallery(&dir))
            .await
            .unwrap_or_default()
    }

    pub async fn cancel(&self, notify_tx: &broadcast::Sender<()>) {
        let pid_opt = {
            let g = self.inner.read().await;
            if let Some(tx) = &g.cancel_tx {
                let _ = tx.send(true);
            }
            g.child_pid
        };
        if let Some(pid) = pid_opt {
            let _ = tokio::task::spawn_blocking(move || platform::stop_pid(pid as i32)).await;
        }
        let _ = notify_tx.send(());
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start_render<F>(
        self: &Arc<Self>,
        req: GenerateVideoReq,
        sd_cli_path: String,
        ffmpeg_path: Option<String>,
        paths: ResolvedPackPaths,
        specs: SystemSpecs,
        paused_llm: bool,
        notify_tx: broadcast::Sender<()>,
        on_finish: F,
    ) -> Result<VideoJobState, String>
    where
        F: FnOnce(bool) + Send + 'static,
    {
        if req.prompt.trim().is_empty() {
            return Err("Enter a prompt describing the video scene and camera motion.".into());
        }
        if !Path::new(&sd_cli_path).is_file() {
            return Err("Video engine (sd-cli) is not installed yet.".into());
        }

        let data_dir = self.data_dir.read().await.clone();
        let tmp_dir = Path::new(&data_dir).join("video-tmp");
        let _ = fs::create_dir_all(&tmp_dir);
        let out_dir = videos_dir(&data_dir);
        let _ = fs::create_dir_all(&out_dir);

        let mut init_img_path = None;
        let mut end_img_path = None;
        if req.mode == "i2v" || req.mode == "flf2v" {
            let raw_init = req
                .init_image_data_url
                .as_deref()
                .ok_or_else(|| "Upload a Start Frame image for Image-to-Video.".to_string())?;
            let (bytes, ext) = decode_data_url_image(raw_init)?;
            let p = tmp_dir.join(format!("init_{}.{}", chrono::Local::now().timestamp_millis(), ext));
            fs::write(&p, bytes).map_err(|e| e.to_string())?;
            init_img_path = Some(p);
        }
        if req.mode == "flf2v" && paths.pack.supports_end_frame {
            if let Some(raw_end) = req.end_image_data_url.as_deref() {
                if !raw_end.trim().is_empty() {
                    let (bytes, ext) = decode_data_url_image(raw_end)?;
                    let p = tmp_dir.join(format!("end_{}.{}", chrono::Local::now().timestamp_millis(), ext));
                    fs::write(&p, bytes).map_err(|e| e.to_string())?;
                    end_img_path = Some(p);
                }
            }
        }

        {
            let mut g = self.inner.write().await;
            if g.state.generating {
                if let Some(p) = &init_img_path {
                    let _ = fs::remove_file(p);
                }
                if let Some(p) = &end_img_path {
                    let _ = fs::remove_file(p);
                }
                return Err("A video render is already running.".into());
            }

            let (w, h) = resolve_dimensions(&req.aspect, &req.quality, &paths.pack, &specs);
            let fps = paths
                .pack
                .fixed_fps
                .unwrap_or_else(|| req.fps.unwrap_or(paths.pack.default_fps).clamp(8, 30));
            let requested_frames = req.frames.unwrap_or_else(|| {
                req.duration_sec
                    .map(|s| s.saturating_mul(fps))
                    .unwrap_or(paths.pack.default_frames)
            });
            let frames = snap_frames(requested_frames, &paths.pack);
            let steps = req.steps.unwrap_or(paths.pack.steps).clamp(1, 100);

            let (cancel_tx, cancel_rx) = watch::channel(false);
            g.cancel_tx = Some(cancel_tx);
            g.started_at = Some(Instant::now());
            g.log_ring.clear();
            g.state = VideoJobState {
                generating: true,
                stage: "Starting video engine…".into(),
                pack_id: paths.pack.id.clone(),
                pack_name: paths.pack.name.clone(),
                mode: req.mode.clone(),
                prompt: req.prompt.trim().to_string(),
                width: w,
                height: h,
                frames,
                fps,
                steps_done: 0,
                steps_total: steps,
                progress_pct: 2.0,
                elapsed_sec: 0.0,
                eta_sec: None,
                output_file: String::new(),
                error: String::new(),
                paused_llm_for_render: paused_llm,
                log_tail: Vec::new(),
            };
            let snap = g.state.clone();
            drop(g);
            let _ = notify_tx.send(());

            let me = Arc::clone(self);
            tokio::spawn(async move {
                me.run_job(
                    req,
                    sd_cli_path,
                    ffmpeg_path,
                    paths,
                    specs,
                    data_dir,
                    init_img_path,
                    end_img_path,
                    cancel_rx,
                    paused_llm,
                    notify_tx,
                    on_finish,
                )
                .await;
            });

            Ok(snap)
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_job<F>(
        self: Arc<Self>,
        req: GenerateVideoReq,
        sd_cli_path: String,
        ffmpeg_path: Option<String>,
        paths: ResolvedPackPaths,
        specs: SystemSpecs,
        data_dir: String,
        init_img_path: Option<PathBuf>,
        end_img_path: Option<PathBuf>,
        cancel_rx: watch::Receiver<bool>,
        paused_llm: bool,
        notify_tx: broadcast::Sender<()>,
        on_finish: F,
    ) where
        F: FnOnce(bool) + Send + 'static,
    {
        let start_inst = Instant::now();
        let ts = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
        let want_audio = req.enable_audio.unwrap_or(paths.pack.supports_audio) && paths.audio_vae.is_some();
        let ext = if ffmpeg_path.is_some() {
            "mp4"
        } else if want_audio {
            "avi"
        } else {
            "webm"
        };
        let file_name = format!("vid_{ts}_{}.{ext}", paths.pack.id);
        let out_path = videos_dir(&data_dir).join(&file_name);
        let out_str = out_path.to_string_lossy().into_owned();

        let seed = req.seed.filter(|&s| s >= 0).unwrap_or_else(|| {
            let mut buf = [0u8; 4];
            let _ = getrandom::fill(&mut buf);
            (u32::from_le_bytes(buf) % 999_999_999) as i64
        });

        let init_s = init_img_path.as_ref().map(|p| p.to_string_lossy().into_owned());
        let end_s = end_img_path.as_ref().map(|p| p.to_string_lossy().into_owned());
        let args = build_sd_cli_args(
            &req,
            &paths.pack,
            &paths,
            &specs,
            &out_str,
            init_s.as_deref(),
            end_s.as_deref(),
            seed,
        );

        let engine_dir = Path::new(&sd_cli_path)
            .parent()
            .unwrap_or_else(|| Path::new("."));
        let mut cmd = Command::new(&sd_cli_path);
        cmd.args(&args)
            .current_dir(engine_dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        platform::hide_tokio_command(&mut cmd);
        if let Some(ref ff) = ffmpeg_path {
            cmd.env("SD_FFMPEG_PATH", ff);
        }
        #[cfg(target_os = "macos")]
        cmd.env("DYLD_LIBRARY_PATH", engine_dir);
        #[cfg(all(unix, not(target_os = "macos")))]
        cmd.env("LD_LIBRARY_PATH", engine_dir);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                Self::cleanup_temps(&init_img_path, &end_img_path);
                self.finish_err(&format!("Could not start sd-cli: {e}"), paused_llm, &notify_tx, on_finish)
                    .await;
                return;
            }
        };

        {
            let mut g = self.inner.write().await;
            g.child_pid = child.id();
        }

        let (line_tx, mut line_rx) = tokio::sync::mpsc::channel::<String>(64);
        let spawn_reader = |stream: Option<tokio::process::ChildStdout>,
                            tx: tokio::sync::mpsc::Sender<String>| {
            if let Some(mut s) = stream {
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let mut acc = String::new();
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        acc.push_str(&String::from_utf8_lossy(&buf[..n]));
                        while let Some(idx) = acc.find(['\n', '\r']) {
                            let line = acc[..idx].trim().to_string();
                            acc.drain(..=idx);
                            if !line.is_empty() {
                                let _ = tx.send(line).await;
                            }
                        }
                    }
                    let rem = acc.trim().to_string();
                    if !rem.is_empty() {
                        let _ = tx.send(rem).await;
                    }
                });
            }
        };
        let spawn_err_reader = |stream: Option<tokio::process::ChildStderr>,
                                tx: tokio::sync::mpsc::Sender<String>| {
            if let Some(mut s) = stream {
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let mut acc = String::new();
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        acc.push_str(&String::from_utf8_lossy(&buf[..n]));
                        while let Some(idx) = acc.find(['\n', '\r']) {
                            let line = acc[..idx].trim().to_string();
                            acc.drain(..=idx);
                            if !line.is_empty() {
                                let _ = tx.send(line).await;
                            }
                        }
                    }
                    let rem = acc.trim().to_string();
                    if !rem.is_empty() {
                        let _ = tx.send(rem).await;
                    }
                });
            }
        };

        spawn_reader(child.stdout.take(), line_tx.clone());
        spawn_err_reader(child.stderr.take(), line_tx);

        let mut step_started_at: Option<Instant> = None;
        let mut last_notify = Instant::now();
        let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                maybe_line = line_rx.recv() => {
                    let Some(line) = maybe_line else { break };
                    let (stage_opt, steps_opt) = parse_sd_progress_line(&line);
                    let mut g = self.inner.write().await;
                    if g.log_ring.len() >= 180 {
                        g.log_ring.pop_front();
                    }
                    g.log_ring.push_back(line.clone());
                    g.state.log_tail = g.log_ring.iter().cloned().collect();
                    g.state.elapsed_sec = round1(start_inst.elapsed().as_secs_f64());

                    if let Some(st_label) = stage_opt {
                        g.state.stage = st_label.to_string();
                    }
                    if let Some((cur, tot)) = steps_opt {
                        if step_started_at.is_none() && cur >= 1 {
                            step_started_at = Some(Instant::now());
                        }
                        g.state.steps_done = cur;
                        g.state.steps_total = tot;
                        g.state.progress_pct = round1(15.0 + (cur as f64 / tot as f64) * 73.0);
                        if cur > 0 && cur < tot {
                            if let Some(t0) = step_started_at {
                                let sec_per_step = t0.elapsed().as_secs_f64() / cur as f64;
                                g.state.eta_sec = Some(round1(sec_per_step * (tot - cur) as f64));
                            }
                        } else if cur == tot {
                            g.state.eta_sec = Some(0.0);
                        }
                    } else if g.state.stage.starts_with("Loading model") {
                        g.state.progress_pct = round1(g.state.progress_pct.max(6.0));
                    } else if g.state.stage.starts_with("Encoding prompt") {
                        g.state.progress_pct = round1(g.state.progress_pct.max(12.0));
                    } else if g.state.stage.starts_with("Decoding") {
                        g.state.progress_pct = round1(g.state.progress_pct.max(91.0));
                    } else if g.state.stage.starts_with("Encoding MP4") || g.state.stage.starts_with("Encoding video") {
                        g.state.progress_pct = round1(g.state.progress_pct.max(96.0));
                    }
                    drop(g);
                    if last_notify.elapsed().as_millis() >= 250 {
                        last_notify = Instant::now();
                        let _ = notify_tx.send(());
                    }
                }
                _ = heartbeat.tick() => {
                    {
                        let mut g = self.inner.write().await;
                        if g.state.generating {
                            g.state.elapsed_sec = round1(start_inst.elapsed().as_secs_f64());
                        }
                    }
                    let _ = notify_tx.send(());
                }
            }
        }

        let status = child.wait().await;
        Self::cleanup_temps(&init_img_path, &end_img_path);

        let was_cancelled = *cancel_rx.borrow();
        if was_cancelled {
            let _ = fs::remove_file(&out_path);
            let mut g = self.inner.write().await;
            g.started_at = None;
            g.child_pid = None;
            g.cancel_tx = None;
            g.state.generating = false;
            g.state.stage = "Render cancelled.".into();
            g.state.error.clear();
            let _ = notify_tx.send(());
            on_finish(paused_llm);
            return;
        }

        let exit_ok = status.map(|s| s.success()).unwrap_or(false);
        if !exit_ok || !out_path.is_file() || out_path.metadata().map(|m| m.len() < 1024).unwrap_or(true) {
            let raw_hint = {
                let g = self.inner.read().await;
                g.log_ring
                    .iter()
                    .rev()
                    .find(|l| {
                        let low = l.to_lowercase();
                        low.contains("[e]")
                            || low.contains("extends beyond")
                            || low.contains("cannot load")
                            || low.contains("cudamalloc")
                            || low.contains("error")
                            || low.contains("out of memory")
                            || low.contains("failed")
                    })
                    .cloned()
                    .unwrap_or_else(|| "Video generation failed inside sd-cli. Check Live engine output for details.".into())
            };
            let err_hint = if raw_hint.to_lowercase().contains("extends beyond") {
                format!("Incomplete/truncated model file detected — open Video Models and click Download Pack to repair it. Detail: {raw_hint}")
            } else {
                raw_hint
            };
            let _ = fs::remove_file(&out_path);
            self.finish_err(&err_hint, paused_llm, &notify_tx, on_finish)
                .await;
            return;
        }

        let render_sec = round1(start_inst.elapsed().as_secs_f64());
        let size_mb = round1(
            out_path
                .metadata()
                .map(|m| m.len() as f64 / 1_048_576.0)
                .unwrap_or(0.0),
        );
        let (w, h, frames, fps, steps) = {
            let g = self.inner.read().await;
            (
                g.state.width,
                g.state.height,
                g.state.frames,
                g.state.fps,
                g.state.steps_total,
            )
        };
        let meta = VideoGalleryItem {
            file_name: file_name.clone(),
            pack_id: paths.pack.id.clone(),
            pack_name: paths.pack.name.clone(),
            mode: req.mode.clone(),
            prompt: req.prompt.trim().to_string(),
            negative_prompt: req.negative_prompt.trim().to_string(),
            width: w,
            height: h,
            frames,
            fps,
            steps,
            cfg_scale: req.cfg_scale.unwrap_or(paths.pack.cfg_scale),
            seed,
            has_audio: want_audio,
            size_mb,
            duration_sec: round2(frames as f64 / fps.max(1) as f64),
            created_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            render_sec,
        };
        if let Ok(json_s) = serde_json::to_string_pretty(&meta) {
            let _ = fs::write(videos_dir(&data_dir).join(format!("{file_name}.json")), json_s);
        }

        {
            let mut g = self.inner.write().await;
            g.started_at = None;
            g.child_pid = None;
            g.cancel_tx = None;
            g.state.generating = false;
            g.state.progress_pct = 100.0;
            g.state.steps_done = steps;
            g.state.eta_sec = Some(0.0);
            g.state.elapsed_sec = render_sec;
            g.state.stage = format!("Completed in {render_sec}s ({size_mb} MB)");
            g.state.output_file = file_name;
            g.state.error.clear();
        }
        let _ = notify_tx.send(());
        on_finish(paused_llm);
    }

    async fn finish_err<F>(
        &self,
        err: &str,
        paused_llm: bool,
        notify_tx: &broadcast::Sender<()>,
        on_finish: F,
    ) where
        F: FnOnce(bool),
    {
        let mut g = self.inner.write().await;
        g.started_at = None;
        g.child_pid = None;
        g.cancel_tx = None;
        g.state.generating = false;
        g.state.stage = "Render failed".into();
        g.state.error = err.to_string();
        drop(g);
        let _ = notify_tx.send(());
        on_finish(paused_llm);
    }

    fn cleanup_temps(init_p: &Option<PathBuf>, end_p: &Option<PathBuf>) {
        if let Some(p) = init_p {
            let _ = fs::remove_file(p);
        }
        if let Some(p) = end_p {
            let _ = fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::catalog::find_pack;

    #[test]
    fn test_decode_data_url_image_validates_magic_bytes() {
        // Minimal 1x1 PNG header bytes (8-byte magic + IHDR prefix = 16 bytes >= 12)
        let mut png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        png_bytes.extend_from_slice(&[0u8; 8]);
        const B64_CHARS: &[u8] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut b64 = String::new();
        for ch in png_bytes.chunks(3) {
            let b0 = ch[0] as u32;
            let b1 = *ch.get(1).unwrap_or(&0) as u32;
            let b2 = *ch.get(2).unwrap_or(&0) as u32;
            let v = (b0 << 16) | (b1 << 8) | b2;
            b64.push(B64_CHARS[((v >> 18) & 63) as usize] as char);
            b64.push(B64_CHARS[((v >> 12) & 63) as usize] as char);
            b64.push(if ch.len() > 1 { B64_CHARS[((v >> 6) & 63) as usize] as char } else { '=' });
            b64.push(if ch.len() > 2 { B64_CHARS[(v & 63) as usize] as char } else { '=' });
        }
        let url = format!("data:image/png;base64,{b64}");
        let (dec, ext) = decode_data_url_image(&url).unwrap();
        assert_eq!(ext, "png");
        assert_eq!(dec, png_bytes);

        assert!(decode_data_url_image("data:image/png;base64,SGVsbG8gd29ybGQgMTIzNA==").is_err());
        assert!(decode_data_url_image("http://example.com/a.png").is_err());
    }

    #[test]
    fn test_safe_video_path_blocks_traversal() {
        assert!(safe_video_path("C:\\data", "../secret.mp4").is_none());
        assert!(safe_video_path("C:\\data", "sub\\clip.mp4").is_none());
        assert!(safe_video_path("C:\\data", "clip.exe").is_none());
        let ok = safe_video_path("C:\\data", "vid_20261214_fastwan22-5b.mp4").unwrap();
        assert!(ok.ends_with("vid_20261214_fastwan22-5b.mp4"));
    }

    #[test]
    fn test_build_sd_cli_args_low_vram_and_audio() {
        let pack = find_pack("ltx23-distilled").unwrap();
        let paths = ResolvedPackPaths {
            pack: pack.clone(),
            diffusion_model: "ltx.gguf".into(),
            vae: "vae.safetensors".into(),
            audio_vae: Some("audio.safetensors".into()),
            t5xxl: None,
            llm: Some("gemma3.gguf".into()),
            embeddings_connectors: Some("conn.safetensors".into()),
        };
        let specs = SystemSpecs {
            has_gpu: true,
            vram_total_mib: 8188,
            ram_total_gb: 31.3,
            ..Default::default()
        };
        let req = GenerateVideoReq {
            pack_id: "ltx23-distilled".into(),
            mode: "flf2v".into(),
            prompt: "cinematic ocean".into(),
            aspect: "16:9".into(),
            quality: "fast".into(),
            ..Default::default()
        };
        let args = build_sd_cli_args(
            &req,
            &pack,
            &paths,
            &specs,
            "out.mp4",
            Some("init.png"),
            Some("end.png"),
            42,
        );
        assert!(args.contains(&"vid_gen".to_string()));
        assert!(args.contains(&"--audio-vae".to_string()));
        assert!(args.contains(&"--end-img".to_string()));
        assert!(args.contains(&"--offload-to-cpu".to_string()));
        assert!(args.contains(&"--vae-tiling".to_string()));
        assert!(args.contains(&"off,diffusion=on".to_string()));
    }

    #[test]
    fn test_parse_sd_progress_line() {
        let (st, steps) = parse_sd_progress_line("  |====>   | 3/20 - 1.45s/it");
        assert_eq!(st, Some("Denoising frames…"));
        assert_eq!(steps, Some((3, 20)));

        let (st2, _) = parse_sd_progress_line("[I] Detected model family: Wan 2.2 TI2V (FastWan2.2-TI2V-5B-q6_k.gguf)");
        assert_eq!(st2, Some("Loading model weights…"));

        let (st3, _) = parse_sd_progress_line("[I] Diffusion model weights: 4017.12 MiB");
        assert_eq!(st3, Some("Loading model weights…"));
    }
}
