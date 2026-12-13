//! Cloud GPU SSH profile validation, command parser, and session cost/reminder math.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const DEFAULT_REMINDER_HOURS: f64 = 2.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: i32,
    #[serde(default = "default_user")]
    pub user: String,
    #[serde(default)]
    pub key_path: String,
    #[serde(default = "default_remote_port")]
    pub remote_port: i32,
    #[serde(default = "default_local_port")]
    pub local_port: i32,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub hourly_rate: f64,
    #[serde(default = "default_reminder")]
    pub reminder_hours: f64,
}

fn default_ssh_port() -> i32 {
    22
}
fn default_user() -> String {
    "root".to_string()
}
fn default_remote_port() -> i32 {
    18080
}
fn default_local_port() -> i32 {
    9932
}
fn default_reminder() -> f64 {
    DEFAULT_REMINDER_HOURS
}

impl Default for Profile {
    fn default() -> Self {
        default_profile()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub profile: Profile,
    pub active: bool,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub session: String,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub error: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub model: String,
    #[serde(skip_serializing_if = "is_zero_i32", default)]
    pub context: i32,
    pub seconds: f64,
    pub cost: f64,
    pub reminder: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub retry_at: Option<i64>,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

pub fn home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::var("USERPROFILE") {
            if !p.trim().is_empty() {
                return PathBuf::from(p);
            }
        }
        if let (Ok(d), Ok(p)) = (std::env::var("HOMEDRIVE"), std::env::var("HOMEPATH")) {
            return PathBuf::from(format!("{}{}", d, p));
        }
    }
    if let Ok(h) = std::env::var("HOME") {
        if !h.trim().is_empty() {
            return PathBuf::from(h);
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn default_key_path() -> String {
    home_dir()
        .join(".ssh")
        .join("forgellama_cloud_ed25519")
        .to_string_lossy()
        .to_string()
}

pub fn expand_tilde(raw: &str) -> String {
    let s = raw.trim();
    if s == "~" {
        return home_dir().to_string_lossy().to_string();
    }
    if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
        return home_dir().join(rest).to_string_lossy().to_string();
    }
    s.to_string()
}

pub fn default_profile() -> Profile {
    Profile {
        name: "Cloud GPU".to_string(),
        host: String::new(),
        ssh_port: 22,
        user: "root".to_string(),
        key_path: default_key_path(),
        remote_port: 18080,
        local_port: 9932,
        alias: String::new(),
        hourly_rate: 0.0,
        reminder_hours: DEFAULT_REMINDER_HOURS,
    }
}

fn host_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9.-]{0,252}$").unwrap())
}

fn user_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}$").unwrap())
}

pub fn normalize_profile(p: &mut Profile) {
    p.name = p.name.trim().to_string();
    if p.name.is_empty() {
        p.name = "Cloud GPU".to_string();
    }
    p.host = strip_brackets(p.host.trim()).to_string();
    if p.ssh_port == 0 {
        p.ssh_port = 22;
    }
    p.user = p.user.trim().to_string();
    if p.user.is_empty() {
        p.user = "root".to_string();
    }
    p.key_path = expand_tilde(&p.key_path);
    if p.key_path.is_empty() {
        p.key_path = default_key_path();
    }
    if p.remote_port == 0 {
        p.remote_port = 18080;
    }
    if p.local_port == 0 {
        p.local_port = 9932;
    }
    p.alias = p.alias.trim().to_string();
    if !p.hourly_rate.is_finite() || p.hourly_rate < 0.0 {
        p.hourly_rate = 0.0;
    }
    if !p.reminder_hours.is_finite() || p.reminder_hours < 0.0 {
        p.reminder_hours = DEFAULT_REMINDER_HOURS;
    }
}

fn strip_brackets(h: &str) -> &str {
    h.strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(h)
}

