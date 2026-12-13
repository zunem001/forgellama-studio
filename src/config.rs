use crate::platform::{home_dir, os_name};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const DEFAULT_QWEN4_64K: &str = r#"-m Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf --mmproj mmproj-F16.gguf --port 9931 --host 127.0.0.1 --alias qwen4 --jinja --parallel 1 -ngl 99 -fit off -fa on -c 64000 -ctk q4_0 -ctv q4_0 -ncmoe 40 --moe-cache-mib 2048 --moe-cache-cpu-share 0.95 -b 2048 -ub 2048 --cache-ram 0 --load-mode mmap --lazy-mode on -ot "per_layer_token_embd=CPU,token_embd.weight=CPU" -t 6 -tb 16 --temp 1.0 --top-p 0.95 --top-k 20 --min-p 0.0 --metrics"#;
pub const DEFAULT_GEMMA: &str = "-m Gemma-4-E4B-Uncensored-HauhauCS-Aggressive-Q6_K_P.gguf --port 9931 --host 127.0.0.1 --alias gemma --jinja --parallel 1 --fit on -c 16384 -fa on --temp 1.0 --metrics";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    #[allow(dead_code)]
    pub llama_server: String,
    #[serde(default)]
    pub model_dir: String,
    #[serde(default)]
    pub flags: String,
    #[serde(default)]
    pub server_port: u16,
    #[serde(default)]
    pub ui_port: u16,
    #[serde(default)]
    pub active_preset: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub preset_overrides: HashMap<String, String>,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub hf_token: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallDefaults {
    #[serde(default)]
    pub model_dir: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub llama_server: String,
    #[serde(default)]
    pub auto_install_engine: bool,
}

fn re_port_flag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(^|\s)(--port|-p)\s+(\d+)").unwrap())
}

fn re_ctx_flag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|\s)(?:-c|--ctx-size)\s+(\d+)").unwrap())
}

fn re_spaces() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").unwrap())
}

fn re_metrics() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|\s)--metrics(?:\s|$)").unwrap())
}

pub fn trim_bom(b: &[u8]) -> &[u8] {
    if b.len() >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF {
        &b[3..]
    } else {
        b
    }
}

pub fn file_exists(p: &str) -> bool {
    !p.is_empty() && Path::new(p).is_file()
}

pub fn dir_exists(p: &str) -> bool {
    !p.is_empty() && Path::new(p).is_dir()
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".forgellama-write-check-{}", std::process::id()));
    match fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn should_auto_install_engine(data_dir: &str) -> bool {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("install-defaults.json"));
        }
    }
    if !data_dir.is_empty() {
        paths.push(Path::new(data_dir).join("install-defaults.json"));
    }
    for p in paths {
        if let Ok(raw) = fs::read(&p) {
            if let Ok(d) = serde_json::from_slice::<InstallDefaults>(trim_bom(&raw)) {
                if d.auto_install_engine {
                    return true;
                }
            }
        }
    }
    false
}

pub fn resolve_data_dir(override_dir: &str) -> String {
    if !override_dir.trim().is_empty() {
        let _ = fs::create_dir_all(override_dir);
        return override_dir.to_string();
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("config.json").is_file() && is_dir_writable(&cwd) {
            return cwd.to_string_lossy().into_owned();
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if (exe_dir.join("config.json").is_file() || exe_dir.join("portable.mode").is_file())
                && is_dir_writable(exe_dir)
            {
                return exe_dir.to_string_lossy().into_owned();
            }
        }
    }

    let mut base: Option<PathBuf> = None;
    match os_name() {
        "windows" => {
            if let Ok(la) = std::env::var("LOCALAPPDATA") {
                if !la.is_empty() {
                    base = Some(PathBuf::from(la).join("ForgeLlamaStudio"));
                }
            }
            if base.is_none() {
                if let Some(home) = home_dir() {
                    base = Some(home.join("AppData").join("Local").join("ForgeLlamaStudio"));
                }
            }
        }
        "darwin" => {
            if let Some(home) = home_dir() {
                base = Some(
                    home.join("Library")
                        .join("Application Support")
                        .join("ForgeLlamaStudio"),
                );
            }
        }
        _ => {
            if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
                if !xdg.is_empty() {
                    base = Some(PathBuf::from(xdg).join("forgellama-studio"));
                }
            }
            if base.is_none() {
                if let Some(home) = home_dir() {
                    base = Some(home.join(".local").join("share").join("forgellama-studio"));
                }
            }
        }
    }
    let dir = base.unwrap_or_else(|| PathBuf::from("."));
    let _ = fs::create_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

pub fn engine_binary_name() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

pub fn detect_llama_server(data_dir: &str, model_dir: &str) -> String {
    let bin = engine_binary_name();
    let mut candidates: Vec<PathBuf> = vec![Path::new(data_dir).join("engine").join(bin)];
    if !model_dir.is_empty() {
        candidates.push(Path::new(model_dir).join(bin));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("engine").join(bin));
            candidates.push(exe_dir.join(bin));
        }
    }
    match os_name() {
        "windows" => {
            candidates.push(PathBuf::from(r"D:\llama\llama-server.exe"));
            candidates.push(PathBuf::from(r"C:\llama\llama-server.exe"));
        }
        "darwin" => {
            candidates.push(PathBuf::from("/opt/homebrew/bin/llama-server"));
            candidates.push(PathBuf::from("/usr/local/bin/llama-server"));
        }
        _ => {
            candidates.push(PathBuf::from("/usr/local/bin/llama-server"));
            candidates.push(PathBuf::from("/usr/bin/llama-server"));
        }
    }
    for c in candidates {
        if c.is_file() {
            return c.to_string_lossy().into_owned();
        }
    }
    if let Ok(found) = which::which(bin) {
        return found.to_string_lossy().into_owned();
    }
    Path::new(data_dir)
        .join("engine")
        .join(bin)
        .to_string_lossy()
        .into_owned()
}

