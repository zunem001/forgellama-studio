#[cfg(windows)]
mod sleep_windows;
#[cfg(windows)]
mod tray_windows;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
mod darwin;

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;

use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::Arc;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSpecs {
    pub os: String,
    pub arch: String,
    pub cpu_name: String,
    pub cpu_cores: usize,
    pub cpu_util: f64,
    #[serde(rename = "ramUsedGB")]
    pub ram_used_gb: f64,
    #[serde(rename = "ramTotalGB")]
    pub ram_total_gb: f64,
    #[serde(rename = "gpuName")]
    pub gpu_name: String,
    #[serde(rename = "gpuBackend")]
    pub gpu_backend: String,
    #[serde(rename = "gpuDriver", skip_serializing_if = "String::is_empty", default)]
    pub gpu_driver: String,
    #[serde(rename = "cudaMaxVer", skip_serializing_if = "String::is_empty", default)]
    pub cuda_max_ver: String,
    #[serde(rename = "vramUsedMiB")]
    pub vram_used_mib: i32,
    #[serde(rename = "vramTotalMiB")]
    pub vram_total_mib: i32,
    #[serde(rename = "gpuUtil")]
    pub gpu_util: i32,
    #[serde(rename = "gpuTempC")]
    pub gpu_temp_c: i32,
    #[serde(rename = "gpuPowerW")]
    pub gpu_power_w: f64,
    #[serde(rename = "hasGpu")]
    pub has_gpu: bool,
    pub unified_memory: bool,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub silicon_arch: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskSpace {
    pub drive: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    #[serde(rename = "diskFreeGB")]
    pub disk_free_gb: f64,
    #[serde(rename = "diskTotalGB")]
    pub disk_total_gb: f64,
}

#[derive(Debug, Clone, Default)]
pub struct ProcessStats {
    pub alive: bool,
    pub uptime_sec: i32,
    pub ram_gb: f64,
    #[allow(dead_code)]
    pub name: String,
}

pub type Callback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct TrayCallbacks {
    pub on_open_window: Option<Callback>,
    pub on_open_chat: Option<Callback>,
    pub on_start: Option<Callback>,
    pub on_restart: Option<Callback>,
    pub on_stop: Option<Callback>,
    pub on_exit: Option<Callback>,
}

pub trait TrayController: Send + Sync {
    fn update_tooltip(&self, text: &str);
    fn stop(&self);
}

#[allow(dead_code)]
struct NoopTray;

impl TrayController for NoopTray {
    fn update_tooltip(&self, _text: &str) {}
    fn stop(&self) {}
}

pub fn os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

pub fn arch_name() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

pub fn num_cpus() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

pub fn home_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::var("USERPROFILE") {
            if !p.trim().is_empty() {
                return Some(std::path::PathBuf::from(p));
            }
        }
        if let (Ok(d), Ok(p)) = (std::env::var("HOMEDRIVE"), std::env::var("HOMEPATH")) {
            let full = format!("{d}{p}");
            if !full.trim().is_empty() {
                return Some(std::path::PathBuf::from(full));
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(std::path::PathBuf::from)
    }
}

pub fn chromium_app_args(url_str: &str, profile_dir: &str) -> Vec<String> {
    vec![
        format!("--app={url_str}"),
        "--window-size=1260,820".to_string(),
        format!("--user-data-dir={profile_dir}"),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-background-mode".to_string(),
        "--disable-extensions".to_string(),
        "--disable-features=Translate,msEdgeSidebarV2".to_string(),
    ]
}

pub fn clean_cpu_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if let Some(idx) = s.to_lowercase().find(" w/ radeon") {
        s.truncate(idx);
    }
    s = s.replace("(R)", "").replace("(TM)", "");
    let joined: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.is_empty() {
        format!("{}/{} CPU", os_name(), arch_name())
    } else {
        joined
    }
}

