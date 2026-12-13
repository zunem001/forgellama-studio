use super::{
    arch_name, chromium_app_args, clean_cpu_name, is_nvidia_spark_hardware,
    is_snapdragon_hardware, num_cpus, os_name, round1, round2, short_model_dir_drive, DiskSpace,
    ProcessStats, SystemSpecs,
};
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, BOOL, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, RECT,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetFileType, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_UNKNOWN, OPEN_ALWAYS,
};
use windows_sys::Win32::System::Console::{
    AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_WRITE, REG_SZ,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    GetThreadDesktop, GetUserObjectInformationW, UOI_NAME,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetCurrentThreadId, GetExitCodeProcess, GetProcessTimes, GetSystemTimes,
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    CREATE_NO_WINDOW, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, PROCESS_VM_READ, STARTF_USESHOWWINDOW,
    STARTF_USESTDHANDLES, STARTUPINFOW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClassNameW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, MessageBoxW,
    SetForegroundWindow, ShowWindow, MB_ICONERROR, MB_OK, SW_HIDE, SW_RESTORE, SW_SHOWNORMAL,
};

const STILL_ACTIVE: u32 = 259;

fn to_wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn from_wide_slice(slice: &[u16]) -> String {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..len])
        .to_string_lossy()
        .into_owned()
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

pub fn attach_parent_console_if_needed() {
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h == INVALID_HANDLE_VALUE || GetFileType(h) == FILE_TYPE_UNKNOWN {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

pub fn get_cpu_name() -> String {
    static CACHED: OnceLock<String> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            let sub = to_wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
            let val = to_wide("ProcessorNameString");
            let mut hkey: HKEY = ptr::null_mut();
            let mut name = String::new();
            unsafe {
                if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey)
                    == 0
                {
                    let mut buf = [0u16; 256];
                    let mut sz = (buf.len() * 2) as u32;
                    let mut typ: u32 = 0;
                    if RegQueryValueExW(
                        hkey,
                        val.as_ptr(),
                        ptr::null(),
                        &mut typ,
                        buf.as_mut_ptr() as *mut u8,
                        &mut sz,
                    ) == 0
                    {
                        name = from_wide_slice(&buf);
                    }
                    RegCloseKey(hkey);
                }
            }
            clean_cpu_name(&name)
        })
        .clone()
}

struct CpuTimesState {
    initialized: bool,
    idle: u64,
    kernel: u64,
    user: u64,
}

static CPU_STATE: Mutex<CpuTimesState> = Mutex::new(CpuTimesState {
    initialized: false,
    idle: 0,
    kernel: 0,
    user: 0,
});

pub fn get_cpu_percent() -> f64 {
    let mut idle = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut kernel = idle;
    let mut user = idle;
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    if ok == 0 {
        return 0.0;
    }
    let i_now = filetime_to_u64(idle);
    let k_now = filetime_to_u64(kernel);
    let u_now = filetime_to_u64(user);

    let mut st = CPU_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.initialized {
        st.initialized = true;
        st.idle = i_now;
        st.kernel = k_now;
        st.user = u_now;
        return 0.0;
    }
    let d_idle = i_now.saturating_sub(st.idle);
    let d_kernel = k_now.saturating_sub(st.kernel);
    let d_user = u_now.saturating_sub(st.user);
    st.idle = i_now;
    st.kernel = k_now;
    st.user = u_now;

    let d_sys = d_kernel.saturating_add(d_user);
    if d_sys == 0 {
        return 0.0;
    }
    let d_busy = d_sys.saturating_sub(d_idle);
    let pct = ((100.0 * d_busy as f64) / (d_sys as f64)).clamp(0.0, 100.0);
    round1(pct)
}

pub fn get_memory_gb() -> (f64, f64) {
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
    if ok == 0 {
        return (0.0, 0.0);
    }
    let total_gb = round2(m.ullTotalPhys as f64 / 1_073_741_824.0);
    let used_gb = round2((m.ullTotalPhys.saturating_sub(m.ullAvailPhys)) as f64 / 1_073_741_824.0);
    (used_gb, total_gb)
}