pub fn detect_default_model_dir(data_dir: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let def_path = dir.join("install-defaults.json");
            if let Ok(raw) = fs::read(&def_path) {
                if let Ok(d) = serde_json::from_slice::<InstallDefaults>(trim_bom(&raw)) {
                    if !d.model_dir.trim().is_empty() {
                        let _ = fs::create_dir_all(&d.model_dir);
                        return d.model_dir;
                    }
                }
            }
        }
    }
    if cfg!(windows) && Path::new(r"D:\llama").is_dir() {
        return r"D:\llama".to_string();
    }
    if let Some(home) = home_dir() {
        let p = home.join("ForgeLlama").join("models");
        let _ = fs::create_dir_all(&p);
        return p.to_string_lossy().into_owned();
    }
    let p = Path::new(data_dir).join("models");
    let _ = fs::create_dir_all(&p);
    p.to_string_lossy().into_owned()
}

pub fn default_config(data_dir: &str) -> Config {
    let model_dir = detect_default_model_dir(data_dir);
    let server = detect_llama_server(data_dir, &model_dir);
    let mut flags =
        "--port 9931 --host 127.0.0.1 --jinja --parallel 1 --fit on -fa on -c 16384 --metrics"
            .to_string();
    let mut active = String::new();
    let qwen_p = Path::new(&model_dir).join("Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf");
    let gemma_p =
        Path::new(&model_dir).join("Gemma-4-E4B-Uncensored-HauhauCS-Aggressive-Q6_K_P.gguf");
    if qwen_p.is_file() {
        flags = DEFAULT_QWEN4_64K.to_string();
        active = "qwen4-64k".to_string();
    } else if gemma_p.is_file() {
        flags = DEFAULT_GEMMA.to_string();
        active = "gemma-e4b".to_string();
    }
    Config {
        llama_server: server,
        model_dir,
        flags,
        server_port: 9931,
        ui_port: 18765,
        active_preset: active,
        preset_overrides: HashMap::new(),
        host: "127.0.0.1".to_string(),
        hf_token: std::env::var("HF_TOKEN").unwrap_or_default(),
    }
}

pub fn load(data_dir: &str) -> Config {
    let mut cfg = default_config(data_dir);
    let cfg_path = Path::new(data_dir).join("config.json");
    if let Ok(raw) = fs::read(&cfg_path) {
        if let Ok(loaded) = serde_json::from_slice::<Config>(trim_bom(&raw)) {
            if !loaded.llama_server.is_empty() {
                cfg.llama_server = loaded.llama_server;
            }
            if !loaded.model_dir.is_empty() {
                cfg.model_dir = loaded.model_dir;
            }
            if !loaded.flags.is_empty() {
                cfg.flags = loaded.flags;
            }
            if loaded.server_port > 0 {
                cfg.server_port = loaded.server_port;
            }
            if loaded.ui_port > 0 {
                cfg.ui_port = loaded.ui_port;
            }
            if !loaded.active_preset.is_empty() {
                cfg.active_preset = loaded.active_preset;
            }
            if !loaded.preset_overrides.is_empty() {
                cfg.preset_overrides = loaded
                    .preset_overrides
                    .into_iter()
                    .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
                    .collect();
            }
            if !loaded.host.is_empty() {
                cfg.host = loaded.host;
            }
            if !loaded.hf_token.is_empty() {
                cfg.hf_token = loaded.hf_token;
            }
        }
    }
    cfg.server_port = parse_port_from_flags(&cfg.flags, cfg.server_port);
    if !file_exists(&cfg.llama_server) {
        let detected = detect_llama_server(data_dir, &cfg.model_dir);
        if file_exists(&detected) {
            cfg.llama_server = detected;
        }
    }
    cfg
}

pub fn save(data_dir: &str, mut cfg: Config) -> Result<(), String> {
    fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    cfg.server_port = parse_port_from_flags(&cfg.flags, cfg.server_port);
    if cfg.server_port == 0 {
        cfg.server_port = 9931;
    }
    if cfg.ui_port == 0 {
        cfg.ui_port = 18765;
    }
    if cfg.host.is_empty() {
        cfg.host = "127.0.0.1".to_string();
    }
    let data = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
    let path = Path::new(data_dir).join("config.json");
    write_private_file(&path, &data).map_err(|e| e.to_string())
}

pub fn write_private_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(data)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, data)
    }
}

pub fn parse_port_from_flags(flags: &str, fallback: u16) -> u16 {
    if let Some(caps) = re_port_flag().captures(flags) {
        if let Some(m) = caps.get(3) {
            if let Ok(p) = m.as_str().parse::<u16>() {
                if p > 0 {
                    return p;
                }
            }
        }
    }
    if fallback == 0 {
        9931
    } else {
        fallback
    }
}

pub fn set_port_in_flags(flags: &str, port: u16) -> String {
    let re = re_port_flag();
    if re.is_match(flags) {
        re.replace(flags, format!("${{1}}${{2}} {port}")).into_owned()
    } else {
        format!("{} --port {port}", flags.trim())
    }
}

pub fn parse_context_from_flags(flags: &str) -> u32 {
    if let Some(caps) = re_ctx_flag().captures(flags) {
        if let Some(m) = caps.get(1) {
            if let Ok(c) = m.as_str().parse::<u32>() {
                return c;
            }
        }
    }
    0
}

pub fn normalize_flags(s: &str) -> String {
    let padded = format!(" {s} ");
    let stripped = re_metrics().replace_all(&padded, " ");
    re_spaces()
        .replace_all(stripped.trim(), " ")
        .into_owned()
}
