//! Native in-app self-updater against official GitHub Releases.

use crate::engine::{extract_tar_gz_flat, find_file_recursive};
use crate::platform::{arch_name, hide_std_command, os_name, round1};
use crate::server::APP_VERSION;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast, watch, RwLock};

pub const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/zunem001/forgellama-studio/releases/latest";

const CHECK_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Deserialize)]
struct GhReleaseAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GhLatestRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    assets: Vec<GhReleaseAsset>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    pub ok: bool,
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_name: String,
    pub release_notes: String,
    pub release_url: String,
    pub published_at: String,
    pub asset_name: String,
    #[serde(rename = "assetSizeMB")]
    pub asset_size_mb: f64,
    pub can_self_update: bool,
    pub state: String,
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
    pub last_checked_at: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateCompact {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub state: String,
    pub progress_pct: f64,
    pub stage: String,
}

#[derive(Debug)]
struct UpdaterInner {
    status: AppUpdateStatus,
    asset_url: String,
    asset_size_bytes: u64,
    fallback_name: String,
    fallback_url: String,
    fallback_size_bytes: u64,
    last_checked_instant: Option<Instant>,
    cancel_tx: Option<watch::Sender<bool>>,
}

impl Default for UpdaterInner {
    fn default() -> Self {
        Self {
            status: AppUpdateStatus {
                ok: true,
                current_version: APP_VERSION.to_string(),
                state: "idle".to_string(),
                stage: "Up to date".to_string(),
                ..Default::default()
            },
            asset_url: String::new(),
            asset_size_bytes: 0,
            fallback_name: String::new(),
            fallback_url: String::new(),
            fallback_size_bytes: 0,
            last_checked_instant: None,
            cancel_tx: None,
        }
    }
}

pub struct AppUpdater {
    inner: RwLock<UpdaterInner>,
    client: reqwest::Client,
    notify_tx: broadcast::Sender<()>,
}

