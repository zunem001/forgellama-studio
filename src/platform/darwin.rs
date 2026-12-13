use super::{
    arch_name, chromium_app_args, clean_cpu_name, num_cpus, os_name, round1, round2,
    split_command_args, DiskSpace, ProcessStats, SystemSpecs,
};
use std::ffi::CString;
use std::fs::OpenOptions;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub fn get_cpu_name() -> String {
    static CACHED: OnceLock<String> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            let mut name = Command::new("sysctl")
                .args(["-n", "machdep.cpu.brand_string"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            if name.is_empty() && arch_name() == "arm64" {
                name = "Apple Silicon".to_string();
            }
            clean_cpu_name(&name)
        })
        .clone()
}

pub fn get_cpu_percent() -> f64 {
    let Ok(out) = Command::new("ps").args(["-A", "-o", "%cpu"]).output() else {
        return 0.0;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let total: f64 = text
        .lines()
        .filter_map(|l| l.trim().parse::<f64>().ok())
        .sum();
    round1((total / num_cpus().max(1) as f64).clamp(0.0, 100.0))
}

pub fn get_memory_gb() -> (f64, f64) {
    let Ok(out) = Command::new("sysctl").args(["-n", "hw.memsize"]).output() else {
        return (0.0, 0.0);
    };
    let Ok(tot_bytes) = String::from_utf8_lossy(&out.stdout).trim().parse::<u64>() else {
        return (0.0, 0.0);
    };
    if tot_bytes == 0 {
        return (0.0, 0.0);
    }
    let total_gb = round2(tot_bytes as f64 / 1_073_741_824.0);
    let Ok(vm_out) = Command::new("vm_stat").output() else {
        return (round2(total_gb * 0.4), total_gb);
    };
    let vm_text = String::from_utf8_lossy(&vm_out.stdout);
    let mut page_size: u64 = 4096;
    let mut active: u64 = 0;
    let mut wired: u64 = 0;
    let mut compressed: u64 = 0;
    for line in vm_text.lines() {
        if line.contains("page size of") {
            let fields: Vec<&str> = line.split_whitespace().collect();
            for i in 0..fields.len().saturating_sub(1) {
                if fields[i] == "of" {
                    if let Ok(ps) = fields[i + 1].parse::<u64>() {
                        if ps > 0 {
                            page_size = ps;
                        }
                    }
                }
            }
            continue;
        }
        let parse_pages = |prefix: &str| -> Option<u64> {
            let rest = line.strip_prefix(prefix)?;
            rest.trim().trim_end_matches('.').parse::<u64>().ok()
        };
        if let Some(v) = parse_pages("Pages active:") {
            active = v;
        } else if let Some(v) = parse_pages("Pages wired down:") {
            wired = v;
        } else if let Some(v) = parse_pages("Pages occupied by compressor:") {
            compressed = v;
        }
    }
    let used_bytes = (active + wired + compressed)
        .saturating_mul(page_size)
        .min(tot_bytes);
    (round2(used_bytes as f64 / 1_073_741_824.0), total_gb)
}

pub fn get_disk_space(dir: &str) -> DiskSpace {
    let p = if dir.is_empty() { "/" } else { dir };
    let Ok(cpath) = CString::new(p) else {
        return DiskSpace {
            drive: "/".to_string(),
            ..Default::default()
        };
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(cpath.as_ptr(), &mut st) } != 0 {
        return DiskSpace {
            drive: "/".to_string(),
            ..Default::default()
        };
    }
    let free = (st.f_bavail as u64).saturating_mul(st.f_bsize as u64);
    let tot = (st.f_blocks as u64).saturating_mul(st.f_bsize as u64);
    DiskSpace {
        drive: "/".to_string(),
        free_bytes: free,
        total_bytes: tot,
        disk_free_gb: round2(free as f64 / 1_073_741_824.0),
        disk_total_gb: round2(tot as f64 / 1_073_741_824.0),
    }
}

pub fn get_tcp_port_pid(port: u16) -> i32 {
    let Ok(out) = Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])
        .output()
    else {
        return 0;
    };
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0)
}