pub fn is_snapdragon_hardware(cpu_name: &str, gpu_name: &str) -> bool {
    let s = format!("{cpu_name} {gpu_name}").to_lowercase();
    s.contains("snapdragon")
        || s.contains("qualcomm")
        || s.contains("adreno")
        || s.contains("oryon")
}

pub fn is_nvidia_spark_hardware(cpu_name: &str, gpu_name: &str, arch: &str) -> bool {
    let s = format!("{cpu_name} {gpu_name}").to_lowercase();
    if s.contains("rtx spark")
        || s.contains("dgx spark")
        || s.contains("gb10")
        || s.contains("n1x")
        || s.contains("nvidia n1")
        || s.contains("grace")
        || s.contains("blackwell superchip")
        || s.contains("jetson thor")
        || s.contains("orin")
    {
        return true;
    }
    arch == "arm64" && s.contains("nvidia") && s.contains("spark")
}

pub fn short_model_dir_drive(dir: &str) -> String {
    #[cfg(windows)]
    {
        let bytes = dir.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' {
            return dir[..2].to_string();
        }
        if dir.starts_with(r"\\") {
            let trimmed = dir.trim_start_matches('\\');
            let mut parts = trimmed.split('\\');
            if let (Some(srv), Some(share)) = (parts.next(), parts.next()) {
                return format!(r"\\{srv}\{share}");
            }
        }
        "C:".to_string()
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        "/".to_string()
    }
}