impl AppUpdater {
    pub fn new() -> Arc<Self> {
        let (notify_tx, _) = broadcast::channel(16);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()
            .unwrap_or_default();
        Arc::new(Self {
            inner: RwLock::new(UpdaterInner::default()),
            client,
            notify_tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.notify_tx.subscribe()
    }

    pub async fn status(&self) -> AppUpdateStatus {
        let mut st = self.inner.read().await.status.clone();
        st.current_version = APP_VERSION.to_string();
        st
    }

    pub async fn compact_summary(&self) -> AppUpdateCompact {
        let g = self.inner.read().await;
        AppUpdateCompact {
            current_version: APP_VERSION.to_string(),
            latest_version: g.status.latest_version.clone(),
            update_available: g.status.update_available,
            state: g.status.state.clone(),
            progress_pct: g.status.progress_pct,
            stage: g.status.stage.clone(),
        }
    }

    pub async fn check_for_updates(&self, force: bool) -> AppUpdateStatus {
        {
            let g = self.inner.read().await;
            if g.status.state == "downloading"
                || g.status.state == "verifying"
                || g.status.state == "ready_to_restart"
                || g.status.state == "installer_launched"
            {
                return g.status.clone();
            }
            if !force {
                if let Some(last) = g.last_checked_instant {
                    if last.elapsed() < CHECK_TTL && !g.status.latest_version.is_empty() {
                        return g.status.clone();
                    }
                }
            }
        }

        {
            let mut g = self.inner.write().await;
            g.status.state = "checking".to_string();
            g.status.error.clear();
            g.status.stage = "Checking GitHub Releases…".to_string();
        }
        let _ = self.notify_tx.send(());

        let resp = self
            .client
            .get(RELEASES_LATEST_URL)
            .header("User-Agent", format!("ForgeLlamaStudio/{APP_VERSION}"))
            .header("Accept", "application/vnd.github+json")
            .timeout(Duration::from_secs(12))
            .send()
            .await;

        let rel: GhLatestRelease = match resp {
            Ok(r) if r.status().is_success() => match r.json::<GhLatestRelease>().await {
                Ok(parsed) => parsed,
                Err(e) => return self.finish_check_error(format!("Invalid release metadata: {e}")).await,
            },
            Ok(r) => {
                return self
                    .finish_check_error(format!("GitHub Releases returned HTTP {}", r.status().as_u16()))
                    .await;
            }
            Err(e) => return self.finish_check_error(format!("Could not reach GitHub: {e}")).await,
        };

        let latest_ver = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
        let update_avail = compare_semver(&latest_ver, APP_VERSION) == Ordering::Greater;
        let (want_direct, want_fallback) = platform_update_asset(os_name(), arch_name());
        let direct_asset = rel.assets.iter().find(|a| a.name == want_direct);
        let fallback_asset = rel.assets.iter().find(|a| a.name == want_fallback);

        let now_str = chrono_like_timestamp();
        let mut g = self.inner.write().await;
        g.status.ok = true;
        g.status.current_version = APP_VERSION.to_string();
        g.status.latest_version = latest_ver.clone();
        g.status.update_available = update_avail;
        g.status.release_name = rel.name;
        g.status.release_notes = rel.body;
        g.status.release_url = if rel.html_url.is_empty() {
            "https://github.com/zunem001/forgellama-studio/releases".to_string()
        } else {
            rel.html_url
        };
        g.status.published_at = rel.published_at;
        g.status.last_checked_at = now_str;
        g.status.error.clear();
        g.status.state = "idle".to_string();

        if let Some(da) = direct_asset {
            g.status.asset_name = da.name.clone();
            g.status.asset_size_mb = round1(da.size as f64 / 1_048_576.0);
            g.status.can_self_update = true;
            g.asset_url = da.browser_download_url.clone();
            g.asset_size_bytes = da.size;
        } else {
            g.status.asset_name = want_direct.to_string();
            g.status.asset_size_mb = 0.0;
            g.status.can_self_update = fallback_asset.is_some();
            g.asset_url.clear();
            g.asset_size_bytes = 0;
        }

        if let Some(fa) = fallback_asset {
            g.fallback_name = fa.name.clone();
            g.fallback_url = fa.browser_download_url.clone();
            g.fallback_size_bytes = fa.size;
        } else {
            g.fallback_name.clear();
            g.fallback_url.clear();
            g.fallback_size_bytes = 0;
        }

        g.status.stage = if update_avail {
            format!("ForgeLlama Studio v{latest_ver} is available")
        } else {
            format!("You are running the latest version (v{APP_VERSION})")
        };
        g.last_checked_instant = Some(Instant::now());
        let out = g.status.clone();
        drop(g);
        let _ = self.notify_tx.send(());
        out
    }

    async fn finish_check_error(&self, err: String) -> AppUpdateStatus {
        let mut g = self.inner.write().await;
        g.status.ok = false;
        g.status.current_version = APP_VERSION.to_string();
        g.status.state = "error".to_string();
        g.status.error = err;
        g.status.stage = "Update check failed".to_string();
        let out = g.status.clone();
        drop(g);
        let _ = self.notify_tx.send(());
        out
    }

    pub async fn start_install(self: &Arc<Self>, data_dir: String) -> Result<(), String> {
        {
            let st = self.inner.read().await;
            if st.status.state == "downloading" || st.status.state == "verifying" {
                return Err("An update is already in progress.".into());
            }
            if st.status.state == "ready_to_restart" {
                return Ok(());
            }
        }

        // Refresh release metadata if never fetched or stale
        let need_refresh = {
            let g = self.inner.read().await;
            g.status.latest_version.is_empty() || g.asset_url.is_empty()
        };
        if need_refresh {
            self.check_for_updates(true).await;
        }

        let (latest_ver, direct_name, direct_url, direct_sz, fb_name, fb_url, fb_sz, upd_avail) = {
            let g = self.inner.read().await;
            (
                g.status.latest_version.clone(),
                g.status.asset_name.clone(),
                g.asset_url.clone(),
                g.asset_size_bytes,
                g.fallback_name.clone(),
                g.fallback_url.clone(),
                g.fallback_size_bytes,
                g.status.update_available,
            )
        };

        if !upd_avail {
            return Err(format!("ForgeLlama Studio v{APP_VERSION} is already up to date."));
        }
        if direct_url.is_empty() && fb_url.is_empty() {
            return Err("No compatible installer asset found for this platform.".into());
        }

        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut g = self.inner.write().await;
            g.cancel_tx = Some(cancel_tx);
            g.status.ok = true;
            g.status.state = "downloading".to_string();
            g.status.progress_pct = 0.0;
            g.status.downloaded_mb = 0.0;
            g.status.total_mb = round1(direct_sz.max(fb_sz) as f64 / 1_048_576.0);
            g.status.speed_mbps = 0.0;
            g.status.error.clear();
            g.status.stage = format!("Preparing v{latest_ver} update…");
        }
        let _ = self.notify_tx.send(());

        let me = Arc::clone(self);
        tokio::spawn(async move {
            let res = me
                .run_install_worker(
                    &data_dir,
                    &latest_ver,
                    &direct_name,
                    &direct_url,
                    direct_sz,
                    &fb_name,
                    &fb_url,
                    fb_sz,
                    cancel_rx,
                )
                .await;
            let mut g = me.inner.write().await;
            g.cancel_tx = None;
            if let Err(err) = res {
                if err == "cancelled" {
                    g.status.state = "idle".to_string();
                    g.status.progress_pct = 0.0;
                    g.status.downloaded_mb = 0.0;
                    g.status.speed_mbps = 0.0;
                    g.status.error.clear();
                    g.status.stage = format!("ForgeLlama Studio v{latest_ver} is available");
                } else {
                    g.status.state = "error".to_string();
                    g.status.error = err;
                    g.status.speed_mbps = 0.0;
                    g.status.stage = "Update failed".to_string();
                }
            }
            drop(g);
            let _ = me.notify_tx.send(());
        });

        Ok(())
    }

    pub async fn cancel_install(&self) {
        let g = self.inner.read().await;
        if let Some(ref tx) = g.cancel_tx {
            let _ = tx.send(true);
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_install_worker(
        self: &Arc<Self>,
        data_dir: &str,
        latest_ver: &str,
        direct_name: &str,
        direct_url: &str,
        direct_sz: u64,
        fb_name: &str,
        fb_url: &str,
        fb_sz: u64,
        cancel_rx: watch::Receiver<bool>,
    ) -> Result<(), String> {
        let updates_dir = Path::new(data_dir).join("updates");
        fs::create_dir_all(&updates_dir).map_err(|e| format!("Failed to create updates dir: {e}"))?;

        let cur_exe = std::env::current_exe()
            .map_err(|e| format!("Cannot resolve current executable path: {e}"))?;
        let cur_dir = cur_exe
            .parent()
            .ok_or_else(|| "Cannot resolve install directory".to_string())?;
        let writable_dir = is_dir_writable(cur_dir);
        let os = os_name();

        if os == "windows" {
            if writable_dir && !direct_url.is_empty() {
                let dl_path = updates_dir.join(direct_name);
                self.stream_download(
                    direct_url,
                    direct_sz,
                    &dl_path,
                    &format!("Downloading {direct_name}…"),
                    cancel_rx,
                )
                .await?;

                self.set_stage("verifying", 95.0, "Verifying binary integrity…")
                    .await;
                if !verify_binary_magic(&dl_path, "windows") {
                    let _ = fs::remove_file(&dl_path);
                    return Err("Downloaded executable failed Windows PE header verification.".into());
                }

                let exe_name = cur_exe
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("ForgeLlamaStudio.exe");
                let staged_new = cur_dir.join(format!("{exe_name}.new"));
                let _ = fs::remove_file(&staged_new);
                fs::copy(&dl_path, &staged_new)
                    .map_err(|e| format!("Failed copying staged binary: {e}"))?;

                verify_staged_executable(&staged_new)?;
                swap_in_place(&cur_exe, &staged_new)?;
                let _ = fs::remove_file(&dl_path);
                update_windows_uninstall_version(latest_ver);

                let mut g = self.inner.write().await;
                g.status.state = "ready_to_restart".to_string();
                g.status.progress_pct = 100.0;
                g.status.speed_mbps = 0.0;
                g.status.stage = format!("v{latest_ver} verified & ready — click Restart Now to apply");
                return Ok(());
            }

            // Read-only install folder (e.g. Program Files): launch Setup Wizard for elevation
            let (use_name, use_url, use_sz) = if !fb_url.is_empty() {
                (fb_name, fb_url, fb_sz)
            } else {
                (direct_name, direct_url, direct_sz)
            };
            let dl_path = updates_dir.join(use_name);
            self.stream_download(
                use_url,
                use_sz,
                &dl_path,
                &format!("Downloading installer {use_name}…"),
                cancel_rx,
            )
            .await?;
            self.set_stage("verifying", 96.0, "Verifying installer…").await;
            if !verify_binary_magic(&dl_path, "windows") {
                let _ = fs::remove_file(&dl_path);
                return Err("Downloaded setup installer failed Windows verification.".into());
            }
            let dir_arg = format!("--dir={}", cur_dir.to_string_lossy());
            let mut cmd = Command::new(&dl_path);
            cmd.arg(&dir_arg);
            cmd.spawn()
                .map_err(|e| format!("Could not launch Setup Wizard: {e}"))?;

            let mut g = self.inner.write().await;
            g.status.state = "installer_launched".to_string();
            g.status.progress_pct = 100.0;
            g.status.speed_mbps = 0.0;
            g.status.stage = "Setup Wizard launched — follow the installer to finish updating".to_string();
            return Ok(());
        }

        if os == "linux" {
            let dl_path = updates_dir.join(direct_name);
            self.stream_download(
                direct_url,
                direct_sz,
                &dl_path,
                &format!("Downloading {direct_name}…"),
                cancel_rx,
            )
            .await?;
            self.set_stage("verifying", 94.0, "Extracting & verifying ELF binary…")
                .await;
            let extract_dir = updates_dir.join("extract");
            let _ = fs::remove_dir_all(&extract_dir);
            fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;
            extract_tar_gz_flat(&dl_path, &extract_dir)?;
            let found_bin = find_file_recursive(&extract_dir, "ForgeLlamaStudio")
                .or_else(|| find_file_recursive(&extract_dir, "forgellama-studio"))
                .ok_or_else(|| "Archive did not contain ForgeLlamaStudio binary.".to_string())?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&found_bin, fs::Permissions::from_mode(0o755));
            }
            if !verify_binary_magic(&found_bin, "linux") {
                return Err("Extracted binary failed Linux ELF header check.".into());
            }
            verify_staged_executable(&found_bin)?;
            let exe_name = cur_exe
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("ForgeLlamaStudio");
            let staged_new = cur_dir.join(format!("{exe_name}.new"));
            let _ = fs::remove_file(&staged_new);
            fs::copy(&found_bin, &staged_new)
                .map_err(|e| format!("Install directory not writable ({e})"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&staged_new, fs::Permissions::from_mode(0o755));
            }
            swap_in_place(&cur_exe, &staged_new)?;
            let _ = fs::remove_dir_all(&extract_dir);
            let _ = fs::remove_file(&dl_path);

            let mut g = self.inner.write().await;
            g.status.state = "ready_to_restart".to_string();
            g.status.progress_pct = 100.0;
            g.status.speed_mbps = 0.0;
            g.status.stage = format!("v{latest_ver} verified & ready — click Restart Now to apply");
            return Ok(());
        }

        // macOS
        let dl_path = updates_dir.join(direct_name);
        self.stream_download(
            direct_url,
            direct_sz,
            &dl_path,
            &format!("Downloading {direct_name}…"),
            cancel_rx,
        )
        .await?;
        self.set_stage("verifying", 95.0, "Mounting DMG & verifying app bundle…")
            .await;

        #[cfg(target_os = "macos")]
        {
            if let Some(app_root) = cur_exe
                .parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.parent())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("app"))
            {
                if writable_dir {
                    let mnt = updates_dir.join("mnt");
                    let _ = fs::create_dir_all(&mnt);
                    let mut attach = Command::new("hdiutil");
                    attach.args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
                        .arg(&mnt)
                        .arg(&dl_path);
                    if attach.status().map(|s| s.success()).unwrap_or(false) {
                        let dmg_bin = mnt.join("ForgeLlama Studio.app/Contents/MacOS/ForgeLlamaStudio");
                        let staged_new = cur_dir.join("ForgeLlamaStudio.new");
                        let copy_ok = dmg_bin.is_file()
                            && verify_binary_magic(&dmg_bin, "macos")
                            && fs::copy(&dmg_bin, &staged_new).is_ok();
                        let plist_src = mnt.join("ForgeLlama Studio.app/Contents/Info.plist");
                        let plist_dst = app_root.join("Contents/Info.plist");
                        if copy_ok {
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt;
                                let _ = fs::set_permissions(&staged_new, fs::Permissions::from_mode(0o755));
                            }
                            if verify_staged_executable(&staged_new).is_ok()
                                && swap_in_place(&cur_exe, &staged_new).is_ok()
                            {
                                if plist_src.is_file() {
                                    let _ = fs::copy(&plist_src, &plist_dst);
                                }
                                let _ = Command::new("hdiutil")
                                    .args(["detach", "-quiet"])
                                    .arg(&mnt)
                                    .status();
                                let _ = fs::remove_file(&dl_path);
                                let mut g = self.inner.write().await;
                                g.status.state = "ready_to_restart".to_string();
                                g.status.progress_pct = 100.0;
                                g.status.speed_mbps = 0.0;
                                g.status.stage = format!("v{latest_ver} verified & ready — click Restart Now");
                                return Ok(());
                            }
                        }
                        let _ = Command::new("hdiutil")
                            .args(["detach", "-quiet"])
                            .arg(&mnt)
                            .status();
                    }
                }
            }
            let _ = Command::new("open").arg(&dl_path).spawn();
        }

        let mut g = self.inner.write().await;
        g.status.state = "installer_launched".to_string();
        g.status.progress_pct = 100.0;
        g.status.speed_mbps = 0.0;
        g.status.stage = format!("Opened {direct_name} — drag to Applications to complete update");
        Ok(())
    }

    async fn set_stage(&self, state: &str, pct: f64, stage: &str) {
        {
            let mut g = self.inner.write().await;
            g.status.state = state.to_string();
            g.status.progress_pct = pct;
            g.status.stage = stage.to_string();
        }
        let _ = self.notify_tx.send(());
    }

    async fn stream_download(
        &self,
        url: &str,
        expected_bytes: u64,
        dest: &Path,
        label: &str,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> Result<(), String> {
        let part_path = dest.with_extension("part");
        let _ = fs::remove_file(&part_path);

        let resp = self
            .client
            .get(url)
            .header("User-Agent", format!("ForgeLlamaStudio/{APP_VERSION}"))
            .send()
            .await
            .map_err(|e| format!("Download failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("GitHub download failed with HTTP {}", resp.status().as_u16()));
        }

        let total = resp.content_length().unwrap_or(expected_bytes);
        {
            let mut g = self.inner.write().await;
            g.status.total_mb = round1(total as f64 / 1_048_576.0);
            g.status.stage = label.to_string();
        }
        let _ = self.notify_tx.send(());

        let mut file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| format!("Could not write temporary update file: {e}"))?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        let started = Instant::now();
        let mut last_emit = Instant::now();

        loop {
            tokio::select! {
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        drop(file);
                        let _ = fs::remove_file(&part_path);
                        return Err("cancelled".to_string());
                    }
                }
                chunk = stream.next() => {
                    match chunk {
                        Some(Ok(bytes)) => {
                            file.write_all(&bytes).await.map_err(|e| format!("Write error: {e}"))?;
                            downloaded += bytes.len() as u64;
                            if last_emit.elapsed() >= Duration::from_millis(200) {
                                last_emit = Instant::now();
                                let elapsed = started.elapsed().as_secs_f64().max(0.05);
                                let mbps = (downloaded as f64 / 1_048_576.0) / elapsed;
                                let pct = if total > 0 {
                                    ((downloaded as f64 / total as f64) * 92.0).min(92.0)
                                } else {
                                    25.0
                                };
                                {
                                    let mut g = self.inner.write().await;
                                    g.status.downloaded_mb = round1(downloaded as f64 / 1_048_576.0);
                                    g.status.speed_mbps = round1(mbps);
                                    g.status.progress_pct = round1(pct);
                                }
                                let _ = self.notify_tx.send(());
                            }
                        }
                        Some(Err(e)) => {
                            drop(file);
                            let _ = fs::remove_file(&part_path);
                            return Err(format!("Download interrupted: {e}"));
                        }
                        None => break,
                    }
                }
            }
        }

        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);
        let _ = fs::remove_file(dest);
        fs::rename(&part_path, dest).map_err(|e| format!("Failed finalizing download: {e}"))?;
        Ok(())
    }

    pub fn spawn_relaunch(
        &self,
        port: u16,
        port_explicit: bool,
        data_dir: &str,
        data_dir_explicit: bool,
    ) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| format!("Cannot locate executable: {e}"))?;
        let mut cmd = Command::new(&exe);
        cmd.arg(format!("--wait-pid={}", std::process::id()));
        cmd.arg("--no-browser");
        if port > 0 {
            if port_explicit {
                cmd.arg(format!("--port={port}"));
            } else {
                cmd.arg(format!("--prefer-port={port}"));
            }
        }
        if data_dir_explicit && !data_dir.trim().is_empty() {
            cmd.arg(format!("--data-dir={data_dir}"));
        }
        hide_std_command(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Failed spawning updated ForgeLlama Studio: {e}"))?;
        Ok(())
    }
}