pub fn get_disk_space(dir: &str) -> DiskSpace {
    let p = if dir.is_empty() { "C:\\" } else { dir };
    let drive = short_model_dir_drive(p);
    let query_path = if p.len() >= 2 && p.as_bytes()[1] == b':' {
        format!("{}\\", &p[..2])
    } else {
        p.to_string()
    };
    let wpath = to_wide(&query_path);
    let mut free_avail: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut total_free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wpath.as_ptr(),
            &mut free_avail,
            &mut total_bytes,
            &mut total_free,
        )
    };
    if ok == 0 {
        return DiskSpace {
            drive,
            ..Default::default()
        };
    }
    DiskSpace {
        drive,
        free_bytes: free_avail,
        total_bytes,
        disk_free_gb: round2(free_avail as f64 / 1_073_741_824.0),
        disk_total_gb: round2(total_bytes as f64 / 1_073_741_824.0),
    }
}

pub fn get_tcp_port_pid(port: u16) -> i32 {
    let mut size: u32 = 0;
    unsafe {
        GetExtendedTcpTable(
            ptr::null_mut(),
            &mut size,
            1,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
    }
    if size < 4 {
        return 0;
    }
    let mut buf = vec![0u8; size as usize];
    let ret = unsafe {
        GetExtendedTcpTable(
            buf.as_mut_ptr() as *mut _,
            &mut size,
            1,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if ret != 0 || buf.len() < 4 {
        return 0;
    }
    let count = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let row_size = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
    for i in 0..count {
        let off = 4 + i * row_size;
        if off + row_size > buf.len() {
            break;
        }
        let row = unsafe { ptr::read_unaligned(buf.as_ptr().add(off) as *const MIB_TCPROW_OWNER_PID) };
        let local_port = (((row.dwLocalPort & 0xFF) << 8) | ((row.dwLocalPort >> 8) & 0xFF)) as u16;
        if local_port == port {
            return row.dwOwningPid as i32;
        }
    }
    0
}

pub fn get_process_stats(pid: i32) -> ProcessStats {
    if pid <= 0 {
        return ProcessStats::default();
    }
    let mut h: HANDLE =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid as u32) };
    if h.is_null() {
        h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
        if h.is_null() {
            return ProcessStats::default();
        }
    }

    let mut exit_code: u32 = 0;
    let alive = unsafe {
        let got = GetExitCodeProcess(h, &mut exit_code);
        got == 0 || exit_code == STILL_ACTIVE
    };
    if !alive {
        unsafe { CloseHandle(h) };
        return ProcessStats::default();
    }

    let mut ps = ProcessStats {
        alive: true,
        ..Default::default()
    };

    let (mut ct, mut et, mut kt, mut ut) = unsafe {
        let z: FILETIME = std::mem::zeroed();
        (z, z, z, z)
    };
    if unsafe { GetProcessTimes(h, &mut ct, &mut et, &mut kt, &mut ut) } != 0 {
        let ft_u64 = filetime_to_u64(ct);
        // FILETIME is 100ns intervals since 1601-01-01; Unix epoch offset is 11644473600s
        let unix_100ns = ft_u64.saturating_sub(116_444_736_000_000_000);
        let now_100ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_nanos() / 100) as u64)
            .unwrap_or(unix_100ns);
        let sec = (now_100ns.saturating_sub(unix_100ns) / 10_000_000) as i32;
        ps.uptime_sec = sec.max(0);
    }

    let mut pmc: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    if unsafe { GetProcessMemoryInfo(h, &mut pmc, pmc.cb) } != 0 {
        ps.ram_gb = round2(pmc.WorkingSetSize as f64 / 1_073_741_824.0);
    }

    unsafe { CloseHandle(h) };
    ps
}

// Fast native Win32 NtQueryInformationProcess(ProcessCommandLineInformation = 60)
// Reads target process command line in <0.05ms without spawning PowerShell.
static CMD_CACHE: Mutex<Option<(i32, String)>> = Mutex::new(None);

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

type NtQueryInfoFn =
    unsafe extern "system" fn(HANDLE, u32, *mut u8, u32, *mut u32) -> i32;

