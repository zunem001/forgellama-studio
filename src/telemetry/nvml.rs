use crate::platform::{arch_name, get_cpu_name, get_memory_gb, is_nvidia_spark_hardware, round1};
use std::ffi::{c_char, c_void, CStr};

#[derive(Debug, Clone)]
pub struct NvmlSnapshot {
    pub gpu_name: String,
    pub vram_used_mib: i32,
    pub vram_total_mib: i32,
    pub gpu_util: Option<i32>,
    pub gpu_temp_c: i32,
    pub gpu_power_w: f64,
    pub driver_ver: String,
    pub cuda_max_ver: String,
    pub unified_memory: bool,
    pub ram_derived: bool,
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

type FnNvmlInit = unsafe extern "C" fn() -> i32;
type FnNvmlShutdown = unsafe extern "C" fn() -> i32;
type FnNvmlGetHandle = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type FnNvmlGetName = unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> i32;
type FnNvmlGetMem = unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> i32;
type FnNvmlGetUtil = unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> i32;
type FnNvmlGetTemp = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
type FnNvmlGetPower = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type FnNvmlGetDriver = unsafe extern "C" fn(*mut c_char, u32) -> i32;
type FnNvmlGetCudaVer = unsafe extern "C" fn(*mut i32) -> i32;

pub struct NvmlClient {
    lib: LibHandle,
    device: *mut c_void,
    shutdown: FnNvmlShutdown,
    get_name: FnNvmlGetName,
    get_mem: Option<FnNvmlGetMem>,
    get_util: Option<FnNvmlGetUtil>,
    get_temp: Option<FnNvmlGetTemp>,
    get_power: Option<FnNvmlGetPower>,
    get_driver: Option<FnNvmlGetDriver>,
    get_cuda: Option<FnNvmlGetCudaVer>,
    cached_name: String,
    cached_driver: String,
    cached_cuda: String,
}

// Raw library handle + NVML device handle are thread-safe to transfer once initialized behind a Mutex/single poller.
unsafe impl Send for NvmlClient {}
unsafe impl Sync for NvmlClient {}

impl Drop for NvmlClient {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
            self.lib.close();
        }
    }
}

#[cfg(windows)]
struct LibHandle(windows_sys::Win32::Foundation::HMODULE);

#[cfg(windows)]
impl LibHandle {
    unsafe fn open() -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
        for name in [
            "nvml.dll",
            r"C:\Windows\System32\nvml.dll",
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
        ] {
            let wide: Vec<u16> = std::ffi::OsStr::new(name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let h = LoadLibraryW(wide.as_ptr());
            if !h.is_null() {
                return Some(Self(h));
            }
        }
        None
    }

    unsafe fn sym(&self, name: &[u8]) -> Option<*const c_void> {
        use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
        GetProcAddress(self.0, name.as_ptr()).map(|f| f as *const c_void)
    }

    unsafe fn close(&mut self) {
        use windows_sys::Win32::Foundation::FreeLibrary;
        if !self.0.is_null() {
            FreeLibrary(self.0);
            self.0 = std::ptr::null_mut();
        }
    }
}

#[cfg(all(unix, not(target_os = "macos"), not(target_env = "musl")))]
struct LibHandle(*mut c_void);

#[cfg(all(unix, not(target_os = "macos"), not(target_env = "musl")))]
impl LibHandle {
    unsafe fn open() -> Option<Self> {
        for name in [
            b"libnvidia-ml.so.1\0".as_slice(),
            b"libnvidia-ml.so\0".as_slice(),
        ] {
            let h = libc::dlopen(name.as_ptr() as *const c_char, libc::RTLD_LAZY);
            if !h.is_null() {
                return Some(Self(h));
            }
        }
        None
    }

    unsafe fn sym(&self, name: &[u8]) -> Option<*const c_void> {
        let p = libc::dlsym(self.0, name.as_ptr() as *const c_char);
        if p.is_null() {
            None
        } else {
            Some(p as *const c_void)
        }
    }

    unsafe fn close(&mut self) {
        if !self.0.is_null() {
            libc::dlclose(self.0);
            self.0 = std::ptr::null_mut();
        }
    }
}

#[cfg(any(target_os = "macos", target_env = "musl"))]
struct LibHandle;

#[cfg(any(target_os = "macos", target_env = "musl"))]
impl LibHandle {
    unsafe fn open() -> Option<Self> {
        None
    }
    unsafe fn sym(&self, _name: &[u8]) -> Option<*const c_void> {
        None
    }
    unsafe fn close(&mut self) {}
}