pub fn compare_semver(a: &str, b: &str) -> Ordering {
    let parse = |s: &str| -> (u64, u64, u64) {
        let clean = s
            .trim()
            .trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("");
        let mut parts = clean.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(a).cmp(&parse(b))
}

pub fn platform_update_asset(os: &str, arch: &str) -> (&'static str, &'static str) {
    match (os, arch) {
        ("windows", "arm64" | "aarch64") => (
            "ForgeLlamaStudio-portable-windows-arm64.exe",
            "ForgeLlama-Studio-Setup-arm64.exe",
        ),
        ("windows", _) => (
            "ForgeLlamaStudio-portable-windows-amd64.exe",
            "ForgeLlama-Studio-Setup.exe",
        ),
        ("linux", "arm64" | "aarch64") => (
            "ForgeLlama-Studio-Linux-arm64.tar.gz",
            "ForgeLlama-Studio-Linux-arm64.tar.gz",
        ),
        ("linux", _) => (
            "ForgeLlama-Studio-Linux-x64.tar.gz",
            "ForgeLlama-Studio-Linux-x64.tar.gz",
        ),
        ("macos" | "darwin", "arm64" | "aarch64") => (
            "ForgeLlama-Studio-macOS-arm64.dmg",
            "ForgeLlama-Studio-macOS-arm64.dmg",
        ),
        ("macos" | "darwin", _) => (
            "ForgeLlama-Studio-macOS-x64.dmg",
            "ForgeLlama-Studio-macOS-x64.dmg",
        ),
        _ => ("", ""),
    }
}

pub fn verify_binary_magic(path: &Path, os: &str) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let Ok(meta) = f.metadata() else {
        return false;
    };
    if meta.len() < 512 * 1024 {
        return false;
    }
    let mut magic = [0u8; 4];
    if f.read_exact(&mut magic).is_err() {
        return false;
    }
    match os {
        "windows" => magic[0] == b'M' && magic[1] == b'Z',
        "linux" => magic == [0x7F, b'E', b'L', b'F'],
        "macos" | "darwin" => {
            magic == [0xCF, 0xFA, 0xED, 0xFE]
                || magic == [0xFE, 0xED, 0xFA, 0xCF]
                || magic == [0xCA, 0xFE, 0xBA, 0xBE]
                || magic == [0xBE, 0xBA, 0xFE, 0xCA]
        }
        _ => true,
    }
}

