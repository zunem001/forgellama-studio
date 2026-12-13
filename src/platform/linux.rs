use super::{
    arch_name, chromium_app_args, clean_cpu_name, is_nvidia_spark_hardware,
    is_snapdragon_hardware, num_cpus, os_name, round1, round2, split_command_args, DiskSpace,
    ProcessStats, SystemSpecs,
};
use std::ffi::CString;
use std::fs::OpenOptions;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

pub fn get_cpu_name() -> String {
    static CACHED: OnceLock<String> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            let mut name = String::new();
            if let Ok(raw) = std::fs::read_to_string("/proc/cpuinfo") {
                for line in raw.lines() {
                    if line.starts_with("model name") || line.starts_with("Model") {
                        if let Some((_, rhs)) = line.split_once(':') {
                            name = rhs.trim().to_string();
                            break;
                        }
                    }
                }
            }
            clean_cpu_name(&name)
        })
        .clone()
}

struct LinuxCpuState {
    initialized: bool,
    idle: u64,
    total: u64,
}

static CPU_STATE: Mutex<LinuxCpuState> = Mutex::new(LinuxCpuState {
    initialized: false,
    idle: 0,
    total: 0,
});

pub fn get_cpu_percent() -> f64 {
    let Ok(raw) = std::fs::read_to_string("/proc/stat") else {
        return 0.0;
    };
    let Some(first) = raw.lines().next() else {
        return 0.0;
    };
    let fields: Vec<&str> = first.split_whitespace().collect();
    if fields.len() < 5 || fields[0] != "cpu" {
        return 0.0;
    }
    let mut total: u64 = 0;
    let mut idle: u64 = 0;
    for (i, f) in fields.iter().enumerate().skip(1) {
        let v = f.parse::<u64>().unwrap_or(0);
        total += v;
        if i == 4 || i == 5 {
            idle += v;
        }
    }
    let mut st = CPU_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.initialized {
        st.initialized = true;
        st.idle = idle;
        st.total = total;
        return 0.0;
    }
    let d_total = total.saturating_sub(st.total);
    let d_idle = idle.saturating_sub(st.idle);
    st.idle = idle;
    st.total = total;
    if d_total == 0 {
        return 0.0;
    }
    let d_busy = d_total.saturating_sub(d_idle);
    round1(((100.0 * d_busy as f64) / d_total as f64).clamp(0.0, 100.0))
}

pub fn get_memory_gb() -> (f64, f64) {
    let Ok(raw) = std::fs::read_to_string("/proc/meminfo") else {
        return (0.0, 0.0);
    };
    let mut mem_total_kb: u64 = 0;
    let mut mem_avail_kb: u64 = 0;
    for line in raw.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 2 {
            continue;
        }
        if fields[0] == "MemTotal:" {
            mem_total_kb = fields[1].parse::<u64>().unwrap_or(0);
        } else if fields[0] == "MemAvailable:" {
            mem_avail_kb = fields[1].parse::<u64>().unwrap_or(0);
        }
    }
    if mem_total_kb == 0 {
        return (0.0, 0.0);
    }
    let total_gb = round2(mem_total_kb as f64 / 1_048_576.0);
    let used_kb = mem_total_kb.saturating_sub(mem_avail_kb);
    let used_gb = round2(used_kb as f64 / 1_048_576.0);
    (used_gb, total_gb)
}

pub fn get_disk_space(dir: &str) -> DiskSpace {
    let p = if dir.is_empty() { "/" } else { dir };
    let Ok(cpath) = CString::new(p) else {
        return DiskSpace {
            drive: "/".to_string(),
            ..Default::default()
        };
    };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cpath.as_ptr(), &mut st) } != 0 {
        return DiskSpace {
            drive: "/".to_string(),
            ..Default::default()
        };
    }
    let free = (st.f_bavail as u64).saturating_mul(st.f_frsize as u64);
    let tot = (st.f_blocks as u64).saturating_mul(st.f_frsize as u64);
    DiskSpace {
        drive: "/".to_string(),
        free_bytes: free,
        total_bytes: tot,
        disk_free_gb: round2(free as f64 / 1_073_741_824.0),
        disk_total_gb: round2(tot as f64 / 1_073_741_824.0),
    }
}

pub fn get_tcp_port_pid(port: u16) -> i32 {
    let hex_port = format!(":{port:04X}");
    let mut target_inode = String::new();
    for proc_file in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(raw) = std::fs::read_to_string(proc_file) else {
            continue;
        };
        for (i, line) in raw.lines().enumerate() {
            if i == 0 {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 10
                && fields[3] == "0A"
                && fields[1].to_uppercase().ends_with(&hex_port)
            {
                target_inode = fields[9].to_string();
                break;
            }
        }
        if !target_inode.is_empty() {
            break;
        }
    }
    if target_inode.is_empty() {
        return 0;
    }
    let needle = format!("socket:[{target_inode}]");
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(ns) = name.to_str() else { continue };
        let Ok(pid) = ns.parse::<i32>() else { continue };
        let fd_dir = e.path().join("fd");
        let Ok(fds) = std::fs::read_dir(fd_dir) else {
            continue;
        };
        for fd in fds.flatten() {
            if let Ok(link) = std::fs::read_link(fd.path()) {
                if link.to_string_lossy() == needle {
                    return pid;
                }
            }
        }
    }
    0
}