pub fn get_process_command_line(pid: i32) -> String {
    if pid <= 0 {
        return String::new();
    }
    if let Some((cpid, ref val)) = *CMD_CACHE.lock().unwrap_or_else(|e| e.into_inner()) {
        if cpid == pid && !val.is_empty() {
            return val.clone();
        }
    }

    let mut res = query_cmdline_ntdll(pid);
    if res.is_empty() {
        // Fallback for cross-session / restricted tokens where NtQueryInformationProcess denied
        let script = format!(
            "(Get-CimInstance Win32_Process -Filter 'ProcessId = {}' -ErrorAction SilentlyContinue).CommandLine",
            pid
        );
        if let Ok(out) = Command::new("powershell.exe")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if out.status.success() {
                res = String::from_utf8_lossy(&out.stdout).trim().to_string();
            }
        }
    }

    if !res.is_empty() {
        *CMD_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((pid, res.clone()));
    }
    res
}

fn query_cmdline_ntdll(pid: i32) -> String {
    unsafe {
        let ntdll = to_wide("ntdll.dll");
        let h_nt = GetModuleHandleW(ntdll.as_ptr());
        if h_nt.is_null() {
            return String::new();
        }
        let proc_addr = GetProcAddress(h_nt, b"NtQueryInformationProcess\0".as_ptr());
        let Some(func) = proc_addr else {
            return String::new();
        };
        let nt_query: NtQueryInfoFn = std::mem::transmute(func);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if h.is_null() {
            return String::new();
        }
        let mut needed: u32 = 0;
        let _ = nt_query(h, 60, ptr::null_mut(), 0, &mut needed);
        let cap = (needed as usize).max(4096).min(131072);
        let mut buf = vec![0u8; cap];
        let mut out_len: u32 = 0;
        let status = nt_query(h, 60, buf.as_mut_ptr(), buf.len() as u32, &mut out_len);
        CloseHandle(h);
        if status != 0 || buf.len() < std::mem::size_of::<UnicodeString>() {
            return String::new();
        }
        let us = &*(buf.as_ptr() as *const UnicodeString);
        if us.length == 0 || us.buffer.is_null() {
            return String::new();
        }
        let words = (us.length as usize) / 2;
        let base_addr = buf.as_ptr() as usize;
        let buf_addr = us.buffer as usize;
        if buf_addr < base_addr || buf_addr + words * 2 > base_addr + buf.len() {
            return String::new();
        }
        let slice = std::slice::from_raw_parts(us.buffer, words);
        OsString::from_wide(slice)
            .to_string_lossy()
            .trim()
            .to_string()
    }
}

pub fn get_process_name(pid: i32) -> String {
    if pid <= 0 {
        return String::new();
    }
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
    if h.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(h) };
    if ok == 0 || size == 0 {
        return String::new();
    }
    let full = OsString::from_wide(&buf[..size as usize])
        .to_string_lossy()
        .into_owned();
    Path::new(&full)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

fn read_hklm_reg_bytes(sub_key: &str, value_name: &str) -> Option<(Vec<u8>, u32)> {
    let sk = to_wide(sub_key);
    let vn = to_wide(value_name);
    let mut hkey: HKEY = ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sk.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
            return None;
        }
        let mut buf = [0u8; 512];
        let mut sz = buf.len() as u32;
        let mut typ: u32 = 0;
        let r = RegQueryValueExW(
            hkey,
            vn.as_ptr(),
            ptr::null(),
            &mut typ,
            buf.as_mut_ptr(),
            &mut sz,
        );
        RegCloseKey(hkey);
        if r != 0 || sz == 0 {
            return None;
        }
        Some((buf[..sz as usize].to_vec(), typ))
    }
}

fn decode_utf16_bytes(b: &[u8]) -> String {
    if b.len() < 2 {
        return String::new();
    }
    let u16s: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    from_wide_slice(&u16s).trim().to_string()
}