fn verify_staged_executable(bin_path: &Path) -> Result<(), String> {
    let mut cmd = Command::new(bin_path);
    cmd.arg("--version");
    hide_std_command(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("Failed launching staged update for self-check: {e}"))?;
    if !out.status.success() {
        return Err("Staged executable exited with non-zero status on --version check.".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if !text.contains("ForgeLlama Studio") {
        return Err("Staged executable did not identify as ForgeLlama Studio.".into());
    }
    Ok(())
}

fn swap_in_place(cur_exe: &Path, staged_new: &Path) -> Result<(), String> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let exe_name = cur_exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("ForgeLlamaStudio");
    let dir = cur_exe
        .parent()
        .ok_or_else(|| "Missing executable directory".to_string())?;
    let backup = dir.join(format!("{exe_name}.old.{ts}"));

    if cur_exe.exists() {
        fs::rename(cur_exe, &backup)
            .map_err(|e| format!("Could not move current binary aside for update: {e}"))?;
    }
    if let Err(e) = fs::rename(staged_new, cur_exe) {
        if backup.exists() {
            let _ = fs::rename(&backup, cur_exe);
        }
        return Err(format!("Could not install updated binary: {e}"));
    }
    Ok(())
}

pub fn cleanup_old_binaries() {
    let Ok(cur) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = cur.parent() else {
        return;
    };
    let Some(name) = cur.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let prefix = format!("{name}.old.");
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Some(fn_s) = entry.file_name().to_str() {
                if fn_s.starts_with(&prefix) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".forge_write_probe_{}", std::process::id()));
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn update_windows_uninstall_version(new_ver: &str) {
    #[cfg(target_os = "windows")]
    {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ForgeLlamaStudio";
        let mut q = Command::new("reg");
        q.args(["query", key]);
        hide_std_command(&mut q);
        if q.status().map(|s| s.success()).unwrap_or(false) {
            let mut add = Command::new("reg");
            add.args(["add", key, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", new_ver, "/f"]);
            hide_std_command(&mut add);
            let _ = add.status();
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = new_ver;
}

fn chrono_like_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_compare_semver() {
        assert_eq!(compare_semver("2.3.0", "2.2.0"), Ordering::Greater);
        assert_eq!(compare_semver("v2.3.0", "2.3.0"), Ordering::Equal);
        assert_eq!(compare_semver("2.10.0", "2.3.0"), Ordering::Greater);
        assert_eq!(compare_semver("2.2.1", "2.3.0"), Ordering::Less);
        assert_eq!(compare_semver("v3.0.0-rc1", "2.9.9"), Ordering::Greater);
    }

    #[test]
    fn test_platform_update_asset_matrix() {
        assert_eq!(
            platform_update_asset("windows", "amd64"),
            (
                "ForgeLlamaStudio-portable-windows-amd64.exe",
                "ForgeLlama-Studio-Setup.exe"
            )
        );
        assert_eq!(
            platform_update_asset("windows", "arm64"),
            (
                "ForgeLlamaStudio-portable-windows-arm64.exe",
                "ForgeLlama-Studio-Setup-arm64.exe"
            )
        );
        assert_eq!(
            platform_update_asset("linux", "amd64").0,
            "ForgeLlama-Studio-Linux-x64.tar.gz"
        );
        assert_eq!(
            platform_update_asset("macos", "arm64").0,
            "ForgeLlama-Studio-macOS-arm64.dmg"
        );
    }

    #[test]
    fn test_verify_binary_magic() {
        let dir = tempdir().unwrap();

        let win_ok = dir.path().join("ok.exe");
        let mut buf = vec![0u8; 600 * 1024];
        buf[0] = b'M';
        buf[1] = b'Z';
        fs::write(&win_ok, &buf).unwrap();
        assert!(verify_binary_magic(&win_ok, "windows"));
        assert!(!verify_binary_magic(&win_ok, "linux"));

        let elf_ok = dir.path().join("ok-elf");
        buf[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
        fs::write(&elf_ok, &buf).unwrap();
        assert!(verify_binary_magic(&elf_ok, "linux"));
        assert!(!verify_binary_magic(&elf_ok, "windows"));

        let macho_ok = dir.path().join("ok-macho");
        buf[0..4].copy_from_slice(&[0xCF, 0xFA, 0xED, 0xFE]);
        fs::write(&macho_ok, &buf).unwrap();
        assert!(verify_binary_magic(&macho_ok, "macos"));

        let too_small = dir.path().join("tiny.exe");
        fs::write(&too_small, b"MZtiny").unwrap();
        assert!(!verify_binary_magic(&too_small, "windows"));
    }
}