#[allow(dead_code)]
pub fn split_command_args(s: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    for r in s.chars() {
        match in_quote {
            Some(q) => {
                if r == q {
                    in_quote = None;
                } else {
                    cur.push(r);
                }
            }
            None => {
                if r == '"' || r == '\'' {
                    in_quote = Some(r);
                } else if r == ' ' || r == '\t' || r == '\n' || r == '\r' {
                    if !cur.is_empty() {
                        args.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(r);
                }
            }
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

pub fn hide_std_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub fn hide_tokio_command(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn attach_parent_console_if_needed() {
    #[cfg(windows)]
    windows::attach_parent_console_if_needed();
}

pub fn get_cpu_name() -> String {
    #[cfg(windows)]
    {
        windows::get_cpu_name()
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_cpu_name()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_cpu_name()
    }
}

pub fn get_cpu_percent() -> f64 {
    #[cfg(windows)]
    {
        windows::get_cpu_percent()
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_cpu_percent()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_cpu_percent()
    }
}

pub fn get_memory_gb() -> (f64, f64) {
    #[cfg(windows)]
    {
        windows::get_memory_gb()
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_memory_gb()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_memory_gb()
    }
}

pub fn get_disk_space(dir: &str) -> DiskSpace {
    #[cfg(windows)]
    {
        windows::get_disk_space(dir)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_disk_space(dir)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_disk_space(dir)
    }
}

pub fn get_tcp_port_pid(port: u16) -> i32 {
    #[cfg(windows)]
    {
        windows::get_tcp_port_pid(port)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_tcp_port_pid(port)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_tcp_port_pid(port)
    }
}

pub fn get_process_stats(pid: i32) -> ProcessStats {
    #[cfg(windows)]
    {
        windows::get_process_stats(pid)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_process_stats(pid)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_process_stats(pid)
    }
}

pub fn get_process_command_line(pid: i32) -> String {
    #[cfg(windows)]
    {
        windows::get_process_command_line(pid)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_process_command_line(pid)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_process_command_line(pid)
    }
}

pub fn get_process_name(pid: i32) -> String {
    #[cfg(windows)]
    {
        windows::get_process_name(pid)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::get_process_name(pid)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::get_process_name(pid)
    }
}

pub fn detect_fallback_gpu() -> (String, i32, String) {
    #[cfg(windows)]
    {
        windows::detect_fallback_gpu()
    }
    #[cfg(target_os = "macos")]
    {
        darwin::detect_fallback_gpu()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::detect_fallback_gpu()
    }
}

pub fn start_logged_process(
    exe_path: &str,
    args: &str,
    work_dir: &str,
    log_path: &str,
) -> Result<i32, String> {
    #[cfg(windows)]
    {
        windows::start_logged_process(exe_path, args, work_dir, log_path)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::start_logged_process(exe_path, args, work_dir, log_path)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::start_logged_process(exe_path, args, work_dir, log_path)
    }
}

pub fn stop_pid(pid: i32) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::stop_pid(pid)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::stop_pid(pid)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::stop_pid(pid)
    }
}

pub fn ensure_wake_protocol(exe_path: &str) {
    #[cfg(windows)]
    windows::ensure_wake_protocol(exe_path);
    #[cfg(not(windows))]
    let _ = exe_path;
}

pub fn current_desktop_name() -> String {
    #[cfg(windows)]
    {
        windows::current_desktop_name()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

pub fn show_error_dialog(title: &str, msg: &str) {
    #[cfg(windows)]
    windows::show_error_dialog(title, msg);
    #[cfg(not(windows))]
    eprintln!("{title}: {msg}");
}

pub fn open_app_window(url_str: &str, profile_dir: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::open_platform_app_window(url_str, profile_dir)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::open_platform_app_window(url_str, profile_dir)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::open_platform_app_window(url_str, profile_dir)
    }
}

#[allow(dead_code)]
pub fn open_url(u: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::open_url(u)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::open_url(u)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::open_url(u)
    }
}

pub fn open_folder(dir: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::open_folder(dir)
    }
    #[cfg(target_os = "macos")]
    {
        darwin::open_folder(dir)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::open_folder(dir)
    }
}

pub fn create_desktop_shortcut(exe_path: &str, icon_path: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        windows::create_desktop_shortcut(exe_path, icon_path)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (exe_path, icon_path);
        Err("on macOS, drag ForgeLlama Studio.app into /Applications or your Dock".to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = (exe_path, icon_path);
        Err("use install.sh on Linux to register the desktop launcher entry".to_string())
    }
}

pub fn base_system_specs() -> SystemSpecs {
    #[cfg(windows)]
    {
        windows::base_system_specs()
    }
    #[cfg(target_os = "macos")]
    {
        darwin::base_system_specs()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::base_system_specs()
    }
}

pub fn start_tray(icon_path: &str, cb: TrayCallbacks) -> Box<dyn TrayController> {
    #[cfg(windows)]
    {
        tray_windows::start_tray(icon_path, cb)
    }
    #[cfg(not(windows))]
    {
        let _ = (icon_path, cb);
        Box::new(NoopTray)
    }
}

pub fn set_prevent_sleep(active: bool) {
    #[cfg(windows)]
    sleep_windows::set_prevent_sleep(active);

    #[cfg(not(windows))]
    set_prevent_sleep_unix(active);
}

#[cfg(not(windows))]
fn set_prevent_sleep_unix(active: bool) {
    use std::sync::Mutex;
    static SLEEP_PROC: Mutex<Option<std::process::Child>> = Mutex::new(None);
    let mut guard = SLEEP_PROC.lock().unwrap_or_else(|e| e.into_inner());
    if !active {
        if let Some(mut ch) = guard.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        return;
    }
    if guard.is_some() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(bin) = which::which("caffeinate") {
            let pid_str = std::process::id().to_string();
            if let Ok(ch) = Command::new(bin).args(["-i", "-w", &pid_str]).spawn() {
                *guard = Some(ch);
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(bin) = which::which("systemd-inhibit") {
            if let Ok(ch) = Command::new(bin)
                .args([
                    "--what=idle:sleep",
                    "--who=ForgeLlama Studio",
                    "--why=Personal AI Cloud Gateway active",
                    "sleep",
                    "infinity",
                ])
                .spawn()
            {
                *guard = Some(ch);
            }
        }
    }
}
