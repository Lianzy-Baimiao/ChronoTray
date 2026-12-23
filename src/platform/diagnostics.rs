use serde::Serialize;
use windows_sys::Win32::{
    Foundation::*, Storage::FileSystem::*, System::Diagnostics::ToolHelp::*,
    System::LibraryLoader::*, UI::WindowsAndMessaging::*,
};

pub use crate::compatibility::classic_taskbar;
pub use crate::monitors::Display as Monitor;
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskbarShell {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub classic: bool,
}
impl TaskbarShell {
    pub fn display_name(&self) -> String {
        match self.version.as_deref() {
            Some(version) if !version.is_empty() => format!("{} {version}", self.name),
            _ => self.name.clone(),
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Taskbar {
    pub class: String,
    pub hwnd: usize,
    pub process_id: u32,
    pub thread_id: u32,
    pub rect: [i32; 4],
    pub display_device: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Diagnostics {
    pub build: u32,
    pub family: String,
    pub monitors: Vec<Monitor>,
    pub monitor_warnings: Vec<String>,
    pub monitor_selection: Option<crate::monitors::Selection>,
    pub target_plan: Option<litetray_adapter_protocol::routing::Plan>,
    pub target_plan_error: Option<String>,
    pub taskbar_discovery_error: Option<String>,
    pub taskbars: Vec<Taskbar>,
    pub adapter_status: String,
}
fn rectangle(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}
pub fn has_live_classic_taskbar() -> bool {
    unsafe {
        let tray = FindWindowW(super::wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if tray.is_null() {
            return false;
        }
        // Native Windows 11 taskbars host their clock inside a XAML bridge/island.
        if !FindWindowExW(
            tray,
            std::ptr::null_mut(),
            super::wide("Windows.UI.Composition.DesktopWindowContentBridge").as_ptr(),
            std::ptr::null(),
        )
        .is_null()
            || !FindWindowExW(
                tray,
                std::ptr::null_mut(),
                super::wide("DesktopWindowXamlSource").as_ptr(),
                std::ptr::null(),
            )
            .is_null()
        {
            return false;
        }
        let notify = FindWindowExW(
            tray,
            std::ptr::null_mut(),
            super::wide("TrayNotifyWnd").as_ptr(),
            std::ptr::null(),
        );
        if notify.is_null() {
            return false;
        }
        let clock = FindWindowExW(
            notify,
            std::ptr::null_mut(),
            super::wide("TrayClockWClass").as_ptr(),
            std::ptr::null(),
        );
        if clock.is_null() {
            return false;
        }
        let mut tray_pid = 0;
        let mut clock_pid = 0;
        GetWindowThreadProcessId(tray, &mut tray_pid) != 0
            && GetWindowThreadProcessId(clock, &mut clock_pid) != 0
            && tray_pid == clock_pid
    }
}

pub fn active_classic_taskbar(build: u32) -> bool {
    classic_taskbar(build) || (build >= 22000 && has_live_classic_taskbar())
}

fn classify_taskbar_module(filename: &str) -> Option<(&'static str, u8)> {
    let lower = filename.to_ascii_lowercase();
    if lower == "startallbackx64.dll" || lower == "startallback32.dll" {
        Some(("StartAllBack", 3))
    } else if lower.starts_with("startallback") && lower.ends_with(".dll") {
        Some(("StartAllBack", 2))
    } else if lower == "startisback64.dll" || lower == "startisbackx64.dll" {
        Some(("StartIsBack", 3))
    } else if lower.starts_with("startisback") && lower.ends_with(".dll") {
        Some(("StartIsBack", 2))
    } else if lower.starts_with("explorerpatcher") && lower.ends_with(".dll") {
        Some(("ExplorerPatcher", 3))
    } else if lower.starts_with("ep_taskbar.") && lower.ends_with(".dll") {
        Some(("ExplorerPatcher", 2))
    } else {
        None
    }
}

fn format_fixed_version(ms: u32, ls: u32) -> Option<String> {
    let parts = [ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff];
    if parts == [0, 0, 0, 0] {
        return None;
    }
    Some(format!(
        "{}.{}.{}.{}",
        parts[0], parts[1], parts[2], parts[3]
    ))
}

fn read_file_version(path: &[u16]) -> Option<String> {
    if path.is_empty() || path[0] == 0 {
        return None;
    }
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(path.as_ptr(), &mut handle);
        if size == 0 || size > 4 * 1024 * 1024 {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, buffer.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut value = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(
            buffer.as_ptr().cast(),
            super::wide("\\").as_ptr(),
            &mut value,
            &mut len,
        ) == 0
            || value.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = std::ptr::read_unaligned(value as *const VS_FIXEDFILEINFO);
        if info.dwSignature != 0xFEEF_04BD {
            return None;
        }
        format_fixed_version(info.dwFileVersionMS, info.dwFileVersionLS)
    }
}

fn detect_classic_provider_in_process(pid: u32) -> Option<(&'static str, Option<String>)> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let mut snapshot = INVALID_HANDLE_VALUE;
        for _ in 0..3 {
            snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
            if snapshot != INVALID_HANDLE_VALUE {
                break;
            }
            if GetLastError() != ERROR_BAD_LENGTH {
                return None;
            }
        }
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: MODULEENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut best: Option<(&'static str, u8, Vec<u16>)> = None;
        if Module32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let name_len = entry
                    .szModule
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szModule.len());
                let name = String::from_utf16_lossy(&entry.szModule[..name_len]);
                if let Some((provider, priority)) = classify_taskbar_module(&name)
                    && best.as_ref().is_none_or(|(_, prev, _)| priority > *prev)
                {
                    let path_len = entry
                        .szExePath
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExePath.len());
                    let mut path = entry.szExePath[..path_len].to_vec();
                    path.push(0);
                    best = Some((provider, priority, path));
                }
                if Module32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
        best.map(|(provider, _, path)| (provider, read_file_version(&path)))
    }
}

/// Detect the active taskbar implementation running in the shell process
/// (e.g. StartAllBack, ExplorerPatcher, Windows 11 native taskbar, or classic taskbar).
pub fn detect_taskbar_shell(build: u32) -> Option<TaskbarShell> {
    unsafe {
        let tray = FindWindowW(super::wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if tray.is_null() {
            return None;
        }
        let live_classic = has_live_classic_taskbar();
        let classic = classic_taskbar(build) || (build >= 22000 && live_classic);
        if !classic {
            return (build >= 22000).then(|| TaskbarShell {
                name: "原生任务栏".into(),
                version: None,
                classic: false,
            });
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(tray, &mut pid);
        if let Some((provider, version)) = detect_classic_provider_in_process(pid) {
            return Some(TaskbarShell {
                name: provider.into(),
                version,
                classic: true,
            });
        }
        // Fallback when module snapshot is unavailable: StartAllBack / StartIsBack
        // place `SIBTrayButton` children inside `TrayNotifyWnd`.
        let notify = FindWindowExW(
            tray,
            std::ptr::null_mut(),
            super::wide("TrayNotifyWnd").as_ptr(),
            std::ptr::null(),
        );
        if !notify.is_null()
            && !FindWindowExW(
                notify,
                std::ptr::null_mut(),
                super::wide("SIBTrayButton").as_ptr(),
                std::ptr::null(),
            )
            .is_null()
        {
            return Some(TaskbarShell {
                name: if build >= 22000 {
                    "StartAllBack"
                } else {
                    "StartIsBack"
                }
                .into(),
                version: None,
                classic: true,
            });
        }
        Some(TaskbarShell {
            name: "经典任务栏".into(),
            version: None,
            classic: true,
        })
    }
}

pub fn collect() -> Diagnostics {
    let build = windows_build();
    let shell = detect_taskbar_shell(build);
    let live_classic = build >= 22000 && shell.as_ref().is_some_and(|s| s.classic);
    let classic = classic_taskbar(build) || live_classic;
    let monitors = super::displays::collect();
    let (taskbars, taskbar_discovery_error) = match discover_taskbars() {
        Ok(taskbars) => (taskbars, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    let adapter_status = if live_classic {
        "检测到经典任务栏（如 ExplorerPatcher、StartAllBack），支持经典任务栏时钟和副屏托盘复制。"
    } else if classic {
        "Windows 10 支持经典任务栏时钟和副屏托盘复制。"
    } else {
        "按任务栏宿主、XAML 容器和托盘各自的实现特征选择功能；启用时核验实际模块与控件。磁盘识别不代表交互已验收，各项实测范围见兼容性页签。"
    };
    let family = if live_classic {
        match shell.as_ref().filter(|s| s.name != "经典任务栏") {
            Some(shell) => format!("Windows 11（检测到 {}）", shell.display_name()),
            None => "Windows 11（检测到经典任务栏）".into(),
        }
    } else if build >= 22000 {
        "Windows 11（任务栏实现需单独检查）".into()
    } else if build >= 10240 {
        "Windows 10（任务栏实现需单独检查）".into()
    } else {
        "未知或未支持的 Windows".into()
    };
    Diagnostics {
        build,
        family,
        monitors: monitors.displays,
        monitor_warnings: monitors.warnings,
        monitor_selection: None,
        target_plan: None,
        target_plan_error: taskbar_discovery_error.clone(),
        taskbar_discovery_error,
        taskbars,
        adapter_status: adapter_status.into(),
    }
}
impl Diagnostics {
    pub fn primary_taskbar(&self) -> Result<&Taskbar, String> {
        if let Some(error) = &self.taskbar_discovery_error {
            return Err(error.clone());
        }
        let mut primaries = self
            .taskbars
            .iter()
            .filter(|bar| bar.class == "Shell_TrayWnd");
        let primary = primaries.next().ok_or("未找到唯一的原生主任务栏，未接管")?;
        if primaries.next().is_some() {
            return Err("未找到唯一的原生主任务栏，未接管".into());
        }
        Ok(primary)
    }
}
/// Explicit export only. Hashing images is not part of display enumeration or
/// the settings render path. The UI invokes this on a worker thread.
pub fn export(tray: &crate::config::TrayConfig) -> Result<serde_json::Value, String> {
    let diagnostics = collect_for(tray);
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .ok_or("SystemRoot 不可用")?;
    let compatibility = crate::compatibility::collect(&root, Some(diagnostics.build))?;
    let mut value = serde_json::to_value(diagnostics).map_err(|e| e.to_string())?;
    value["compatibility"] = serde_json::to_value(compatibility).map_err(|e| e.to_string())?;
    value["recent_events"] = crate::event_log::tail(40);
    Ok(value)
}
pub fn collect_for(tray: &crate::config::TrayConfig) -> Diagnostics {
    let mut result = collect();
    let selection = crate::monitors::resolve(
        tray,
        &crate::monitors::Snapshot {
            displays: result.monitors.clone(),
            warnings: result.monitor_warnings.clone(),
        },
    );
    if result.taskbar_discovery_error.is_some() {
        result.monitor_selection = Some(selection);
        return result;
    }
    let routes = result
        .taskbars
        .iter()
        .map(|t| {
            Ok(litetray_adapter_protocol::routing::Route {
                window: t.hwnd as u64,
                process_id: t.process_id,
                thread_id: t.thread_id,
                secondary: t.class == "Shell_SecondaryTrayWnd",
                device: t
                    .display_device
                    .clone()
                    .ok_or("任务栏显示器映射缺失，稍后重新枚举")?,
            })
        })
        .collect::<Result<Vec<_>, String>>();
    match routes.and_then(|routes| crate::routing::plan(tray, &selection, &routes)) {
        Ok(plan) => result.target_plan = Some(plan),
        Err(error) => result.target_plan_error = Some(error),
    }
    result.monitor_selection = Some(selection);
    result
}
// EnumWindows/EnumDesktopWindows omit the real Shell_TrayWnd on the tested
// 25H2 desktop. Exact-class FindWindowEx queries discover it without guessing
// a class, OS range, process, or private layout. Keep every distinct candidate
// so duplicate primaries remain an error rather than choosing the first one.
const MAX_TASKBARS: usize = 64;
fn class_handles(
    mut next: impl FnMut(usize) -> Result<usize, String>,
) -> Result<Vec<usize>, String> {
    let mut handles = Vec::new();
    let mut previous = 0;
    loop {
        let current = next(previous)?;
        if current == 0 {
            return Ok(handles);
        }
        if handles.len() >= MAX_TASKBARS || handles.contains(&current) {
            return Err("任务栏窗口查询超限或重复，稍后重新检测".into());
        }
        handles.push(current);
        previous = current;
    }
}
pub fn discover_taskbars() -> Result<Vec<Taskbar>, String> {
    unsafe {
        let mut taskbars: Vec<Taskbar> = Vec::new();
        for expected in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let name = super::wide(expected);
            let handles = class_handles(|previous| {
                SetLastError(0);
                let hwnd = FindWindowExW(
                    std::ptr::null_mut(),
                    previous as HWND,
                    name.as_ptr(),
                    std::ptr::null(),
                );
                let error = GetLastError();
                if hwnd.is_null() && error != 0 {
                    Err(format!("任务栏窗口查询失败：{error}"))
                } else {
                    Ok(hwnd as usize)
                }
            })?;
            for handle in handles {
                let hwnd = handle as HWND;
                let mut class = [0; 128];
                let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
                let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
                let mut process_id = 0;
                let thread_id = GetWindowThreadProcessId(hwnd, &mut process_id);
                let mut rect = std::mem::zeroed();
                if class != expected
                    || process_id == 0
                    || thread_id == 0
                    || GetAncestor(hwnd, GA_ROOT) != hwnd
                    || GetAncestor(hwnd, GA_PARENT) != GetDesktopWindow()
                    || GetWindowRect(hwnd, &mut rect) == 0
                    || taskbars.iter().any(|bar| bar.hwnd == handle)
                    || taskbars.len() >= MAX_TASKBARS
                {
                    return Err("任务栏窗口在查询期间变化或不属于桌面顶层，稍后重新检测".into());
                }
                taskbars.push(Taskbar {
                    class,
                    hwnd: handle,
                    process_id,
                    thread_id,
                    rect: rectangle(rect),
                    display_device: super::displays::device_for_window(hwnd),
                });
            }
        }
        Ok(taskbars)
    }
}
pub fn windows_build() -> u32 {
    unsafe {
        #[repr(C)]
        struct Version {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            service_pack: [u16; 128],
        }
        let module = GetModuleHandleW(super::wide("ntdll.dll").as_ptr());
        if module.is_null() {
            return 0;
        }
        let Some(function) = GetProcAddress(module, c"RtlGetVersion".as_ptr().cast()) else {
            return 0;
        };
        let function: unsafe extern "system" fn(*mut Version) -> i32 =
            std::mem::transmute(function);
        let mut version: Version = std::mem::zeroed();
        version.size = std::mem::size_of::<Version>() as u32;
        if function(&mut version) == 0 {
            version.build
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_class_query_retains_every_candidate_until_the_end() {
        let mut visited = Vec::new();
        let handles = class_handles(|previous| {
            visited.push(previous);
            Ok(match previous {
                0 => 11,
                11 => 22,
                22 => 0,
                _ => panic!("unexpected predecessor"),
            })
        })
        .unwrap();
        assert_eq!(handles, [11, 22]);
        assert_eq!(visited, [0, 11, 22]);
        assert!(class_handles(|_| Ok(0)).unwrap().is_empty());
    }

    #[test]
    fn cycling_and_unbounded_queries_never_return_partial_candidates() {
        assert!(class_handles(|previous| Ok(if previous == 11 { 22 } else { 11 })).is_err());
        let mut calls = 0;
        assert!(
            class_handles(|previous| {
                calls += 1;
                Ok(previous + 1)
            })
            .is_err()
        );
        assert_eq!(calls, MAX_TASKBARS + 1);
        assert!(
            class_handles(|previous| if previous == 0 {
                Ok(11)
            } else {
                Err("query failed".into())
            })
            .is_err()
        );
    }

    #[test]
    fn primary_selection_rejects_ambiguity_and_incomplete_discovery() {
        let mut snapshot = Diagnostics {
            build: 26200,
            family: String::new(),
            monitors: vec![],
            monitor_warnings: vec![],
            monitor_selection: None,
            target_plan: None,
            target_plan_error: None,
            taskbar_discovery_error: None,
            taskbars: vec![],
            adapter_status: String::new(),
        };
        let bar = |hwnd, class: &str| Taskbar {
            class: class.into(),
            hwnd,
            process_id: 10,
            thread_id: 20,
            rect: [0, 720, 1024, 768],
            display_device: Some("DISPLAY1".into()),
        };
        snapshot.taskbars.push(bar(2, "Shell_SecondaryTrayWnd"));
        assert!(snapshot.primary_taskbar().is_err());
        snapshot.taskbars.push(bar(1, "Shell_TrayWnd"));
        assert_eq!(snapshot.primary_taskbar().unwrap().hwnd, 1);
        snapshot.taskbars.push(bar(3, "Shell_TrayWnd"));
        assert!(snapshot.primary_taskbar().is_err());
        snapshot.taskbars.pop();
        snapshot.taskbar_discovery_error = Some("incomplete discovery".into());
        assert_eq!(
            snapshot.primary_taskbar().unwrap_err(),
            "incomplete discovery"
        );
    }

    #[test]
    fn taskbar_module_classification_and_version_formatting() {
        assert_eq!(
            classify_taskbar_module("StartAllBackX64.dll"),
            Some(("StartAllBack", 3))
        );
        assert_eq!(
            classify_taskbar_module("StartAllBackLoaderX64.dll"),
            Some(("StartAllBack", 2))
        );
        assert_eq!(
            classify_taskbar_module("StartIsBack64.dll"),
            Some(("StartIsBack", 3))
        );
        assert_eq!(
            classify_taskbar_module("ExplorerPatcher.amd64.dll"),
            Some(("ExplorerPatcher", 3))
        );
        assert_eq!(
            classify_taskbar_module("ep_taskbar.5.dll"),
            Some(("ExplorerPatcher", 2))
        );
        assert_eq!(classify_taskbar_module("explorer.exe"), None);
        assert_eq!(classify_taskbar_module("DarkMagicX64.dll"), None);

        assert_eq!(
            format_fixed_version((3 << 16) | 9, (30 << 16) | 5441).as_deref(),
            Some("3.9.30.5441")
        );
        assert_eq!(format_fixed_version(0, 0), None);
    }
}
