//! Automatic preparation runs on the existing preflight worker. The bundled
//! analyser owns DbgHelp in a separate process and never opens Explorer.
use crate::{compatibility::Capabilities, config};
use litetray_adapter_protocol::{
    HostLayout,
    adaptive::{Evidence, MAX_REPORT, Reference},
    compatibility::Role,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const HELPER: &str = "ChronoTray.Compatibility.exe";
const MODULES: [&str; 4] = [
    "System32/taskbar.dll",
    "System32/twinui.pcshell.dll",
    "SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/SystemTray.dll",
    "SystemApps/MicrosoftWindows.Client.Core_cw5n1h2txyewy/Taskbar.View.dll",
];
const PROBE_TIMEOUT: Duration = Duration::from_secs(240);
static NEXT_RUN: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Prepared {
    pub layout: HostLayout,
    pub capabilities: Capabilities,
    pub evidence: Option<Reference>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cached {
    key: String,
    created: u64,
    report: Reference,
}
fn read(path: &Path, maximum: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("{}：{e}", path.display()))?;
    if file.metadata().map_err(|e| e.to_string())?.len() > maximum as u64 {
        return Err("自动适配文件超过大小上限".into());
    }
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > maximum {
        return Err("自动适配文件超过大小上限".into());
    }
    Ok(bytes)
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn identity(root: &Path, helper: &Path, tray: bool) -> Result<String, String> {
    let mut hash = Sha256::new();
    hash.update(read(helper, 128 * 1024 * 1024)?);
    hash.update([u8::from(tray)]);
    for relative in MODULES.iter().take(if tray { 4 } else { 2 }) {
        hash.update(relative.as_bytes());
        match read(&root.join(relative), 128 * 1024 * 1024) {
            Ok(bytes) => hash.update(Sha256::digest(bytes)),
            Err(_) if !root.join(relative).exists() => hash.update(b"missing"),
            Err(error) => return Err(error),
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn verify(root: &Path, evidence: &Evidence) -> Result<(), String> {
    let Some(profile) = &evidence.profile else {
        return Ok(());
    };
    for role in Role::ALL {
        if let Some(module) = role.module(profile) {
            evidence.verify_image(
                role,
                &read(&root.join(&module.relative_path), 128 * 1024 * 1024)?,
            )?;
        }
    }
    Ok(())
}
fn cached(
    path: &Path,
    root: &Path,
    key: &str,
    tray: bool,
    time: u64,
) -> Result<(Reference, Evidence), String> {
    let cached: Cached = serde_json::from_slice(&read(path, 65536)?).map_err(|e| e.to_string())?;
    if cached.key != key || cached.created > time.saturating_add(60) {
        return Err("自动适配缓存身份已变化".into());
    }
    let evidence = cached
        .report
        .decode(&read(Path::new(&cached.report.path), MAX_REPORT)?)?;
    let lifetime = if evidence.profile.is_none() {
        300
    } else if tray && evidence.capabilities.tray.status != "available" {
        21600
    } else {
        u64::MAX
    };
    if time.saturating_sub(cached.created) >= lifetime {
        return Err("自动适配结果需要重新探测".into());
    }
    verify(root, &evidence)?;
    Ok((cached.report, evidence))
}
fn probe(root: &Path, tray: bool, refresh: bool) -> Result<(Reference, Evidence), String> {
    let helper = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .ok_or("程序目录不可用")?
        .join(HELPER);
    // Keep the executable stable while hashing and launching it.
    let _helper_file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&helper)
        .map_err(|e| format!("自动适配助手不可用 {}：{e}", helper.display()))?;
    let key = identity(root, &helper, tray)?;
    let directory = config::data_dir().join("compatibility");
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let cache = directory.join(format!("{key}.json"));
    if !refresh && let Ok(found) = cached(&cache, root, &key, tray, now()) {
        return Ok(found);
    }
    let lock_path = directory.join("probe.lock");
    let waiting = Instant::now();
    let _lock = loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(&lock_path)
        {
            Ok(lock) => break lock,
            Err(error) if error.raw_os_error() == Some(32) && waiting.elapsed() < PROBE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("自动适配分析锁不可用：{error}")),
        }
    };
    if !refresh && let Ok(found) = cached(&cache, root, &key, tray, now()) {
        return Ok(found);
    }
    // A completed tray probe also validates the clock. Recheck the full
    // identity, expiry, and image evidence before using the clock subset.
    if !refresh
        && !tray
        && let Ok(full_key) = identity(root, &helper, true)
        && let Ok((reference, evidence)) = cached(
            &directory.join(format!("{full_key}.json")),
            root,
            &full_key,
            true,
            now(),
        )
        && evidence.profile.is_some()
    {
        return Ok((reference, evidence));
    }
    let output = directory.join(format!(
        "probe-{}-{}-{}.json",
        std::process::id(),
        now(),
        NEXT_RUN.fetch_add(1, Ordering::Relaxed)
    ));
    crate::event_log::record("adaptive probe", "analysing current system symbols and ABI");
    let mut command = Command::new(&helper);
    command
        .args(["--system-root"])
        .arg(root)
        .arg("--output")
        .arg(&output)
        .arg("--symbol-cache")
        .arg(config::data_dir().join("symbols"))
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if !tray {
        command.arg("--clock-only");
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("无法启动自动适配助手：{e}"))?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if start.elapsed() >= PROBE_TIMEOUT {
            // PyInstaller's one-file bootloader starts a child. Stop that
            // bounded analyser tree as well as its retained parent process.
            let _ = Command::new(root.join("System32/taskkill.exe"))
                .args(["/PID", &child.id().to_string(), "/T", "/F"])
                .creation_flags(0x08000000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = child.kill();
            let _ = child.wait();
            return Err("自动适配获取符号或分析超时，稍后将重新尝试".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let bytes =
        read(&output, MAX_REPORT).map_err(|error| format!("自动适配助手退出 {status}，{error}"))?;
    let evidence = Evidence::decode(&bytes)?;
    verify(root, &evidence)?;
    if identity(root, &helper, tray)? != key {
        return Err("分析期间系统模块已更新，将重新自动适配".into());
    }
    let reference = Reference {
        path: output.to_string_lossy().into_owned(),
        sha256: format!("{:x}", Sha256::digest(&bytes)),
    };
    config::atomic_write(
        &cache,
        &serde_json::to_vec(&Cached {
            key,
            created: now(),
            report: reference.clone(),
        })
        .map_err(|e| e.to_string())?,
    )?;
    crate::event_log::record(
        "adaptive analysed",
        &evidence
            .profile
            .as_ref()
            .map_or_else(|| evidence.warnings.join(" / "), |p| p.id.clone()),
    );
    Ok((reference, evidence))
}
pub(crate) fn prepare(
    root: &Path,
    clocks: bool,
    tray: bool,
    refresh: bool,
) -> Result<Prepared, crate::taskbar_service::PreparationFailure> {
    use crate::taskbar_service::PreparationFailure;
    let force = std::env::var("LITETRAY_COMPATIBILITY_MODE").is_ok_and(|v| v == "adaptive");
    let known = if force {
        None
    } else {
        Some(crate::compatibility::negotiate_for_service(
            root, clocks, tray,
        ))
    };
    let known = match known {
        Some(Err(failure)) if !failure.is_unsupported() => return Err(failure),
        result => result,
    };
    if let Some(Ok((layout, capabilities))) = &known
        && !capabilities.needs_tray_probe(tray)
    {
        return Ok(Prepared {
            layout: layout.clone(),
            capabilities: capabilities.clone(),
            evidence: None,
        });
    }
    let analysed = probe(root, tray, refresh).and_then(|(reference, evidence)| {
        let profile = evidence.profile()?;
        let enabled_tray = tray && profile.tray.is_some();
        // An analysis that adds no tray support must not displace a verified
        // built-in clock. Keep its layout and include the analyser's reason.
        if !enabled_tray && (!clocks || matches!(known, Some(Ok(_)))) {
            return Err(evidence
                .capabilities
                .tray
                .reason
                .clone()
                .unwrap_or_else(|| "托盘复制未通过自动分析".into()));
        }
        let mut notice = "已自动适配当前系统".to_owned();
        if tray && !enabled_tray {
            notice.push_str("。托盘复制待适配，");
            notice.push_str(
                evidence
                    .capabilities
                    .tray
                    .reason
                    .as_deref()
                    .unwrap_or("坐标入口未通过验证"),
            );
        }
        Ok(Prepared {
            layout: profile.host.clone(),
            capabilities: Capabilities {
                clocks,
                tray: enabled_tray,
                clock_primary_only: profile.notification_area.is_some(),
                notice: Some(notice),
            },
            evidence: Some(reference),
        })
    });
    match analysed {
        Ok(prepared) => Ok(prepared),
        Err(error) => {
            crate::event_log::record("adaptive unavailable", &error);
            if let Some(Ok((layout, mut capabilities))) = known {
                capabilities
                    .notice
                    .get_or_insert_with(String::new)
                    .push_str(&format!(" 自动分析结果：{error}"));
                Ok(Prepared {
                    layout,
                    capabilities,
                    evidence: None,
                })
            } else if let Some(Err(mut failure)) = known {
                failure
                    .error
                    .push_str(&format!(" 自动适配暂未完成，将重试。{error}"));
                Err(failure)
            } else {
                Err(PreparationFailure::unsupported(format!(
                    "自动适配暂未完成，将重试。{error}"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "litetray-adaptive-cache-{}-{}",
                std::process::id(),
                NEXT_RUN.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn module_helper_and_requested_capability_changes_invalidate_cached_identity() {
        let fixture = Fixture::new();
        let root = &fixture.0;
        let helper = root.join(HELPER);
        std::fs::write(&helper, b"helper-v1").unwrap();
        std::fs::create_dir_all(root.join("System32")).unwrap();
        let module = root.join(MODULES[0]);
        std::fs::write(&module, b"system-v1").unwrap();
        let first = identity(root, &helper, false).unwrap();
        assert_eq!(identity(root, &helper, false).unwrap(), first);
        assert_ne!(identity(root, &helper, true).unwrap(), first);
        std::fs::write(&module, b"system-v2").unwrap();
        assert_ne!(identity(root, &helper, false).unwrap(), first);
        std::fs::write(&module, b"system-v1").unwrap();
        std::fs::write(&helper, b"helper-v2").unwrap();
        assert_ne!(identity(root, &helper, false).unwrap(), first);
    }

    #[test]
    fn failed_probe_cache_expires_and_rejects_changed_or_missing_evidence() {
        let fixture = Fixture::new();
        let root = &fixture.0;
        let report_path = root.join("report.json");
        let bytes = serde_json::to_vec(&serde_json::json!({
            "schema": "litetray.adaptive.v1", "profile": null, "checks": [],
            "warnings": ["symbols unavailable"],
            "capabilities": {
                "clock": {"status": "unavailable", "reason": "symbols unavailable"},
                "tray": {"status": "unavailable", "reason": "symbols unavailable"}
            },
            "helper": {"version": 1, "source_sha256": "a".repeat(64)}
        }))
        .unwrap();
        std::fs::write(&report_path, &bytes).unwrap();
        let cache_path = root.join("cache.json");
        std::fs::write(
            &cache_path,
            serde_json::to_vec(&Cached {
                key: "identity-v1".into(),
                created: 1000,
                report: Reference {
                    path: report_path.to_string_lossy().into_owned(),
                    sha256: format!("{:x}", Sha256::digest(&bytes)),
                },
            })
            .unwrap(),
        )
        .unwrap();
        assert!(cached(&cache_path, root, "identity-v1", false, 1299).is_ok());
        assert!(cached(&cache_path, root, "identity-v1", false, 1300).is_err());
        assert!(cached(&cache_path, root, "identity-v1", false, 900).is_err());
        assert!(cached(&cache_path, root, "identity-v2", false, 1000).is_err());
        std::fs::write(&report_path, [bytes.as_slice(), b" "].concat()).unwrap();
        assert!(cached(&cache_path, root, "identity-v1", false, 1000).is_err());
        std::fs::remove_file(&report_path).unwrap();
        assert!(cached(&cache_path, root, "identity-v1", false, 1000).is_err());
    }
}