pub fn validate_profile(p: &Profile, require_host: bool) -> Result<(), String> {
    if p.host.is_empty() {
        if require_host {
            return Err("Host is required.".to_string());
        }
    } else {
        let is_ip = p.host.parse::<IpAddr>().is_ok();
        if !is_ip && !host_regex().is_match(&p.host) {
            return Err("Host must be a valid hostname or IP address.".to_string());
        }
    }
    if !user_regex().is_match(&p.user) {
        return Err("SSH user contains invalid characters.".to_string());
    }
    for (label, port) in [
        ("SSH port", p.ssh_port),
        ("Remote port", p.remote_port),
        ("Local port", p.local_port),
    ] {
        if !(1..=65535).contains(&port) {
            return Err(format!("{} must be between 1 and 65535.", label));
        }
    }
    if p.key_path.is_empty() || !Path::new(&p.key_path).is_absolute() {
        return Err("SSH key path must be an absolute file path.".to_string());
    }
    if !p.hourly_rate.is_finite() || p.hourly_rate < 0.0 || p.hourly_rate > 1_000_000.0 {
        return Err("Hourly rate must be between 0 and 1,000,000.".to_string());
    }
    if !p.reminder_hours.is_finite() || p.reminder_hours < 0.0 || p.reminder_hours > 1_000_000.0 {
        return Err("Reminder hours must be non-negative.".to_string());
    }
    Ok(())
}

pub fn ssh_fields(input: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            Some('"') => {
                if c == '"' {
                    quote = None;
                } else if c == '\\' {
                    if let Some(&next) = chars.peek() {
                        if next == '"' || next == '\\' {
                            cur.push(chars.next().unwrap());
                        } else {
                            cur.push('\\');
                        }
                    } else {
                        cur.push('\\');
                    }
                } else {
                    cur.push(c);
                }
            }
            Some(_) => unreachable!(),
            None => {
                if c.is_whitespace() {
                    if in_token {
                        out.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                } else if c == '\'' || c == '"' {
                    in_token = true;
                    quote = Some(c);
                } else if c == '\\' {
                    in_token = true;
                    if let Some(&next) = chars.peek() {
                        if next.is_whitespace() || next == '"' || next == '\'' || next == '\\' {
                            cur.push(chars.next().unwrap());
                        } else {
                            cur.push('\\');
                        }
                    } else {
                        cur.push('\\');
                    }
                } else {
                    in_token = true;
                    cur.push(c);
                }
            }
        }
    }
    if quote.is_some() {
        return Err("Unterminated quote in SSH command.".to_string());
    }
    if in_token {
        out.push(cur);
    }
    Ok(out)
}

fn is_two_arg_ssh_opt(ch: char) -> bool {
    matches!(
        ch,
        'B' | 'b'
            | 'c'
            | 'D'
            | 'E'
            | 'e'
            | 'F'
            | 'I'
            | 'i'
            | 'J'
            | 'L'
            | 'l'
            | 'm'
            | 'O'
            | 'o'
            | 'p'
            | 'Q'
            | 'R'
            | 'S'
            | 'W'
            | 'w'
    )
}

fn apply_port_forward(p: &mut Profile, spec: &str) {
    // Supported forms:
    //   local_port:host:remote_port
    //   bind_addr:local_port:host:remote_port
    let parts: Vec<&str> = spec.split(':').collect();
    if parts.len() == 3 {
        if let Ok(lp) = parts[0].parse::<i32>() {
            if (1..=65535).contains(&lp) {
                p.local_port = lp;
            }
        }
        if let Ok(rp) = parts[2].parse::<i32>() {
            if (1..=65535).contains(&rp) {
                p.remote_port = rp;
            }
        }
    } else if parts.len() >= 4 {
        if let Ok(lp) = parts[parts.len() - 3].parse::<i32>() {
            if (1..=65535).contains(&lp) {
                p.local_port = lp;
            }
        }
        if let Ok(rp) = parts[parts.len() - 1].parse::<i32>() {
            if (1..=65535).contains(&rp) {
                p.remote_port = rp;
            }
        }
    }
}

