#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[cfg(windows)]
mod ui;

fn main() {
    let result = run();
    litetray::taskbar_safety::flush(std::time::Duration::from_millis(200));
    litetray::event_log::flush(std::time::Duration::from_millis(100));
    if let Err(error) = result {
        eprintln!("LiteTray: {error}");
        #[cfg(windows)]
        if !std::env::args().any(|a| {
            matches!(
                a.as_str(),
                "--diagnose"
                    | "--upgrade-startup"
                    | "--uninstall-startup"
                    | "--compatibility-report"
                    | "--weather-check"
                    | "--check-updates"
                    | "--prepare-symbols"
                    | "--prepare-tray-symbols"
                    | "--probe-taskbar"
                    | "--inspect-taskbar"
                    | "--self-test-clock"
                    | "--test-secondary-clock"
                    | "--test-secondary-tray"
                    | "--test-taskbar-compatibility"
                    | "--self-test-shell-source"
                    | "--self-test-preview-recovery"
                    | "--self-test-clock-owner"
                    | "--preview-windhawk"
                    | "--show-secondary"
                    | "--self-test-app-icon"
            )
        }) {
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::*;
                MessageBoxW(
                    std::ptr::null_mut(),
                    litetray::platform::wide(&error).as_ptr(),
                    litetray::platform::wide("LiteTray").as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        std::process::exit(1);
    }
}
#[cfg(windows)]
fn run() -> Result<(), String> {
    use litetray::{config, http, platform, update, weather};
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    // Setup runs these commands synchronously, before profile access or UI initialization.
    match arguments.first().map(String::as_str) {
        Some("--upgrade-startup") => {
            return platform::startup::apply(platform::startup::Change::Upgrade);
        }
        Some("--uninstall-startup") => {
            return platform::startup::apply(platform::startup::Change::Uninstall);
        }
        _ => {}
    }
    // Runs before config::load: export remains usable even with a damaged
    // profile, and never attaches to or loads a DLL into Explorer.
    if arguments.first().map(String::as_str) == Some("--compatibility-report") {
        let output = arguments
            .get(1)
            .ok_or("用法：--compatibility-report <新报告.json> [--system-root <Windows目录>]")?;
        let (root, build) = match arguments.len() {
            2 => (
                std::env::var_os("SystemRoot")
                    .map(std::path::PathBuf::from)
                    .ok_or("SystemRoot 不可用")?,
                Some(platform::diagnostics::windows_build()),
            ),
            4 if arguments[2] == "--system-root" => (std::path::PathBuf::from(&arguments[3]), None),
            _ => {
                return Err(
                    "用法：--compatibility-report <新报告.json> [--system-root <Windows目录>]"
                        .into(),
                );
            }
        };
        let report = litetray::compatibility::collect(&root, build)?;
        let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)
            .map_err(|e| format!("报告未保存（不覆盖已有文件）：{e}"))?;
        file.write_all(text.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        println!("{text}");
        return Ok(());
    }
    if arguments.first().map(String::as_str) == Some("--self-test-app-icon") {
        println!(
            "{}",
            serde_json::to_string_pretty(&platform::app_icon::verify()?)
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    // Internal isolated-test child: no profile, tray discovery or network.
    if arguments.first().map(String::as_str) == Some("--self-test-clock-owner") {
        return platform::adapter::self_test_clock_owner();
    }
    if arguments.first().map(String::as_str) == Some("--self-test-shell-source") {
        println!(
            "{}",
            serde_json::to_string_pretty(&platform::adapter::self_test_shell_source()?)
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if arguments.first().map(String::as_str) == Some("--self-test-preview-recovery") {
        println!(
            "{}",
            serde_json::to_string_pretty(&platform::clock_preview::self_test()?)
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let config = config::load(&config::data_dir().join("config.json"))?;
    match arguments.first().map(String::as_str) {
        Some("--test-taskbar-compatibility") => {
            let clock_only = arguments.len() == 3 && arguments[2] == "--clock-only";
            if arguments.len() != 2 && !clock_only {
                return Err("用法：--test-taskbar-compatibility <新报告.json> [--clock-only]（显式接管主屏后恢复，仅在隔离测试系统运行）".into());
            }
            // Create the report first: an invalid/existing output must not
            // initiate a live Explorer transaction without preserving evidence.
            use std::io::Write;
            let output = std::path::Path::new(&arguments[1]);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)
                .map_err(|e| format!("实机检查报告无法创建，未接管任务栏：{e}"))?;
            let started = serde_json::to_vec(&serde_json::json!({
                "passed":false,"status":"started",
                "scope":if clock_only {"primary_clock_live"} else {"primary_taskbar_live"},
                "requested":{"clock_update_restore":true,"tray_prepare_stop":!clock_only}
            }))
            .map_err(|e| e.to_string())?;
            file.write_all(&started)
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);
            let result = if clock_only {
                platform::taskbar_clock::check_clock_compatibility(&config)
            } else {
                platform::taskbar_clock::check_compatibility(&config)
            };
            let text = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
            config::atomic_write(output, text.as_bytes())?;
            println!("{text}");
            if result["passed"] == true {
                Ok(())
            } else {
                Err(format!(
                    "任务栏实机兼容检查未通过，详情见 {}",
                    output.display()
                ))
            }
        }
        Some("--test-secondary-clock") | Some("--test-secondary-tray") => {
            let report = arguments.get(1).ok_or("请提供副屏实机测试报告路径")?;
            let result = if arguments[0] == "--test-secondary-tray" {
                platform::taskbar_clock::check_secondary_tray(&config)
            } else {
                platform::taskbar_clock::check_secondary(&config)
            };
            let text = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
            config::atomic_write(std::path::Path::new(report), text.as_bytes())?;
            println!("{text}");
            if result["passed"] == true {
                Ok(())
            } else {
                Err(format!("副屏时钟测试失败，详情见 {report}"))
            }
        }
        Some("--preview-windhawk") => {
            use std::io::Write;
            let source = arguments.get(1).ok_or("请提供 Windhawk 导出文件路径")?;
            let report = litetray::migration::read(std::path::Path::new(source), &config)?;
            let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
            if let Some(path) = arguments.get(2) {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|e| format!("报告未保存（不覆盖已有文件）：{e}"))?;
                file.write_all(text.as_bytes())
                    .and_then(|_| file.sync_all())
                    .map_err(|e| e.to_string())?;
            }
            println!("{text}");
            Ok(())
        }
        Some("--self-test-clock") => {
            let result = platform::adapter::self_test_clock()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        Some("--inspect-taskbar") => {
            let result = platform::adapter::inspect()?;
            let text = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
            if let Some(path) = arguments.get(1) {
                config::atomic_write(std::path::Path::new(path), text.as_bytes())?;
            }
            println!("{text}");
            Ok(())
        }
        Some("--prepare-symbols") => {
            let module = std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)
                .ok_or("SystemRoot 不可用")?
                .join("System32/taskbar.dll");
            let import = arguments.get(1).map(std::path::Path::new);
            let result = platform::symbols::prepare(&module, import)?;
            let bytes = std::fs::read(&module).map_err(|e| e.to_string())?;
            let layout = platform::symbols::host_layout(&result, &bytes)?;
            config::atomic_write(
                &config::data_dir().join("taskbar-layout.json"),
                &serde_json::to_vec_pretty(&layout).map_err(|e| e.to_string())?,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        Some("--prepare-tray-symbols") => {
            let module =
                std::path::PathBuf::from(std::env::var("SystemRoot").map_err(|e| e.to_string())?)
                    .join("SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/SystemTray.dll");
            let map = platform::symbols::prepare(&module, None)?;
            let text = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
            if let Some(path) = arguments.get(1) {
                std::fs::write(path, text).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        Some("--probe-taskbar") => {
            let result = platform::probe::run()?;
            let text = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
            if let Some(path) = arguments.get(1) {
                std::fs::write(path, &text).map_err(|e| e.to_string())?;
            }
            println!("{text}");
            Ok(())
        }
        Some("--diagnose") => {
            let text = serde_json::to_string_pretty(&platform::diagnostics::export(&config.tray)?)
                .map_err(|e| e.to_string())?;
            if let Some(path) = arguments.get(1) {
                std::fs::write(path, &text).map_err(|e| e.to_string())?;
            }
            println!("{text}");
            Ok(())
        }
        Some("--weather-check") => {
            let result = weather::Engine::default().refresh(
                &http::Client::with_proxy(config.weather.timeout_seconds, &config.proxy)?,
                &platform::credentials::WindowsSecrets,
                &config.weather,
                &config::data_dir().join("weather-cache.json"),
                chrono::Utc::now(),
                true,
            );
            let text = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
            if let Some(path) = arguments.get(1) {
                std::fs::write(path, &text).map_err(|e| e.to_string())?;
            }
            println!("{text}");
            Ok(())
        }
        Some("--check-updates") => {
            let result = update::check_current(
                &http::Client::with_proxy(15, &config.proxy)?,
                &config.updates,
            )?;
            println!("{}", result.text());
            Ok(())
        }
        Some("--help") => {
            println!(
                "LiteTray [--settings | --calendar | --clock-preview | --background | --show-secondary [calendar|agenda|timers|clock|weather-format|appearance|proxy|interface] | --diagnose [file] | --compatibility-report <new-report.json> [--system-root <Windows-directory>] | --weather-check [file] | --check-updates | --preview-windhawk <profile.json> [new-report.json] | --self-test-app-icon | --self-test-clock | --self-test-shell-source | --self-test-preview-recovery | --test-secondary-clock <report.json> | --test-secondary-tray <report.json> | --test-taskbar-compatibility <new-report.json> [--clock-only] (LIVE primary takeover and restore; isolated test systems only) | --prepare-symbols [cache] | --probe-taskbar [file] | --inspect-taskbar [file]]"
            );
            Ok(())
        }
        None
        | Some("--settings")
        | Some("--calendar")
        | Some("--background")
        | Some("--show-secondary")
        | Some("--clock-preview") => ui::run(
            config,
            arguments
                .first()
                .map(String::as_str)
                .unwrap_or("--settings"),
        ),
        Some(_) => Err("未知参数，请使用 --help".into()),
    }
}
#[cfg(not(windows))]
fn run() -> Result<(), String> {
    Err("LiteTray 桌面程序仅支持 Windows".into())
}
