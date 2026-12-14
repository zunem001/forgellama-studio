//! ForgeLlama Studio — Native Rust workstation runtime & service daemon.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod advisor;
mod assets;
mod cloudgpu;
mod config;
mod engine;
mod gateway;
mod hf;
mod models;
mod optimizer;
mod platform;
mod qrcode;
mod server;
mod telemetry;
mod updater;
mod video;

use server::{App, APP_VERSION};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

const PREFERRED_PORTS: [u16; 5] = [18765, 18766, 18767, 27121, 27122];

#[derive(Debug, Default)]
struct CliArgs {
    port: u16,
    port_explicit: bool,
    prefer_port: u16,
    wait_pid: i32,
    data_dir: String,
    data_dir_explicit: bool,
    no_browser: bool,
    open_browser: bool,
    wake: bool,
    self_test: bool,
    show_version: bool,
}

fn parse_args() -> CliArgs {
    let mut cli = CliArgs::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(val) = arg.strip_prefix("--port=") {
            if let Ok(p) = val.parse::<u16>() {
                cli.port = p;
                cli.port_explicit = true;
            }
        } else if arg == "--port" || arg == "-p" {
            if let Some(val) = args.next() {
                if let Ok(p) = val.parse::<u16>() {
                    cli.port = p;
                    cli.port_explicit = true;
                }
            }
        } else if let Some(val) = arg.strip_prefix("--prefer-port=") {
            if let Ok(p) = val.parse::<u16>() {
                cli.prefer_port = p;
            }
        } else if let Some(val) = arg.strip_prefix("--wait-pid=") {
            if let Ok(pid) = val.parse::<i32>() {
                cli.wait_pid = pid;
            }
        } else if let Some(val) = arg.strip_prefix("--data-dir=") {
            cli.data_dir = val.to_string();
            cli.data_dir_explicit = true;
        } else if arg == "--data-dir" {
            if let Some(val) = args.next() {
                cli.data_dir = val;
                cli.data_dir_explicit = true;
            }
        } else if arg == "--no-browser" {
            cli.no_browser = true;
        } else if arg == "--open-browser" {
            cli.open_browser = true;
        } else if arg == "--wake" || arg == "--background-wake" {
            cli.wake = true;
        } else if arg == "--self-test" {
            cli.self_test = true;
        } else if arg == "--version" || arg == "-v" {
            cli.show_version = true;
        }
    }
    cli
}

pub fn should_replace_existing_instance(
    existing_desktop: &str,
    current_desktop: &str,
    existing_version: &str,
    current_version: &str,
) -> bool {
    let ed = existing_desktop.trim();
    let cd = current_desktop.trim();
    if !ed.is_empty() && !cd.is_empty() && !ed.eq_ignore_ascii_case(cd) {
        return true;
    }
    let ev = existing_version.trim();
    let cv = current_version.trim();
    !ev.is_empty() && !cv.is_empty() && ev != cv
}

async fn check_existing_instance(cli: &CliArgs, default_data_dir: &str) -> bool {
    if cli.port_explicit && cli.port != 0 {
        return false;
    }
    if cli.data_dir_explicit && config::resolve_data_dir(&cli.data_dir) != default_data_dir {
        return false;
    }

    let client = match reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(650))
        .build()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let current_desktop = platform::current_desktop_name();

    for port in PREFERRED_PORTS {
        let url = format!("http://127.0.0.1:{}/api/ping", port);
        if let Ok(resp) = client.get(&url).send().await {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<serde_json::Value>().await {
                    let app_id = val["app"].as_str().unwrap_or("");
                    if val["ok"].as_bool() == Some(true)
                        && (app_id == "forgellama-studio" || app_id == "forge-launcher")
                    {
                        let ex_ver = val["version"].as_str().unwrap_or("");
                        let ex_desk = val["desktop"].as_str().unwrap_or("");
                        if should_replace_existing_instance(
                            ex_desk,
                            &current_desktop,
                            ex_ver,
                            APP_VERSION,
                        ) {
                            continue;
                        }
                        if !cli.no_browser && !cli.wake {
                            let focus_url = format!("http://127.0.0.1:{}/api/focus", port);
                            let _ = client.post(&focus_url).send().await;
                        }
                        return true;
                    }
                }
            }
        }
    }
    false
}