fn read_hklm_video_controller() -> (String, i32) {
    const CLASS_BASE: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut best_score: i64 = -1;
    let mut best_name = String::new();
    let mut best_vram: i32 = 0;

    for i in 0..8 {
        let sub = format!(r"{CLASS_BASE}\{i:04}");
        let desc_bytes = read_hklm_reg_bytes(&sub, "DriverDesc")
            .or_else(|| read_hklm_reg_bytes(&sub, "HardwareInformation.AdapterString"));
        let Some((bytes, _)) = desc_bytes else {
            continue;
        };
        let name = decode_utf16_bytes(&bytes);
        if name.is_empty() {
            continue;
        }
        let low = name.to_lowercase();
        if low.contains("parsec")
            || low.contains("microsoft basic")
            || low.contains("virtual")
            || low.contains("remote")
        {
            continue;
        }
        let mut vram_mib: i32 = 0;
        if let Some((qb, _)) = read_hklm_reg_bytes(&sub, "HardwareInformation.qwMemorySize") {
            if qb.len() >= 8 {
                let qw = u64::from_le_bytes(qb[..8].try_into().unwrap());
                vram_mib = (qw / 1_048_576) as i32;
            }
        } else if let Some((mb, _)) = read_hklm_reg_bytes(&sub, "HardwareInformation.MemorySize") {
            if mb.len() >= 4 {
                let dw = u32::from_le_bytes(mb[..4].try_into().unwrap());
                vram_mib = (dw / 1_048_576) as i32;
            }
        }
        let mut score = vram_mib as i64;
        if low.contains("nvidia") {
            score += 200_000;
        } else if low.contains("adreno") || low.contains("qualcomm") || low.contains("snapdragon") {
            score += 120_000;
        } else if low.contains("radeon") || low.contains("amd") || low.contains("arc") {
            score += 100_000;
        } else if low.contains("intel") {
            score += 50_000;
        }
        if score > best_score {
            best_score = score;
            best_name = name;
            best_vram = vram_mib;
        }
    }
    (best_name, best_vram)
}

pub fn detect_fallback_gpu() -> (String, i32, String) {
    static CACHED: OnceLock<(String, i32)> = OnceLock::new();
    let (gpu_name, gpu_vram) = CACHED.get_or_init(|| {
        let (rn, rv) = read_hklm_video_controller();
        if !rn.is_empty() {
            return (rn, rv);
        }
        if let Ok(out) = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                r#"Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Parsec|Microsoft Basic|Virtual' } | Sort-Object AdapterRAM -Descending | Select-Object -First 1 | ForEach-Object { "$($_.Name)|$([math]::Round($_.AdapterRAM/1MB))" }"#,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let parts: Vec<&str> = text.trim().split('|').collect();
            if parts.len() >= 2 {
                let n = parts[0].trim().to_string();
                let v = parts[1].trim().parse::<i32>().unwrap_or(0);
                return (n, v);
            }
        }
        (String::new(), 0)
    });

    if gpu_name.is_empty() {
        return (String::new(), 0, "cpu".to_string());
    }
    let low = gpu_name.to_lowercase();
    if low.contains("nvidia") {
        return (gpu_name.clone(), *gpu_vram, "cuda".to_string());
    }
    if low.contains("adreno") || low.contains("qualcomm") || low.contains("snapdragon") {
        let mut vram = *gpu_vram;
        if arch_name() == "arm64" {
            if vram < 2048 {
                let (_, tot_gb) = get_memory_gb();
                vram = (tot_gb * 1024.0 * 0.65).round() as i32;
            }
            return (gpu_name.clone(), vram, "opencl".to_string());
        }
        return (gpu_name.clone(), vram, "vulkan".to_string());
    }
    if low.contains("amd") || low.contains("radeon") || low.contains("intel") || low.contains("arc") {
        return (gpu_name.clone(), *gpu_vram, "vulkan".to_string());
    }
    (gpu_name.clone(), *gpu_vram, "cpu".to_string())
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
    let wlog = to_wide(log_path);
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    let h_log = unsafe {
        CreateFileW(
            wlog.as_ptr(),
            FILE_APPEND_DATA | PROCESS_SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &sa,
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if h_log == INVALID_HANDLE_VALUE {
        return Err(format!(
            "failed to open log handle {log_path}: {}",
            std::io::Error::last_os_error()
        ));
    }

    static ENV_LOCK: Mutex<()> = Mutex::new(());
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prev_no_color = std::env::var_os("NO_COLOR");
    let prev_colors = std::env::var_os("LLAMA_ARG_LOG_COLORS");
    let prev_metrics = std::env::var_os("LLAMA_ARG_ENDPOINT_METRICS");
    std::env::set_var("NO_COLOR", "1");
    std::env::set_var("LLAMA_ARG_LOG_COLORS", "off");
    std::env::set_var("LLAMA_ARG_ENDPOINT_METRICS", "1");

    let cmd_str = format!("\"{}\" {}", exe_path, args.trim());
    let wapp = to_wide(exe_path);
    let mut wcmd = to_wide(&cmd_str);
    let wdir = to_wide(work_dir);

    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.dwFlags = STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES;
    si.wShowWindow = SW_HIDE as u16;
    si.hStdOutput = h_log;
    si.hStdError = h_log;

    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let res = unsafe {
        CreateProcessW(
            wapp.as_ptr(),
            wcmd.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            CREATE_NO_WINDOW,
            ptr::null(),
            wdir.as_ptr(),
            &si,
            &mut pi,
        )
    };
    let last_err = std::io::Error::last_os_error();

    restore_env("NO_COLOR", prev_no_color);
    restore_env("LLAMA_ARG_LOG_COLORS", prev_colors);
    restore_env("LLAMA_ARG_ENDPOINT_METRICS", prev_metrics);
    unsafe { CloseHandle(h_log) };

    if res == 0 {
        return Err(format!("CreateProcess failed for {exe_path}: {last_err}"));
    }
    let pid = pi.dwProcessId as i32;
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(pid)
}

fn restore_env(k: &str, prev: Option<OsString>) {
    match prev {
        Some(v) => std::env::set_var(k, v),
        None => std::env::remove_var(k),
    }
}

pub fn stop_pid(pid: i32) -> Result<(), String> {
    if pid <= 0 {
        return Ok(());
    }
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid as u32);
        if !h.is_null() {
            let ok = TerminateProcess(h, 1);
            if ok != 0 {
                let _ = WaitForSingleObject(h, 2500);
                CloseHandle(h);
                return Ok(());
            }
            CloseHandle(h);
        }
    }
    let out = Command::new("taskkill.exe")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if out.success() {
        Ok(())
    } else {
        Err(format!("failed to stop PID {pid}"))
    }
}