pub fn get_process_stats(pid: i32) -> ProcessStats {
    if pid <= 0 {
        return ProcessStats::default();
    }
    let Ok(raw) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return ProcessStats::default();
    };
    let mut ps = ProcessStats {
        alive: true,
        ..Default::default()
    };
    if let (Some(lp), Some(rp)) = (raw.find('('), raw.rfind(')')) {
        if rp > lp {
            ps.name = raw[lp + 1..rp].to_string();
            let rest: Vec<&str> = raw[rp + 2..].split_whitespace().collect();
            if rest.len() > 20 {
                if let Ok(start_ticks) = rest[19].parse::<f64>() {
                    if let Ok(up_raw) = std::fs::read_to_string("/proc/uptime") {
                        if let Some(first) = up_raw.split_whitespace().next() {
                            if let Ok(sys_up) = first.parse::<f64>() {
                                let clk = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
                                ps.uptime_sec = (sys_up - (start_ticks / clk)).round().max(0.0) as i32;
                            }
                        }
                    }
                }
            }
        }
    }
    if let Ok(statm) = std::fs::read_to_string(format!("/proc/{pid}/statm")) {
        let fields: Vec<&str> = statm.split_whitespace().collect();
        if fields.len() >= 2 {
            if let Ok(rss_pages) = fields[1].parse::<f64>() {
                let page_sz = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as f64;
                ps.ram_gb = round2((rss_pages * page_sz) / 1_073_741_824.0);
            }
        }
    }
    ps
}

pub fn get_process_command_line(pid: i32) -> String {
    if pid <= 0 {
        return String::new();
    }
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|b| {
            String::from_utf8_lossy(&b)
                .replace('\0', " ")
                .trim()
                .to_string()
        })
        .unwrap_or_default()
}

pub fn get_process_name(pid: i32) -> String {
    get_process_stats(pid).name
}

fn read_linux_device_model() -> String {
    std::fs::read_to_string("/proc/device-tree/model")
        .map(|s| s.replace('\0', "").trim().to_string())
        .unwrap_or_default()
}

pub fn detect_fallback_gpu() -> (String, i32, String) {
    if arch_name() == "arm64" {
        let cpu = get_cpu_name();
        let model = read_linux_device_model();
        if is_snapdragon_hardware(&cpu, &model) {
            let (_, tot_gb) = get_memory_gb();
            let vram = (tot_gb * 1024.0 * 0.65).round() as i32;
            return (
                "Qualcomm Adreno GPU (Unified)".to_string(),
                vram,
                "opencl".to_string(),
            );
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        for e in entries.flatten() {
            let p = e.path().join("device/mem_info_vram_total");
            if let Ok(raw) = std::fs::read_to_string(p) {
                if let Ok(bytes) = raw.trim().parse::<u64>() {
                    if bytes > 0 {
                        return (
                            "AMD / Vulkan GPU".to_string(),
                            (bytes / 1_048_576) as i32,
                            "vulkan".to_string(),
                        );
                    }
                }
            }
        }
    }
    (String::new(), 0, "cpu".to_string())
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
    let ld = match std::env::var("LD_LIBRARY_PATH") {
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
        .env("LD_LIBRARY_PATH", ld);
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

fn find_chromium_browser() -> Option<String> {
    for bin in [
        "google-chrome",
        "chromium",
        "chromium-browser",
        "brave-browser",
        "microsoft-edge",
    ] {
        if let Ok(p) = which::which(bin) {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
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
    Command::new("xdg-open")
        .arg(u)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn open_folder(dir: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn base_system_specs() -> SystemSpecs {
    let (used, tot) = get_memory_gb();
    let cpu = get_cpu_name();
    let arch = arch_name();
    let model = read_linux_device_model();
    let silicon = if arch == "arm64" {
        "Linux ARM64".to_string()
    } else {
        "x86_64".to_string()
    };
    let mut sp = SystemSpecs {
        os: os_name().to_string(),
        arch: arch.to_string(),
        cpu_name: cpu.clone(),
        cpu_cores: num_cpus(),
        cpu_util: get_cpu_percent(),
        ram_used_gb: used,
        ram_total_gb: tot,
        gpu_backend: "cpu".to_string(),
        gpu_temp_c: -1,
        gpu_power_w: -1.0,
        silicon_arch: silicon,
        ..Default::default()
    };
    if arch == "arm64" {
        if is_nvidia_spark_hardware(&cpu, &model, arch) {
            sp.silicon_arch = "NVIDIA Spark ARM64".to_string();
        } else if is_snapdragon_hardware(&cpu, &model) && tot > 0.0 {
            sp.silicon_arch = "Snapdragon ARM64".to_string();
            sp.has_gpu = true;
            sp.unified_memory = true;
            sp.gpu_backend = "opencl".to_string();
            sp.gpu_name = "Qualcomm Adreno GPU (Unified)".to_string();
            sp.vram_total_mib = (tot * 1024.0 * 0.65).round() as i32;
            sp.vram_used_mib = (used * 1024.0 * 0.65).round() as i32;
        }
    }
    sp
}