pub fn parse_ssh_command(raw: &str) -> Result<Profile, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Paste an ssh command first.".to_string());
    }
    if trimmed.len() > 8192 {
        return Err("SSH command is too long (max 8192 chars).".to_string());
    }

    let args = ssh_fields(trimmed)?;
    if args.is_empty() {
        return Err("Empty SSH command.".to_string());
    }

    let bin = Path::new(&args[0])
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if bin != "ssh" && bin != "ssh.exe" {
        return Err("Command must begin with `ssh` (e.g. `ssh root@1.2.3.4 -p 22`).".to_string());
    }

    let mut prof = default_profile();
    let mut destination: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            if i + 1 < args.len() && destination.is_none() {
                destination = Some(args[i + 1].clone());
            }
            break;
        }
        if arg.starts_with('-') && arg.len() > 1 {
            let mut chars = arg[1..].chars();
            let first = chars.next().unwrap();
            let rest: String = chars.collect();
            if is_two_arg_ssh_opt(first) {
                let val = if !rest.is_empty() {
                    rest
                } else {
                    i += 1;
                    if i >= args.len() {
                        return Err(format!("Missing value for SSH flag -{}", first));
                    }
                    args[i].clone()
                };
                match first {
                    'p' => {
                        prof.ssh_port = val
                            .parse::<i32>()
                            .map_err(|_| format!("Invalid SSH port: {}", val))?;
                    }
                    'l' => {
                        prof.user = val;
                    }
                    'i' => {
                        prof.key_path = expand_tilde(&val);
                    }
                    'L' => {
                        apply_port_forward(&mut prof, &val);
                    }
                    _ => {}
                }
            }
            i += 1;
            continue;
        }
        if destination.is_none() {
            destination = Some(arg.clone());
        }
        i += 1;
    }

    let dest = destination.ok_or_else(|| "No destination host found in SSH command.".to_string())?;
    let dest = dest.strip_prefix("ssh://").unwrap_or(&dest);
    let dest = dest.split('/').next().unwrap_or(dest);

    if let Some((u, h)) = dest.rsplit_once('@') {
        if !u.trim().is_empty() {
            prof.user = u.trim().to_string();
        }
        prof.host = h.trim().to_string();
    } else {
        prof.host = dest.trim().to_string();
    }

    // Handle ssh://host:port if port was in destination and -p wasn't set
    if !prof.host.starts_with('[') && prof.host.matches(':').count() == 1 {
        if let Some((h, port_s)) = prof.host.rsplit_once(':') {
            if let Ok(port) = port_s.parse::<i32>() {
                prof.host = h.to_string();
                if prof.ssh_port == 22 {
                    prof.ssh_port = port;
                }
            }
        }
    }

    normalize_profile(&mut prof);
    validate_profile(&prof, true)?;
    Ok(prof)
}

pub fn ssh_args(p: &Profile, known_hosts: &Path) -> Vec<String> {
    let slash_kh = known_hosts.to_string_lossy().replace('\\', "/");
    vec![
        "-F".to_string(),
        "none".to_string(),
        "-N".to_string(),
        "-T".to_string(),
        "-i".to_string(),
        p.key_path.clone(),
        "-p".to_string(),
        p.ssh_port.to_string(),
        "-L".to_string(),
        format!("127.0.0.1:{}:127.0.0.1:{}", p.local_port, p.remote_port),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "IdentitiesOnly=yes".to_string(),
        "-o".to_string(),
        "ServerAliveInterval=30".to_string(),
        "-o".to_string(),
        "ConnectTimeout=10".to_string(),
        "-o".to_string(),
        "ExitOnForwardFailure=yes".to_string(),
        "-o".to_string(),
        format!("UserKnownHostsFile=\"{}\"", slash_kh),
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
        "--".to_string(),
        format!("{}@{}", p.user, p.host),
    ]
}