pub fn ensure_wake_protocol(exe_path: &str) {
    if exe_path.trim().is_empty() {
        return;
    }
    let set_val = |sub_key: &str, name: &str, val: &str| {
        let sk = to_wide(sub_key);
        let mut hkey: HKEY = ptr::null_mut();
        let mut disp: u32 = 0;
        unsafe {
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sk.as_ptr(),
                0,
                ptr::null(),
                0,
                KEY_WRITE,
                ptr::null(),
                &mut hkey,
                &mut disp,
            ) != 0
            {
                return;
            }
            let vn_wide;
            let vn_ptr = if name.is_empty() {
                ptr::null()
            } else {
                vn_wide = to_wide(name);
                vn_wide.as_ptr()
            };
            let val_w = to_wide(val);
            RegSetValueExW(
                hkey,
                vn_ptr,
                0,
                REG_SZ,
                val_w.as_ptr() as *const u8,
                (val_w.len() * 2) as u32,
            );
            RegCloseKey(hkey);
        }
    };
    set_val(r"Software\Classes\forgellama", "", "URL:ForgeLlama Studio Protocol");
    set_val(r"Software\Classes\forgellama", "URL Protocol", "");
    set_val(r"Software\Classes\forgellama\DefaultIcon", "", &format!("\"{exe_path}\",0"));
    set_val(
        r"Software\Classes\forgellama\shell\open\command",
        "",
        &format!("\"{exe_path}\" --background-wake \"%1\""),
    );
}

pub fn current_desktop_name() -> String {
    unsafe {
        let tid = GetCurrentThreadId();
        if tid == 0 {
            return String::new();
        }
        let h_desk = GetThreadDesktop(tid);
        if h_desk.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 256];
        let mut needed: u32 = 0;
        let ok = GetUserObjectInformationW(
            h_desk as *mut _,
            UOI_NAME as i32,
            buf.as_mut_ptr() as *mut _,
            (buf.len() * 2) as u32,
            &mut needed,
        );
        if ok == 0 {
            return String::new();
        }
        from_wide_slice(&buf).trim().to_string()
    }
}