async fn bind_listener(requested_port: u16, prefer_port: u16) -> Result<(TcpListener, u16), String> {
    if requested_port > 0 {
        let addr = format!("127.0.0.1:{}", requested_port);
        let l = TcpListener::bind(&addr)
            .await
            .map_err(|e| format!("Could not bind {}: {}", addr, e))?;
        let p = l.local_addr().map(|a| a.port()).unwrap_or(requested_port);
        return Ok((l, p));
    }

    if prefer_port > 0 {
        let addr = format!("127.0.0.1:{}", prefer_port);
        if let Ok(l) = TcpListener::bind(&addr).await {
            let p = l.local_addr().map(|a| a.port()).unwrap_or(prefer_port);
            return Ok((l, p));
        }
    }

    for port in PREFERRED_PORTS {
        let addr = format!("127.0.0.1:{}", port);
        if let Ok(l) = TcpListener::bind(&addr).await {
            let p = l.local_addr().map(|a| a.port()).unwrap_or(port);
            return Ok((l, p));
        }
    }

    let l = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Could not bind ephemeral local port: {}", e))?;
    let p = l.local_addr().map(|a| a.port()).unwrap_or(0);
    Ok((l, p))
}

fn run_self_test(data_dir: &str) -> i32 {
    let resolved = config::resolve_data_dir(data_dir);
    let mut specs = platform::base_system_specs();
    if let Some(nv) = telemetry::nvml::NvmlClient::try_init().and_then(|c| c.poll()) {
        if !nv.gpu_name.is_empty() && specs.gpu_backend != "metal" {
            specs.gpu_backend = "cuda".to_string();
            specs.gpu_name = nv.gpu_name;
            specs.has_gpu = true;
            if nv.vram_total_mib > 0 {
                specs.vram_total_mib = nv.vram_total_mib;
            }
            if nv.vram_used_mib > 0 {
                specs.vram_used_mib = nv.vram_used_mib;
            }
            if nv.unified_memory {
                specs.unified_memory = true;
            }
            if !nv.driver_ver.is_empty() {
                specs.gpu_driver = nv.driver_ver;
            }
            if !nv.cuda_max_ver.is_empty() {
                specs.cuda_max_ver = nv.cuda_max_ver;
            }
        }
    }
    let cfg = config::load(&resolved);
    let eng = engine::Installer::new();
    let caps = eng.probe_capabilities(&cfg.llama_server);
    let presets = models::build_presets(&cfg, &specs, &caps);
    let disk = platform::get_disk_space(&cfg.model_dir);
    let adv = advisor::evaluate(&specs, disk.disk_free_gb, &[]);

    let gpu_line = if specs.vram_total_mib > 0 {
        format!(
            "  GPU Backend  : {} ({}, {} MiB)",
            specs.gpu_backend, specs.gpu_name, specs.vram_total_mib
        )
    } else {
        format!("  GPU Backend  : {} ({})", specs.gpu_backend, specs.gpu_name)
    };

    let lines = [
        format!("ForgeLlama Studio v{} self-test", APP_VERSION),
        format!(
            "  OS/Arch      : {}/{} ({})",
            platform::os_name(),
            platform::arch_name(),
            specs.silicon_arch
        ),
        format!("  Data Dir     : {}", resolved),
        format!("  CPU          : {} ({} cores)", specs.cpu_name, specs.cpu_cores),
        format!("  RAM          : {:.1} GB", specs.ram_total_gb),
        gpu_line,
        format!(
            "  Engine Found : {} ({})",
            config::file_exists(&cfg.llama_server),
            cfg.llama_server
        ),
        format!("  Model Presets: {}", presets.len()),
        format!("  Advisor Recs : {}", adv.recommendations.len()),
    ];
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for line in lines {
        if writeln!(out, "{line}").is_err() {
            break;
        }
    }
    let _ = out.flush();
    0
}