impl NvmlClient {
    pub fn try_init() -> Option<Self> {
        unsafe {
            let mut lib = LibHandle::open()?;
            let init: FnNvmlInit = std::mem::transmute(
                lib.sym(b"nvmlInit_v2\0")
                    .or_else(|| lib.sym(b"nvmlInit\0"))?,
            );
            let shutdown: FnNvmlShutdown = std::mem::transmute(lib.sym(b"nvmlShutdown\0")?);
            let get_handle: FnNvmlGetHandle = std::mem::transmute(
                lib.sym(b"nvmlDeviceGetHandleByIndex_v2\0")
                    .or_else(|| lib.sym(b"nvmlDeviceGetHandleByIndex\0"))?,
            );
            let get_name: FnNvmlGetName =
                std::mem::transmute(lib.sym(b"nvmlDeviceGetName\0")?);

            if init() != 0 {
                lib.close();
                return None;
            }
            let mut dev: *mut c_void = std::ptr::null_mut();
            if get_handle(0, &mut dev) != 0 || dev.is_null() {
                shutdown();
                lib.close();
                return None;
            }

            let get_mem = lib
                .sym(b"nvmlDeviceGetMemoryInfo\0")
                .map(|p| std::mem::transmute(p));
            let get_util = lib
                .sym(b"nvmlDeviceGetUtilizationRates\0")
                .map(|p| std::mem::transmute(p));
            let get_temp = lib
                .sym(b"nvmlDeviceGetTemperature\0")
                .map(|p| std::mem::transmute(p));
            let get_power = lib
                .sym(b"nvmlDeviceGetPowerUsage\0")
                .map(|p| std::mem::transmute(p));
            let get_driver: Option<FnNvmlGetDriver> = lib
                .sym(b"nvmlSystemGetDriverVersion\0")
                .map(|p| std::mem::transmute(p));
            let get_cuda: Option<FnNvmlGetCudaVer> = lib
                .sym(b"nvmlSystemGetCudaDriverVersion_v2\0")
                .or_else(|| lib.sym(b"nvmlSystemGetCudaDriverVersion\0"))
                .map(|p| std::mem::transmute(p));

            let mut name_buf = [0 as c_char; 96];
            let cached_name = if (get_name)(dev, name_buf.as_mut_ptr(), 96) == 0 {
                CStr::from_ptr(name_buf.as_ptr())
                    .to_string_lossy()
                    .trim()
                    .to_string()
            } else {
                String::new()
            };

            let mut drv_buf = [0 as c_char; 80];
            let cached_driver = if let Some(f) = get_driver {
                if f(drv_buf.as_mut_ptr(), 80) == 0 {
                    CStr::from_ptr(drv_buf.as_ptr())
                        .to_string_lossy()
                        .trim()
                        .to_string()
                } else {
                    String::new()
                }
            } else {
                String::new()
            };

            let mut cuda_int: i32 = 0;
            let cached_cuda = if let Some(f) = get_cuda {
                if f(&mut cuda_int) == 0 && cuda_int > 0 {
                    let maj = cuda_int / 1000;
                    let min = (cuda_int % 1000) / 10;
                    format!("{maj}.{min}")
                } else {
                    String::new()
                }
            } else {
                String::new()
            };

            let _ = get_name;
            let _ = get_driver;
            let _ = get_cuda;

            Some(Self {
                lib,
                device: dev,
                shutdown,
                get_name,
                get_mem,
                get_util,
                get_temp,
                get_power,
                get_driver,
                get_cuda,
                cached_name,
                cached_driver,
                cached_cuda,
            })
        }
    }

    pub fn poll(&self) -> Option<NvmlSnapshot> {
        let _ = (&self.get_name, &self.get_driver, &self.get_cuda);
        let gpu_name = self.cached_name.clone();
        if gpu_name.is_empty() {
            return None;
        }
        let (ram_used_gb, ram_total_gb) = get_memory_gb();
        let cpu = get_cpu_name();
        let arch = arch_name();
        let is_spark = is_nvidia_spark_hardware(&cpu, &gpu_name, arch);

        let mut used_mib: i32 = 0;
        let mut tot_mib: i32 = 0;
        let mut mem_ok = false;
        if let Some(f) = self.get_mem {
            let mut mem = NvmlMemory {
                total: 0,
                free: 0,
                used: 0,
            };
            if unsafe { f(self.device, &mut mem) } == 0 && mem.total > 0 {
                tot_mib = (mem.total / 1_048_576) as i32;
                used_mib = (mem.used / 1_048_576) as i32;
                mem_ok = true;
            }
        }

        let mut unified = is_spark || (!mem_ok && arch == "arm64");
        let mut ram_derived = false;
        if !unified && !mem_ok {
            return None;
        }
        if unified {
            if !mem_ok || tot_mib <= 0 {
                if ram_total_gb > 0.0 {
                    tot_mib = (ram_total_gb * 1024.0 * 0.85).round() as i32;
                    ram_derived = true;
                }
            } else if ram_total_gb > 0.0 && (tot_mib as f64) >= ram_total_gb * 1024.0 * 0.75 {
                unified = true;
            }
            if !mem_ok || used_mib <= 0 {
                if ram_used_gb > 0.0 {
                    used_mib = (ram_used_gb * 1024.0 * 0.85).round() as i32;
                }
            }
        }
        if tot_mib <= 0 {
            return None;
        }

        let mut gpu_util: Option<i32> = None;
        if let Some(f) = self.get_util {
            let mut util = NvmlUtilization { gpu: 0, memory: 0 };
            if unsafe { f(self.device, &mut util) } == 0 {
                gpu_util = Some((util.gpu as i32).clamp(0, 100));
            }
        }

        let mut gpu_temp_c = -1;
        if let Some(f) = self.get_temp {
            let mut temp = 0u32;
            if unsafe { f(self.device, 0, &mut temp) } == 0 {
                gpu_temp_c = temp as i32;
            }
        }

        let mut gpu_power_w = -1.0;
        if let Some(f) = self.get_power {
            let mut mw = 0u32;
            if unsafe { f(self.device, &mut mw) } == 0 {
                let pv = (mw as f64) / 1000.0;
                // Guard against NVIDIA Optimus D3cold wake sentinel readings
                let is_idle_bogus = pv > 480.0 && gpu_util.map(|u| u <= 3).unwrap_or(true);
                if (0.0..=800.0).contains(&pv) && !is_idle_bogus {
                    gpu_power_w = round1(pv);
                }
            }
        }

        Some(NvmlSnapshot {
            gpu_name,
            vram_used_mib: used_mib.max(0),
            vram_total_mib: tot_mib,
            gpu_util,
            gpu_temp_c,
            gpu_power_w,
            driver_ver: self.cached_driver.clone(),
            cuda_max_ver: self.cached_cuda.clone(),
            unified_memory: unified,
            ram_derived,
        })
    }
}