pub fn show_error_dialog(title: &str, msg: &str) {
    if !current_desktop_name().eq_ignore_ascii_case("Default") {
        eprintln!("{title}: {msg}");
        return;
    }
    let wt = to_wide(title);
    let wm = to_wide(msg);
    unsafe {
        MessageBoxW(ptr::null_mut(), wm.as_ptr(), wt.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

fn read_hkcu_string(sub_key: &str, value_name: &str) -> String {
    let sk = to_wide(sub_key);
    let vn = to_wide(value_name);
    let mut hkey: HKEY = ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, sk.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
            return String::new();
        }
        let mut buf = [0u16; 256];
        let mut sz = (buf.len() * 2) as u32;
        let mut typ: u32 = 0;
        let r = RegQueryValueExW(
            hkey,
            vn.as_ptr(),
            ptr::null(),
            &mut typ,
            buf.as_mut_ptr() as *mut u8,
            &mut sz,
        );
        RegCloseKey(hkey);
        if r != 0 {
            return String::new();
        }
        from_wide_slice(&buf).trim().to_string()
    }
}

fn find_chromium_browser() -> Option<String> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    for env_k in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Ok(v) = std::env::var(env_k) {
            let t = v.trim().to_string();
            if !t.is_empty() && seen.insert(t.to_lowercase()) {
                roots.push(t);
            }
        }
    }
    let chrome = r"Google\Chrome\Application\chrome.exe";
    let brave = r"BraveSoftware\Brave-Browser\Application\brave.exe";
    let edge = r"Microsoft\Edge\Application\msedge.exe";
    let prog_id = read_hkcu_string(
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        "ProgId",
    )
    .to_lowercase();
    let rels = if prog_id.contains("chrome") {
        [chrome, brave, edge]
    } else if prog_id.contains("brave") {
        [brave, chrome, edge]
    } else if prog_id.contains("msedge") {
        [edge, chrome, brave]
    } else {
        [chrome, edge, brave]
    };
    for rel in rels {
        for r in &roots {
            let full = Path::new(r).join(rel);
            if full.is_file() {
                return Some(full.to_string_lossy().into_owned());
            }
        }
    }
    None
}

fn extract_url_host_port(u: &str) -> String {
    let mut s = u.trim();
    if let Some(i) = s.find("://") {
        s = &s[i + 3..];
    }
    if let Some(i) = s.find(['/', '?', '#']) {
        s = &s[..i];
    }
    s.to_string()
}

fn window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        OsString::from_wide(&buf[..n as usize])
            .to_string_lossy()
            .into_owned()
    }
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        OsString::from_wide(&buf[..n as usize])
            .to_string_lossy()
            .into_owned()
    }
}

fn activate_window(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
    }
}

struct EnumSearch {
    frag_lower: String,
    target_pid: i32,
    check_visible_rect: bool,
    found: HWND,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut EnumSearch);
    if ctx.check_visible_rect {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
    }
    let cls = window_class(hwnd);
    if !cls.starts_with("Chrome_WidgetWin") {
        return 1;
    }
    if ctx.check_visible_rect {
        let mut rc: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut rc);
        if (rc.right - rc.left) < 200 || (rc.bottom - rc.top) < 200 {
            return 1;
        }
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        let title_lower = window_text(hwnd).to_lowercase();
        if (ctx.target_pid > 0 && wpid as i32 == ctx.target_pid)
            || title_lower.contains("forgellama")
            || (!ctx.frag_lower.is_empty() && title_lower.contains(&ctx.frag_lower))
        {
            ctx.found = hwnd;
            return 0;
        }
    } else {
        let title_lower = window_text(hwnd).to_lowercase();
        if title_lower.contains("forgellama studio")
            || (!ctx.frag_lower.is_empty() && title_lower.contains(&ctx.frag_lower))
        {
            ctx.found = hwnd;
            return 0;
        }
    }
    1
}