pub fn ssh_error(stderr: &str, exit_err: Option<&str>) -> String {
    let low = stderr.to_ascii_lowercase();
    if low.contains("permission denied") || low.contains("publickey") {
        return "SSH authentication rejected — add your ForgeLlama Cloud GPU public key to ~/.ssh/authorized_keys on the remote host.".to_string();
    }
    if low.contains("remote host identification has changed")
        || low.contains("host key verification failed")
    {
        return "Remote host SSH fingerprint changed or failed host key verification.".to_string();
    }
    if low.contains("connection refused") {
        return "SSH connection refused — verify the host IP, SSH port, and running SSH server.".to_string();
    }
    if low.contains("timed out") || low.contains("timeout") {
        return "SSH connection timed out — verify host address, port, and firewall rules.".to_string();
    }
    if low.contains("could not resolve hostname")
        || low.contains("name or service not known")
        || low.contains("no such host")
    {
        return "Could not resolve SSH hostname.".to_string();
    }
    if low.contains("load key")
        || low.contains("invalid format")
        || (low.contains("no such file") && low.contains("identity"))
    {
        return "Could not load SSH private key file.".to_string();
    }
    if low.contains("address already in use") || low.contains("cannot listen to port") {
        return "Local tunnel port is already in use — pick another local port.".to_string();
    }
    if low.contains("administratively prohibited") || low.contains("open failed") {
        return "SSH tunnel forwarding failed — verify llama-server is listening on the remote port.".to_string();
    }
    if let Some(line) = stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
    {
        return line.to_string();
    }
    exit_err
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("SSH tunnel exited unexpectedly.")
        .to_string()
}

pub fn estimate(hourly_rate: f64, reminder_hours: f64, elapsed_seconds: f64) -> (f64, bool) {
    let secs = if elapsed_seconds.is_finite() && elapsed_seconds > 0.0 {
        elapsed_seconds
    } else {
        0.0
    };
    let cost = if hourly_rate.is_finite() && hourly_rate > 0.0 && secs > 0.0 {
        (hourly_rate * (secs / 3600.0) * 100.0).round() / 100.0
    } else {
        0.0
    };
    let reminder = reminder_hours.is_finite()
        && reminder_hours > 0.0
        && secs >= reminder_hours * 3600.0;
    (cost, reminder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ssh_command() {
        let cmd = r#"ssh -i ~/.ssh/id_test -p 41234 root@198.51.100.42 -L 9944:127.0.0.1:18080"#;
        let p = parse_ssh_command(cmd).expect("valid ssh command");
        assert_eq!(p.user, "root");
        assert_eq!(p.host, "198.51.100.42");
        assert_eq!(p.ssh_port, 41234);
        assert_eq!(p.local_port, 9944);
        assert_eq!(p.remote_port, 18080);
        assert!(Path::new(&p.key_path).is_absolute());
        assert!(p.key_path.ends_with("id_test"));

        // IPv6 bracket handling and bad command rejection
        let ipv6 = parse_ssh_command("ssh ubuntu@[2001:db8::1] -p 2222").unwrap();
        assert_eq!(ipv6.user, "ubuntu");
        assert_eq!(ipv6.host, "2001:db8::1");
        assert_eq!(ipv6.ssh_port, 2222);

        assert!(parse_ssh_command("curl https://example.com").is_err());
        assert!(parse_ssh_command("ssh -p 99999 root@1.2.3.4").is_err());
    }

    #[test]
    fn test_ssh_error() {
        let perm = ssh_error("Permission denied (publickey,keyboard-interactive).", None);
        assert!(perm.contains("authorized_keys"), "got: {}", perm);

        let refused = ssh_error("ssh: connect to host 1.2.3.4 port 22: Connection refused\n", None);
        assert!(refused.contains("refused"), "got: {}", refused);

        let in_use = ssh_error("bind [127.0.0.1]:9932: Address already in use", None);
        assert!(in_use.contains("already in use"), "got: {}", in_use);

        let fallback = ssh_error("", Some("exit status 255"));
        assert_eq!(fallback, "exit status 255");
    }

    #[test]
    fn test_estimate() {
        let (cost, rem) = estimate(2.50, 2.0, 3600.0);
        assert_eq!(cost, 2.50);
        assert!(!rem);

        let (cost2, rem2) = estimate(1.23, 2.0, 7200.0);
        assert_eq!(cost2, 2.46);
        assert!(rem2);

        let (cost3, rem3) = estimate(0.0, 0.0, 10000.0);
        assert_eq!(cost3, 0.0);
        assert!(!rem3);
    }
}
