//! Unified Video Studio coordinator (`engine` + `catalog` + `runner`).

pub mod catalog;
pub mod engine;
pub mod runner;

use crate::platform::SystemSpecs;
use catalog::{evaluate_packs, VideoPackStatus};
use engine::{VideoEngineInstaller, VideoEngineStatus};
use runner::{GenerateVideoReq, VideoGalleryItem, VideoJobState, VideoRunner};
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoStatusPayload {
    pub ok: bool,
    pub engine: VideoEngineStatus,
    pub packs: Vec<VideoPackStatus>,
    pub job: VideoJobState,
    pub gallery: Vec<VideoGalleryItem>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoCompactSummary {
    pub engine_ready: bool,
    pub engine_installing: bool,
    pub engine_progress_pct: f64,
    pub engine_stage: String,
    pub generating: bool,
    pub stage: String,
    pub progress_pct: f64,
    pub steps_done: u32,
    pub steps_total: u32,
    pub elapsed_sec: f64,
    pub has_error: bool,
    pub gallery_count: usize,
}

pub struct VideoManager {
    pub engine: Arc<VideoEngineInstaller>,
    pub runner: Arc<VideoRunner>,
    notify_tx: broadcast::Sender<()>,
}

impl VideoManager {
    pub fn new() -> Arc<Self> {
        let (notify_tx, _) = broadcast::channel(32);
        Arc::new(Self {
            engine: VideoEngineInstaller::new(),
            runner: VideoRunner::new(),
            notify_tx,
        })
    }

    pub async fn set_data_dir(&self, data_dir: &str) {
        self.engine.set_data_dir(data_dir).await;
        self.runner.set_data_dir(data_dir).await;
    }

    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.notify_tx.subscribe()
    }

    pub fn notify_tx(&self) -> broadcast::Sender<()> {
        self.notify_tx.clone()
    }

    pub async fn compact_summary(&self) -> VideoCompactSummary {
        let bin_ready = self.engine.sd_cli_path().await.is_some();
        let (engine_installing, engine_progress_pct, engine_stage) =
            self.engine.install_snapshot().await;
        let gallery = self.runner.gallery().await;
        let job = self.runner.job_state().await;
        VideoCompactSummary {
            engine_ready: bin_ready,
            engine_installing,
            engine_progress_pct: if engine_installing {
                engine_progress_pct
            } else if bin_ready {
                100.0
            } else {
                0.0
            },
            engine_stage: if engine_installing {
                engine_stage
            } else if bin_ready {
                "Ready".into()
            } else {
                String::new()
            },
            generating: job.generating,
            stage: job.stage,
            progress_pct: job.progress_pct,
            steps_done: job.steps_done,
            steps_total: job.steps_total,
            elapsed_sec: job.elapsed_sec,
            has_error: !job.error.is_empty(),
            gallery_count: gallery.len(),
        }
    }

    pub async fn full_status<F>(
        &self,
        model_dir: &str,
        specs: &SystemSpecs,
        is_part_active: F,
    ) -> VideoStatusPayload
    where
        F: Fn(&str) -> bool,
    {
        let eng = self.engine.get_status(specs).await;
        let packs = evaluate_packs(model_dir, specs, is_part_active);
        let job = self.runner.job_state().await;
        let gallery = self.runner.gallery().await;
        VideoStatusPayload {
            ok: true,
            engine: eng,
            packs,
            job,
            gallery,
        }
    }

    pub async fn start_render<F>(
        &self,
        req: GenerateVideoReq,
        model_dir: &str,
        specs: &SystemSpecs,
        paused_llm: bool,
        on_finish: F,
    ) -> Result<VideoJobState, String>
    where
        F: FnOnce(bool) + Send + 'static,
    {
        let sd_cli = self
            .engine
            .sd_cli_path()
            .await
            .ok_or_else(|| "Install the Video Engine (stable-diffusion.cpp) first.".to_string())?;
        let paths = catalog::resolve_pack_paths(model_dir, &req.pack_id)?;
        let dir = self.engine.engine_dir().await;
        let ff = engine::detect_ffmpeg_path(&dir);
        self.runner
            .start_render(
                req,
                sd_cli,
                ff,
                paths,
                specs.clone(),
                paused_llm,
                self.notify_tx.clone(),
                on_finish,
            )
            .await
    }
}