fn focus_existing_app_window(port_frag: &str) -> bool {
    let mut ctx = EnumSearch {
        frag_lower: port_frag.trim().to_lowercase(),
        target_pid: 0,
        check_visible_rect: false,
        found: ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_windows_cb), &mut ctx as *mut EnumSearch as LPARAM);
    }
    if !ctx.found.is_null() {
        activate_window(ctx.found);
        return true;
    }
    false
}

fn find_visible_browser_window(target_pid: i32, port_frag: &str) -> HWND {
    let mut ctx = EnumSearch {
        frag_lower: port_frag.trim().to_lowercase(),
        target_pid,
        check_visible_rect: true,
        found: ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_windows_cb), &mut ctx as *mut EnumSearch as LPARAM);
    }
    ctx.found
}

pub fn open_platform_app_window(url_str: &str, profile_dir: &str) -> Result<(), String> {
    let host_port = extract_url_host_port(url_str);
    if focus_existing_app_window(&host_port) {
        return Ok(());
    }
    let _ = std::fs::create_dir_all(profile_dir);
    if let Some(browser) = find_chromium_browser() {
        if let Ok(child) = Command::new(&browser)
            .args(chromium_app_args(url_str, profile_dir))
            .spawn()
        {
            let pid = child.id() as i32;
            if !current_desktop_name().eq_ignore_ascii_case("Default") {
                std::thread::sleep(Duration::from_millis(200));
                return Ok(());
            }
            let deadline = Instant::now() + Duration::from_millis(3500);
            while Instant::now() < deadline {
                if focus_existing_app_window(&host_port) {
                    return Ok(());
                }
                let hwnd = find_visible_browser_window(pid, &host_port);
                if !hwnd.is_null() {
                    activate_window(hwnd);
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
    open_url(url_str)
}

pub fn open_url(u: &str) -> Result<(), String> {
    let wverb = to_wide("open");
    let wtarget = to_wide(u);
    let r = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            wverb.as_ptr(),
            wtarget.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (r as usize) > 32 {
        return Ok(());
    }
    Command::new("explorer.exe")
        .arg(u)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn open_folder(dir: &str) -> Result<(), String> {
    Command::new("explorer.exe")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn create_desktop_shortcut(exe_path: &str, icon_path: &str) -> Result<String, String> {
    let exe_esc = exe_path.replace('\'', "''");
    let dir_esc = Path::new(exe_path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
        .replace('\'', "''");
    let ico_esc = icon_path.replace('\'', "''");
    let ps_script = format!(
        r#"
$desk = [Environment]::GetFolderPath('Desktop')
$lnk = Join-Path $desk 'ForgeLlama Studio.lnk'
$sh = New-Object -ComObject WScript.Shell
$sc = $sh.CreateShortcut($lnk)
$sc.TargetPath = '{exe_esc}'
$sc.WorkingDirectory = '{dir_esc}'
$sc.Description = 'ForgeLlama Studio — Native Local LLM Workstation'
if (Test-Path '{ico_esc}') {{ $sc.IconLocation = '{ico_esc},0' }}
$sc.Save()
Write-Output $lnk
"#
    );
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn base_system_specs() -> SystemSpecs {
    let (used, tot) = get_memory_gb();
    let cpu = get_cpu_name();
    let arch = arch_name();
    let silicon = if arch == "arm64" {
        "Windows ARM64".to_string()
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
        let (g_name, _, _) = detect_fallback_gpu();
        if is_nvidia_spark_hardware(&cpu, &g_name, arch) {
            sp.silicon_arch = "NVIDIA Spark ARM64".to_string();
        } else if is_snapdragon_hardware(&cpu, &g_name) && tot > 0.0 {
            sp.silicon_arch = "Snapdragon ARM64".to_string();
            sp.has_gpu = true;
            sp.unified_memory = true;
            sp.gpu_backend = "opencl".to_string();
            sp.gpu_name = if !g_name.is_empty() {
                g_name
            } else {
                "Qualcomm Adreno GPU (Unified)".to_string()
            };
            sp.vram_total_mib = (tot * 1024.0 * 0.65).round() as i32;
            sp.vram_used_mib = (used * 1024.0 * 0.65).round() as i32;
        }
    }
    sp
}