pub fn get_process_stats(pid: i32) -> ProcessStats {
    if pid <= 0 {
        return ProcessStats::default();
    }
    let Ok(out) = Command::new("ps")
        .args(["-o", "etimes=,rss=,comm=", "-p", &pid.to_string()])
        .output()
    else {
        return ProcessStats::default();
    };
    if !out.status.success() {
        return ProcessStats::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let fields: Vec<&str> = text.split_whitespace().collect();
    if fields.len() < 2 {
        return ProcessStats::default();
    }
    let up = fields[0].parse::<i32>().unwrap_or(0);
    let rss_kb = fields[1].parse::<f64>().unwrap_or(0.0);
    let name = fields
        .get(2)
        .and_then(|s| Path::new(s).file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    ProcessStats {
        alive: true,
        uptime_sec: up,
        ram_gb: round2(rss_kb / 1_048_576.0),
        name,
    }
}

pub fn get_process_command_line(pid: i32) -> String {
    if pid <= 0 {
        return String::new();
    }
    Command::new("ps")
        .args(["-o", "args=", "-p", &pid.to_string()])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub fn get_process_name(pid: i32) -> String {
    get_process_stats(pid).name
}

pub fn detect_fallback_gpu() -> (String, i32, String) {
    if arch_name() == "arm64" {
        let (_, tot_gb) = get_memory_gb();
        let vram = (tot_gb * 1024.0 * 0.75).round() as i32;
        return (
            format!("{} (Metal Unified)", get_cpu_name()),
            vram,
            "metal".to_string(),
        );
    }
    ("macOS GPU (Metal)".to_string(), 0, "metal".to_string())
}

pub fn start_logged_process(
    exe_path: &str,
    args: &str,
    work_dir: &str,
    log_path: &str,
) -> Result<i32, String> {
    if let Some(parent) = Path::new(log_path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|e| e.to_string())?;
    let err_file = log_file.try_clone().map_err(|e| e.to_string())?;
    let argv = split_command_args(args);

    let exe_dir = Path::new(exe_path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or(".");
    let dyld = match std::env::var("DYLD_LIBRARY_PATH") {
        Ok(existing) if !existing.is_empty() => format!("{exe_dir}:{existing}"),
        _ => exe_dir.to_string(),
    };

    let mut cmd = Command::new(exe_path);
    cmd.args(argv)
        .current_dir(work_dir)
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(err_file))
        .env("NO_COLOR", "1")
        .env("LLAMA_ARG_LOG_COLORS", "off")
        .env("LLAMA_ARG_ENDPOINT_METRICS", "1")
        .env("DYLD_LIBRARY_PATH", dyld);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let child = cmd.spawn().map_err(|e| e.to_string())?;
    Ok(child.id() as i32)
}

pub fn stop_pid(pid: i32) -> Result<(), String> {
    if pid <= 0 {
        return Ok(());
    }
    let r = unsafe { libc::kill(pid, libc::SIGTERM) };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

fn find_chromium_browser() -> Option<&'static str> {
    [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ]
    .into_iter()
    .find(|p| Path::new(p).is_file())
}

pub fn open_platform_app_window(url_str: &str, profile_dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(profile_dir);
    if let Some(browser) = find_chromium_browser() {
        if Command::new(browser)
            .args(chromium_app_args(url_str, profile_dir))
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
    }
    open_url(url_str)
}

pub fn open_url(u: &str) -> Result<(), String> {
    Command::new("open")
        .arg(u)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn open_folder(dir: &str) -> Result<(), String> {
    Command::new("open")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn base_system_specs() -> SystemSpecs {
    let (used, tot) = get_memory_gb();
    let arch = arch_name();
    let cpu = get_cpu_name();
    let silicon = if arch == "arm64" {
        "Apple Silicon".to_string()
    } else {
        "Intel x64".to_string()
    };
    let mut sp = SystemSpecs {
        os: os_name().to_string(),
        arch: arch.to_string(),
        cpu_name: cpu.clone(),
        cpu_cores: num_cpus(),
        cpu_util: get_cpu_percent(),
        ram_used_gb: used,
        ram_total_gb: tot,
        gpu_backend: "metal".to_string(),
        gpu_temp_c: -1,
        gpu_power_w: -1.0,
        silicon_arch: silicon,
        ..Default::default()
    };
    if arch == "arm64" && tot > 0.0 {
        sp.has_gpu = true;
        sp.unified_memory = true;
        sp.gpu_name = format!("{cpu} (Metal)");
        sp.vram_total_mib = (tot * 1024.0 * 0.75).round() as i32;
        sp.vram_used_mib = (used * 1024.0 * 0.75).round() as i32;
    }
    sp
}