fn main() {
    let cli = parse_args();
    if cli.show_version || cli.self_test {
        platform::attach_parent_console_if_needed();
    }

    if cli.show_version {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "ForgeLlama Studio v{}", APP_VERSION);
        let _ = out.flush();
        return;
    }

    if cli.self_test {
        let code = run_self_test(&cli.data_dir);
        if code != 0 {
            std::process::exit(code);
        }
        return;
    }

    let worker_threads = (platform::num_cpus() / 4).clamp(2, 4);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(worker_threads)
        .thread_name("forgellama-io")
        .enable_all()
        .build()
        .expect("failed to initialize Tokio runtime");

    rt.block_on(async_main(cli));
}

async fn async_main(cli: CliArgs) {
    if cli.wait_pid > 0 {
        for _ in 0..80 {
            if !platform::get_process_stats(cli.wait_pid).alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    updater::cleanup_old_binaries();

    let default_data_dir = config::resolve_data_dir("");
    let data_dir = config::resolve_data_dir(&cli.data_dir);

    if check_existing_instance(&cli, &default_data_dir).await {
        return;
    }

    let (listener, port) = match bind_listener(cli.port, cli.prefer_port).await {
        Ok(x) => x,
        Err(e) => {
            platform::show_error_dialog("ForgeLlama Studio — Startup Error", &e);
            std::process::exit(1);
        }
    };

    let url = format!("http://127.0.0.1:{}", port);
    let app = App::new(data_dir.clone(), port);
    *app.port_explicit.write().await = cli.port_explicit;
    *app.data_dir_explicit.write().await = cli.data_dir_explicit;
    *app.ui_url.write().await = url.clone();

    if !cli.port_explicit {
        if let Ok(exe) = std::env::current_exe() {
            let exe_str = exe.to_string_lossy().to_string();
            std::thread::spawn(move || {
                platform::ensure_wake_protocol(&exe_str);
            });
        }
    }

    app.start_services().await;

    let auto_install = {
        let cfg = app.config.read().await;
        config::should_auto_install_engine(&data_dir) && !config::file_exists(&cfg.llama_server)
    };
    if auto_install {
        let app_i = Arc::clone(&app);
        let snap = app.telemetry.get_snapshot().await;
        let specs = app.live_specs(&snap).await;
        let variant = engine::recommended_variant(&specs);
        tokio::spawn(async move {
            let app_cb = Arc::clone(&app_i);
            let _ = app_i
                .engine
                .start_install(
                    engine::InstallOptions {
                        data_dir: app_i.data_dir.clone(),
                        variant: variant.to_string(),
                        target_dir: String::new(),
                        cudart_only: false,
                    },
                    specs,
                    move |exe_path: String| {
                        if let Ok(handle) = tokio::runtime::Handle::try_current() {
                            handle.spawn(async move {
                                let mut cfg = app_cb.config.write().await;
                                cfg.llama_server = exe_path;
                                let _ = config::save(&app_cb.data_dir, cfg.clone());
                                let p = config::parse_port_from_flags(&cfg.flags, cfg.server_port);
                                let f = cfg.flags.clone();
                                drop(cfg);
                                app_cb.telemetry.update_config(p, f).await;
                                app_cb.emit_sse_if_subscribed().await;
                            });
                        }
                    },
                )
                .await;
        });
    }

    let tray_ctrl = if !cli.port_explicit {
        let rt_handle = tokio::runtime::Handle::current();
        let u_open = url.clone();
        let p_open = app.browser_profile_dir.clone();
        let a_chat = Arc::clone(&app);
        let a_start = Arc::clone(&app);
        let a_restart = Arc::clone(&app);
        let a_stop = Arc::clone(&app);
        let a_exit = Arc::clone(&app);

        let rt_c = rt_handle.clone();
        let rt_s = rt_handle.clone();
        let rt_r = rt_handle.clone();
        let rt_x = rt_handle.clone();

        Some(platform::start_tray(
            &app.icon_path,
            platform::TrayCallbacks {
                on_open_window: Some(Arc::new(move || {
                    let u = u_open.clone();
                    let p = p_open.clone();
                    std::thread::spawn(move || {
                        let _ = platform::open_app_window(&u, &p);
                    });
                })),
                on_open_chat: Some(Arc::new(move || {
                    let a = Arc::clone(&a_chat);
                    rt_c.spawn(async move {
                        let port = a.telemetry.get_snapshot().await.port;
                        let cu = format!("http://127.0.0.1:{}/", port);
                        let p = a.browser_profile_dir.clone();
                        std::thread::spawn(move || {
                            let _ = platform::open_app_window(&cu, &p);
                        });
                    });
                })),
                on_start: Some(Arc::new(move || {
                    let a = Arc::clone(&a_start);
                    rt_s.spawn(async move {
                        let _ = a.start_server().await;
                    });
                })),
                on_restart: Some(Arc::new(move || {
                    let a = Arc::clone(&a_restart);
                    rt_r.spawn(async move {
                        let _ = a.restart_server().await;
                    });
                })),
                on_stop: Some(Arc::new(move || {
                    let a = Arc::clone(&a_stop);
                    rt_x.spawn(async move {
                        let _ = a.stop_server().await;
                    });
                })),
                on_exit: Some(Arc::new(move || {
                    a_exit.trigger_shutdown();
                })),
            },
        ))
    } else {
        None
    };

    let tray_arc: Option<Arc<dyn platform::TrayController>> = tray_ctrl.map(Arc::from);
    if let Some(ref tray) = tray_arc {
        let a_t = Arc::clone(&app);
        let tray_w = Arc::downgrade(tray);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(2));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = a_t.shutdown_notified() => break,
                    _ = ticker.tick() => {
                        let Some(tr) = tray_w.upgrade() else { break };
                        let s = a_t.telemetry.get_snapshot().await;
                        let tip = match s.status.as_str() {
                            "generating" | "ready" => format!(
                                "ForgeLlama Studio — Ready ({}) · {:.1} tok/s",
                                if s.model.is_empty() { "AI" } else { &s.model },
                                s.tokens_per_sec.unwrap_or(0.0)
                            ),
                            "loading" => format!("ForgeLlama Studio — Loading {}%", s.load_progress),
                            "error" => "ForgeLlama Studio — Server Error".to_string(),
                            _ => "ForgeLlama Studio — Standby".to_string(),
                        };
                        tr.update_tooltip(&tip);
                    }
                }
            }
        });
    }

    let open_ui = (!cli.no_browser && !cli.wake) || cli.open_browser;
    if open_ui {
        let u = url.clone();
        let p = app.browser_profile_dir.clone();
        std::thread::spawn(move || {
            let _ = platform::open_app_window(&u, &p);
        });
    }

    let router = app.build_router();
    let app_s = Arc::clone(&app);
    let _ = axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = app_s.shutdown_notified() => {}
            }
        })
        .await;

    if let Some(tray) = tray_arc {
        tray.stop();
    }
    app.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_replace_existing_instance() {
        assert!(!should_replace_existing_instance("Default", "Default", "2.0.0", "2.0.0"));
        assert!(should_replace_existing_instance("Default", "Winlogon", "2.0.0", "2.0.0"));
        assert!(should_replace_existing_instance("Default", "Default", "1.7.0", "2.0.0"));
        assert!(!should_replace_existing_instance("", "Default", "", "2.0.0"));
    }

    #[test]
    fn test_current_desktop_name_does_not_panic() {
        let name = platform::current_desktop_name();
        assert!(!name.contains('\0'));
    }
}
