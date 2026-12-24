//! Disk inspection is a background operation, independent of page lifetime.
//! Show driver acknowledgements separately from the last system file scan.
use super::*;
use chronotray::compatibility::{
    self as inventory, Feature, FeatureStatus, Report, SupportProfile, ValidationScenario,
    ValidationStatus,
};
use chronotray::taskbar_service::{Snapshot as ServiceSnapshot, Status};
use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub(super) const PAGE: usize = 11;
pub(super) const CHECK: u16 = 950;
pub(super) const EXPORT: u16 = 951;
pub(super) const DETAILS: u16 = 952;
pub(super) const CLOCK_SETTINGS: u16 = 957;
pub(super) const TRAY_SETTINGS: u16 = 958;
pub(super) const OPEN_REPORT: u16 = 959;
const SS_CENTER: u32 = 1;
const OS: u16 = 953;
const SUMMARY: u16 = 954;
const MESSAGE: u16 = 955;
const EXPORT_MESSAGE: u16 = 956;
const FEATURE_STATUS: u16 = 720;
const FEATURE_ACTIVITY: u16 = 723;
const FEATURE_NOTE: u16 = 964;
const NEXT_STEP: u16 = 726;
const DETAIL_TEXT: u16 = 972;
const FEATURES: [Feature; 3] = [
    Feature::ClockAppearance,
    Feature::ClockInput,
    Feature::TrayMirroring,
];

#[derive(Debug, serde::Serialize)]
pub(super) struct OperatingSystem {
    pub build: u32,
    pub ubr: Option<u32>,
    pub display_version: Option<String>,
    pub edition: Option<String>,
    pub architecture: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taskbar_shell: Option<diagnostics::TaskbarShell>,
}
fn shell_display_label(shell: &diagnostics::TaskbarShell) -> String {
    let name = tr(&shell.name);
    match shell.version.as_deref() {
        Some(version) if !version.is_empty() => format!("{name} {version}"),
        _ => name.into(),
    }
}
impl OperatingSystem {
    fn current() -> Self {
        use windows_sys::Win32::System::{Registry::*, SystemInformation::*};
        let key = wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let string = |name: &str| unsafe {
            let mut buffer = [0u16; 256];
            let mut bytes = std::mem::size_of_val(&buffer) as u32;
            let status = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            );
            (status == ERROR_SUCCESS)
                .then(|| {
                    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
                    String::from_utf16_lossy(&buffer[..end])
                })
                .filter(|value| !value.is_empty())
        };
        let mut ubr = 0u32;
        let mut bytes = 4u32;
        let revision = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                wide("UBR").as_ptr(),
                RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
                null_mut(),
                (&mut ubr as *mut u32).cast(),
                &mut bytes,
            )
        };
        let mut system: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe {
            GetNativeSystemInfo(&mut system);
        }
        let architecture = match unsafe { system.Anonymous.Anonymous.wProcessorArchitecture } {
            PROCESSOR_ARCHITECTURE_AMD64 => "x64",
            PROCESSOR_ARCHITECTURE_ARM64 => "ARM64",
            PROCESSOR_ARCHITECTURE_INTEL => "x86",
            _ => "unknown",
        };
        let build = diagnostics::windows_build();
        Self {
            build,
            ubr: (revision == ERROR_SUCCESS).then_some(ubr),
            display_version: string("DisplayVersion"),
            edition: string("EditionID"),
            architecture: architecture.into(),
            taskbar_shell: diagnostics::detect_taskbar_shell(build),
        }
    }
    fn label(&self) -> String {
        let system = if self.build >= 22000 {
            "Windows 11"
        } else if self.build >= 10240 {
            "Windows 10"
        } else {
            "Windows"
        };
        let version = self
            .ubr
            .map(|ubr| format!("{}.{}", self.build, ubr))
            .unwrap_or_else(|| self.build.to_string());
        [
            system.to_owned(),
            self.edition.clone().unwrap_or_default(),
            self.display_version.clone().unwrap_or_default(),
            version,
            self.architecture.clone(),
            self.taskbar_shell
                .as_ref()
                .map(shell_display_label)
                .unwrap_or_default(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    }
    fn short_label(&self) -> String {
        let system = if self.build >= 22000 {
            "Windows 11"
        } else if self.build >= 10240 {
            "Windows 10"
        } else {
            "Windows"
        };
        let base = match self.display_version.as_deref() {
            Some(version) => format!("{system} {version}"),
            None => system.into(),
        };
        match self.taskbar_shell.as_ref().map(shell_display_label) {
            Some(shell) if !shell.is_empty() => format!("{base} · {shell}"),
            _ => base,
        }
    }
}

#[derive(Debug, serde::Serialize)]
pub(super) struct Snapshot {
    pub checked_at: chrono::DateTime<Utc>,
    pub os: OperatingSystem,
    pub report: Report,
    pub supported_profiles: Vec<SupportProfile>,
}
pub(super) fn collect_current() -> Result<Snapshot, String> {
    let os = OperatingSystem::current();
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or("SystemRoot 不可用")?;
    let classic = diagnostics::active_classic_taskbar(os.build);
    let report = inventory::collect_with_classic(&root, Some(os.build), classic)?;
    let supported_profiles = if classic {
        Vec::new()
    } else {
        inventory::support_catalog()?
    };
    Ok(Snapshot {
        checked_at: Utc::now(),
        os,
        report,
        supported_profiles,
    })
}

#[derive(Default)]
pub(super) struct State {
    pub rendered: Cell<Option<Overview>>,
    pub reason: RefCell<Option<String>>,
    pub snapshot: Option<Arc<Snapshot>>,
    pub attempted: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub last_attempt: Option<chrono::DateTime<Utc>>,
    pub details_open: bool,
    pub export_busy: bool,
    pub export_path: Option<PathBuf>,
    pub export_error: Option<String>,
}
impl State {
    fn finish(&mut self, result: Result<Box<Snapshot>, String>) {
        self.busy = false;
        match result {
            Ok(snapshot) => {
                self.snapshot = Some(Arc::from(snapshot));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }
    fn check_message(&self) -> String {
        let Some(snapshot) = &self.snapshot else {
            return tr(if self.busy {
                "正在检查，请稍候…"
            } else if self.error.is_some() {
                "检查失败，请重试"
            } else {
                "尚未检查"
            })
            .into();
        };
        let last = format!(
            "{} {}",
            tr("上次检查："),
            snapshot
                .checked_at
                .with_timezone(&Local)
                .format("%m-%d %H:%M")
        );
        if self.busy {
            format!("{} · {last}", tr("正在重新检查 · 下方为上次结果"))
        } else if self.error.is_some() {
            format!("{} · {last}", tr("本次检查失败 · 下方为上次结果"))
        } else {
            last
        }
    }
    fn export_message(&self) -> String {
        if self.export_busy {
            tr("正在保存诊断报告…").into()
        } else if self.export_error.is_some() {
            tr("报告保存失败，请重试。具体原因见诊断详情。").into()
        } else if self.export_path.is_some() {
            tr("报告已保存，可打开文件夹查看。").into()
        } else {
            String::new()
        }
    }
    pub(super) fn footer(&self) -> String {
        if self.details_open {
            String::new()
        } else {
            self.export_message()
        }
    }
    fn diagnostic_details(&self) -> String {
        let mut sections = Vec::new();
        if let Some(error) = &self.error {
            sections.push(format!("{} {}", tr("检测失败："), error));
        }
        if let Some(error) = &self.export_error {
            sections.push(format!("{} {}", tr("报告保存失败："), error));
        }
        if let Some(path) = &self.export_path {
            sections.push(format!("{} {}", tr("报告已保存："), path.display()));
        }
        if let Some(snapshot) = self.snapshot.as_deref() {
            sections.push(details_text(snapshot));
        }
        sections.join("\r\n\r\n")
    }
}

fn feature_name(feature: Feature) -> &'static str {
    tr(match feature {
        Feature::ClockAppearance => "任务栏时钟",
        Feature::ClockInput => "时钟点击与音量",
        Feature::TrayMirroring => "副屏托盘图标",
        Feature::SystemAreas => "系统图标与菜单",
    })
}
fn feature_result(report: Option<&Report>, feature: Feature) -> Option<&inventory::FeatureReport> {
    report?.features.iter().find(|item| item.feature == feature)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Support {
    Ready,
    PrimaryOnly,
    Pending,
    Missing,
    Unknown,
    Checking,
}
impl Support {
    fn label(self) -> &'static str {
        match self {
            Self::Ready => "已适配",
            Self::PrimaryOnly => "仅主屏",
            Self::Pending => "待适配",
            Self::Missing => "缺少组件",
            Self::Unknown => "未确认",
            Self::Checking => "检查中…",
        }
    }
    fn ready(self) -> bool {
        matches!(self, Self::Ready | Self::PrimaryOnly)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Activity {
    Off,
    Running,
    Partial,
    Connecting,
    Waiting,
    Paused,
    Restoring,
    RestoreBlocked,
    Disconnected,
    NoDisplay,
    Desktop,
    NoClock,
    Unknown,
}
impl Activity {
    fn label(self) -> &'static str {
        match self {
            Self::Off => "已关闭",
            Self::Running => "运行中",
            Self::Partial => "部分屏幕",
            Self::Connecting => "连接中",
            Self::Waiting => "等待重连",
            Self::Paused => "已暂停",
            Self::Restoring => "恢复中",
            Self::RestoreBlocked => "恢复失败",
            Self::Disconnected => "未连接",
            Self::NoDisplay => "未接副屏",
            Self::Desktop => "独立时钟",
            Self::NoClock => "需启用时钟",
            Self::Unknown => "未知",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    support: Support,
    activity: Activity,
    note: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Overview {
    title: &'static str,
    hint: &'static str,
    rows: [Row; 3],
    primary: u16,
}

fn system_support(report: Option<&Report>, feature: Feature) -> Support {
    let Some(report) = report else {
        return Support::Unknown;
    };
    let features = match feature {
        Feature::TrayMirroring | Feature::SystemAreas => {
            [Feature::TrayMirroring, Feature::SystemAreas]
        }
        _ => [Feature::ClockAppearance, Feature::ClockInput],
    };
    let mut support = Support::Ready;
    for required in features {
        match feature_result(Some(report), required).map(|entry| entry.status) {
            Some(FeatureStatus::DiskMatchedLiveCheckRequired) => (),
            Some(FeatureStatus::MissingModules) => return Support::Missing,
            Some(FeatureStatus::InspectionFailed) | None => return Support::Unknown,
            Some(FeatureStatus::UnsupportedModules) => support = Support::Pending,
        }
    }
    if support == Support::Ready
        && matches!(feature, Feature::ClockAppearance | Feature::ClockInput)
        && report
            .implementation
            .as_ref()
            .is_some_and(|plan| plan.notification_area.is_some())
    {
        return Support::PrimaryOnly;
    }
    support
}

impl State {
    fn classic_overview(
        clocks: &desktop_clock::DesktopClocks,
        config: &Config,
        enabled: bool,
        failed: bool,
        single_screen: bool,
    ) -> Overview {
        let mirror = config.tray.enabled && config.tray.show_icons;
        let input = config.clock.click_action == ClickAction::CalendarWeather
            || config.clock.volume_scroll
            || config.clock.volume_mute;
        let clock_activity = if !enabled {
            Activity::Off
        } else if failed || clocks.is_empty() {
            Activity::Disconnected
        } else if clocks.partial() {
            Activity::Partial
        } else {
            Activity::Running
        };
        let input_activity = if !input {
            Activity::Off
        } else if !enabled {
            Activity::NoClock
        } else {
            clock_activity
        };
        let (tray_activity, tray_note) = if !mirror {
            (
                Activity::Off,
                "在副屏水平任务栏显示主屏托盘图标和隐藏图标入口",
            )
        } else if single_screen {
            (
                Activity::NoDisplay,
                "仅连接单块显示器，接上副屏后可复制主屏托盘图标",
            )
        } else if clocks.tray_displays == 0 && clocks.tray_native > 0 {
            (Activity::Running, "当前经典任务栏已自带副屏托盘图标")
        } else if clocks.tray_displays == 0 && clocks.tray_external_managed > 0 {
            (
                Activity::Off,
                "副屏托盘由当前任务栏工具管理，请在其设置中开启",
            )
        } else if clocks.tray_displays == 0 && clocks.tray_vertical_displays > 0 {
            (
                Activity::Disconnected,
                "副屏当前为竖向任务栏，仅支持水平任务栏托盘复制",
            )
        } else if clocks.tray_displays == 0 {
            (
                Activity::NoDisplay,
                "请在多屏设置中选择副屏以启用托盘图标复制",
            )
        } else if clocks.safety_paused() {
            (
                Activity::Paused,
                "经典任务栏接入已暂停保护，点击重新应用可重试",
            )
        } else if clocks.tray_active == 0 {
            (
                Activity::Disconnected,
                "在副屏水平任务栏显示主屏托盘图标和隐藏图标入口",
            )
        } else if clocks.tray_active < clocks.tray_displays {
            (
                Activity::Partial,
                "在副屏水平任务栏显示主屏托盘图标和隐藏图标入口",
            )
        } else {
            (
                Activity::Running,
                "在副屏水平任务栏显示主屏托盘图标和隐藏图标入口",
            )
        };
        Overview {
            title: if clocks.build >= 22000 {
                "经典任务栏"
            } else {
                "Windows 10 经典任务栏"
            },
            hint: if failed {
                if !enabled && mirror {
                    "托盘复制启动失败，请检查任务栏状态。"
                } else {
                    "时钟显示失败，请在时钟设置中查看详情。"
                }
            } else if clocks.safety_paused() {
                "经典任务栏接入已暂停保护，可在时钟设置中点击重新应用重试。"
            } else {
                clocks.classic_status(enabled)
            },
            rows: [
                Row {
                    support: Support::Ready,
                    activity: clock_activity,
                    note: if clocks.width_reserved() {
                        "在系统时钟区域显示，已启用自动与自定义宽度"
                    } else if clocks.safety_paused() && enabled {
                        "宽度预留已暂停保护，当前按默认宽度显示"
                    } else if enabled && !clocks.is_empty() {
                        "在系统时钟区域显示，宽度随任务栏调整"
                    } else {
                        "在系统时钟区域显示，支持自动与自定义宽度"
                    },
                },
                Row {
                    support: Support::Ready,
                    activity: input_activity,
                    note: "点击打开日历，滚轮调音量或中键静音",
                },
                Row {
                    support: Support::Ready,
                    activity: tray_activity,
                    note: tray_note,
                },
            ],
            primary: if enabled || mirror {
                CHECK
            } else {
                CLOCK_SETTINGS
            },
        }
    }

    pub(super) fn overview(
        &self,
        config: &Config,
        session: Option<&ServiceSnapshot>,
        single_screen: bool,
        desktop: bool,
    ) -> Overview {
        let report = self.snapshot.as_ref().map(|snapshot| &snapshot.report);
        let status = session.map(|s| s.status).unwrap_or(Status::Disabled);
        let active = session
            .filter(|_| status == Status::Running)
            .and_then(|s| s.active);
        let clock = session.map_or(config.tray.clock_enabled, |s| s.clock_enabled);
        let input = config.clock.click_action == ClickAction::CalendarWeather
            || config.clock.volume_scroll
            || config.clock.volume_mute;
        let tray = config.tray.enabled && config.tray.show_icons;
        let rows = FEATURES.map(|feature| {
            let (wanted, confirmed, mut note) = match feature {
                Feature::ClockAppearance => (
                    clock,
                    active.map(|a| a.clocks > 0),
                    "自定义时间、日期、天气和字体",
                ),
                Feature::ClockInput => (
                    clock && input,
                    active.and_then(|a| a.input),
                    "点击打开时间弹层，滚轮调音量或中键静音",
                ),
                Feature::TrayMirroring | Feature::SystemAreas => (
                    tray,
                    active.and_then(|a| a.tray),
                    "在副屏显示主屏的托盘图标和系统菜单",
                ),
            };
            let mut support = system_support(report, feature);
            if status == Status::Unsupported && wanted && support.ready() {
                support = Support::Pending;
            }
            let activity = if confirmed == Some(true) {
                if support != Support::PrimaryOnly {
                    support = Support::Ready;
                }
                if feature == Feature::ClockAppearance
                    && active.is_some_and(|a| a.clocks < a.requested_clocks)
                {
                    Activity::Partial
                } else {
                    Activity::Running
                }
            } else if !wanted {
                if feature == Feature::ClockInput && input {
                    Activity::NoClock
                } else {
                    Activity::Off
                }
            } else if feature == Feature::TrayMirroring && single_screen {
                Activity::NoDisplay
            } else {
                match status {
                    Status::Running if confirmed.is_none() => Activity::Unknown,
                    Status::Running | Status::Disabled => Activity::Disconnected,
                    Status::Preparing | Status::Busy => Activity::Connecting,
                    Status::Waiting => Activity::Waiting,
                    Status::Suspended => Activity::Paused,
                    Status::Unsupported if desktop && feature == Feature::ClockAppearance => {
                        Activity::Desktop
                    }
                    Status::Unsupported => Activity::Waiting,
                    Status::Restoring => Activity::Restoring,
                    Status::RestoreBlocked => Activity::RestoreBlocked,
                }
            };
            if self.busy && report.is_none() && confirmed != Some(true) {
                support = Support::Checking;
            }
            note = match (feature, activity) {
                (_, Activity::Unknown) => "当前连接未返回这项状态",
                (_, Activity::NoDisplay) => "接入副屏后会自动尝试连接",
                (_, Activity::Desktop) => "当前在任务栏上方显示独立时钟",
                (_, Activity::Partial) => "部分屏幕未接入，请检查显示范围",
                (Feature::ClockAppearance, Activity::Running)
                    if support == Support::PrimaryOnly =>
                {
                    "当前 Windows 版本仅支持主屏时钟"
                }
                (Feature::ClockInput, Activity::Running)
                    if config.clock.click_action == ClickAction::SystemCalendar =>
                {
                    "点击使用系统日历，音量操作由 ChronoTray 处理"
                }
                (Feature::ClockInput, Activity::Running)
                    if !config.clock.volume_scroll && !config.clock.volume_mute =>
                {
                    "点击打开时间弹层"
                }
                (Feature::ClockInput, Activity::Running) if !config.clock.volume_mute => {
                    "点击打开时间弹层，滚轮调音量"
                }
                (Feature::ClockInput, Activity::Running) if !config.clock.volume_scroll => {
                    "点击打开时间弹层，中键静音"
                }
                (Feature::ClockAppearance, Activity::Running)
                    if active.is_some_and(|a| a.clocks > 1) =>
                {
                    "已在多个屏幕显示自定义时钟"
                }
                (Feature::TrayMirroring, Activity::Disconnected)
                    if config.tray.scope == MonitorScope::Primary =>
                {
                    "请在交互与多屏中选择副屏"
                }
                (_, Activity::Disconnected | Activity::Paused) => "在诊断详情中查看连接原因",
                _ => note,
            };
            Row {
                support,
                activity,
                note,
            }
        });
        let ready = rows.iter().filter(|row| row.support.ready()).count();
        let running = rows
            .iter()
            .filter(|row| row.activity == Activity::Running)
            .count();
        let issue = rows.iter().any(|row| {
            matches!(
                row.activity,
                Activity::Partial | Activity::Disconnected | Activity::Unknown
            )
        });
        let needs_display = rows[2].activity == Activity::Disconnected
            && config.tray.scope == MonitorScope::Primary;
        let (title, hint, primary) = if self.busy {
            ("正在检查任务栏兼容性…", "检查完成后会更新适配情况。", CHECK)
        } else if self.error.is_some() {
            ("未能完成检查", "请重新检查，当前连接状态仍可查看。", CHECK)
        } else if status == Status::RestoreBlocked {
            (
                "系统任务栏恢复失败",
                "前往时钟设置重试恢复。",
                CLOCK_SETTINGS,
            )
        } else if status == Status::Restoring {
            ("正在恢复系统任务栏", "恢复完成后会自动更新状态。", 0)
        } else if status == Status::Suspended {
            (
                "任务栏连接已暂停",
                "连续连接失败，请在时钟设置中重试。",
                CLOCK_SETTINGS,
            )
        } else if status == Status::Unsupported {
            (
                "原生任务栏暂未适配",
                if desktop {
                    "独立时钟正在运行，稍后会自动重试原生适配。"
                } else {
                    "保持联网，ChronoTray 会自动重试适配。"
                },
                CHECK,
            )
        } else if matches!(status, Status::Waiting | Status::Preparing | Status::Busy) {
            ("正在连接任务栏", "连接完成后会自动更新各项运行状态。", 0)
        } else if issue {
            (
                if running > 0 || rows[0].activity == Activity::Partial {
                    "部分功能已接入"
                } else {
                    "任务栏尚未连接"
                },
                if needs_display {
                    "请在交互与多屏中选择副屏"
                } else {
                    "展开诊断详情，查看连接信息。"
                },
                if needs_display {
                    TRAY_SETTINGS
                } else {
                    DETAILS
                },
            )
        } else if rows[0].support == Support::PrimaryOnly {
            (
                "任务栏时钟仅支持主屏",
                "请在交互与多屏中选择主屏或所有显示器。",
                TRAY_SETTINGS,
            )
        } else if ready == rows.len() {
            if running == rows.len() {
                (
                    "这台电脑已适配",
                    "任务栏时钟、鼠标操作和副屏托盘都在运行。",
                    0,
                )
            } else if !clock {
                (
                    "这台电脑已适配",
                    "可在时钟设置中启用自定义任务栏时钟。",
                    CLOCK_SETTINGS,
                )
            } else if rows[2].activity == Activity::NoDisplay {
                (
                    "这台电脑已适配",
                    "接入副屏后，ChronoTray 会自动尝试复制托盘。",
                    TRAY_SETTINGS,
                )
            } else {
                (
                    "这台电脑已适配",
                    "已启用的功能正在运行，可在交互与多屏中调整。",
                    TRAY_SETTINGS,
                )
            }
        } else if ready > 0 {
            (
                "部分功能已适配",
                if rows[0].support.ready() {
                    "时钟可用，副屏托盘的适配情况见下方。"
                } else {
                    "可先使用已适配的功能。"
                },
                if rows[0].support.ready() {
                    CLOCK_SETTINGS
                } else {
                    TRAY_SETTINGS
                },
            )
        } else if rows
            .iter()
            .any(|r| matches!(r.support, Support::Missing | Support::Unknown))
        {
            (
                "还不能确认任务栏兼容性",
                "请重新检查，或保存系统报告帮助排查。",
                CHECK,
            )
        } else {
            (
                "这台电脑尚未适配",
                "启用时钟后会联网尝试自动适配。",
                CLOCK_SETTINGS,
            )
        };
        Overview {
            title,
            hint,
            rows,
            primary,
        }
    }
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum Badge {
    Ready = 1,
    Active,
    Quiet,
    Attention,
}
impl Badge {
    unsafe fn show(self, hwnd: HWND, label: &str) {
        unsafe {
            SetPropW(
                hwnd,
                wide("LiteTray.Badge").as_ptr(),
                self as usize as HANDLE,
            );
            set_text(hwnd, label);
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

pub(super) unsafe fn draw_badge(
    hwnd: HWND,
    dc: HDC,
    bounds: RECT,
    theme: design::Theme,
    dark: bool,
    kind: usize,
) {
    unsafe {
        let color = if theme.high_contrast {
            theme.text
        } else if kind == Badge::Active as usize {
            if dark {
                rgb(99, 222, 178)
            } else {
                rgb(0, 100, 74)
            }
        } else if kind == Badge::Attention as usize {
            if dark {
                rgb(255, 192, 117)
            } else {
                rgb(142, 68, 8)
            }
        } else if kind == Badge::Ready as usize {
            theme.accent
        } else {
            theme.muted
        };
        let background = if theme.high_contrast {
            theme.surface
        } else {
            design::blend(theme.surface, color, 10)
        };
        let inset = bounds.right / 14;
        let badge = design::rect(inset, 0, bounds.right - 2 * inset, bounds.bottom);
        design::rounded(
            dc,
            badge,
            background,
            if theme.high_contrast {
                color
            } else {
                background
            },
            bounds.bottom / 2,
        );
        design::text(
            dc,
            &window_text(hwnd),
            bounds,
            SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT,
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

fn limitation_text(key: &str) -> &'static str {
    tr(match key {
        "third_party_hover_popups_require_separate_validation" => {
            "第三方图标的悬停窗口需在对应应用中确认。"
        }
        "system_icon_and_cross_monitor_menu_validation_incomplete" => {
            "系统图标和跨屏菜单需在实际操作中确认。"
        }
        _ => "部分操作仍需验证，详见诊断详情。",
    })
}
fn scenario_name(scenario: ValidationScenario) -> &'static str {
    tr(match scenario {
        ValidationScenario::ModuleLayout => "模块与布局",
        ValidationScenario::ClockUpdateRestore => "时钟更新与恢复",
        ValidationScenario::TrayPrepareStop => "托盘准备与停止",
        ValidationScenario::TrayMirroring => "副屏托盘复制",
        ValidationScenario::PointerInteractions => "点击、音量与菜单",
        ValidationScenario::MultiMonitor => "主副屏时钟与布局",
        ValidationScenario::MixedDpi => "混合 DPI 与设备变化",
    })
}
fn validation_status(status: ValidationStatus) -> &'static str {
    tr(match status {
        ValidationStatus::Tested => "已有实测（限定范围）",
        ValidationStatus::Historical => "历史记录，当前包未复测",
        ValidationStatus::NotRun => "此版本暂无实测记录",
    })
}
fn selected_profile(snapshot: &Snapshot) -> Option<&SupportProfile> {
    // Partial disk matches do not inherit a profile's acceptance history.
    snapshot
        .report
        .all_profile_images_matched
        .then(|| {
            snapshot
                .supported_profiles
                .iter()
                .find(|profile| Some(&profile.profile_id) == snapshot.report.profile_id.as_ref())
        })
        .flatten()
}
fn evidence_text(snapshot: Option<&Snapshot>) -> String {
    let Some(snapshot) = snapshot else {
        return tr("检测后显示所匹配资料的实测记录。").into();
    };
    let Some(profile) = selected_profile(snapshot) else {
        return tr("本机尚未完整匹配已收录资料，不能套用其他模块的实测结果。\r\n独立日历、日程等功能不依赖任务栏接管。").into();
    };
    profile
        .evidence
        .iter()
        .map(|item| {
            format!(
                "{}：{}",
                scenario_name(item.scenario),
                validation_status(item.status)
            )
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}
fn catalog_text(snapshot: Option<&Snapshot>) -> String {
    let Some(snapshot) = snapshot else {
        return tr("检测后显示本版本内置的模块资料。").into();
    };
    snapshot
        .supported_profiles
        .iter()
        .map(|profile| {
            let clock = profile
                .evidence
                .iter()
                .find(|item| item.scenario == ValidationScenario::ClockUpdateRestore);
            format!(
                "{}\r\n{} · {} {}",
                profile.system_label,
                profile.profile_id,
                tr("时钟验收："),
                clock
                    .map(|item| validation_status(item.status))
                    .unwrap_or(tr("此版本暂无实测记录"))
            )
        })
        .collect::<Vec<_>>()
        .join("\r\n\r\n")
}
fn details_text(snapshot: &Snapshot) -> String {
    if snapshot.report.scope == "classic_taskbar" {
        let summary = snapshot
            .report
            .profile_selection_reason
            .as_deref()
            .map(tr)
            .unwrap_or_else(|| tr("Windows 10 支持经典任务栏时钟和副屏托盘复制。"));
        return format!(
            "{}\r\n{} {}\r\n{}",
            snapshot.os.label(),
            tr("检测时间："),
            snapshot.checked_at.to_rfc3339(),
            summary
        );
    }
    let recognized = snapshot
        .report
        .modules
        .iter()
        .filter(|module| module.status == inventory::ModuleStatus::Matched)
        .count();
    let equivalent = snapshot
        .report
        .modules
        .iter()
        .filter(|module| {
            module.recognition.as_ref().is_some_and(|item| {
                item.basis
                    == litetray_adapter_protocol::compatibility::MatchBasis::ExecutionEquivalent
            })
        })
        .count();
    let mut lines = vec![
        snapshot.os.label(),
        format!("{} {}", tr("检测时间："), snapshot.checked_at.to_rfc3339()),
        format!("{} {recognized}/{} · {} {equivalent}", tr("已识别模块："), snapshot.report.modules.len(), tr("实现等价：")),
        tr("磁盘识别后，启用时仍会核验运行中的模块与控件。托盘暂不兼容时，已兼容的时钟可继续运行。").into(),
        format!("\r\n{}\r\n{}", tr("已登记的实测范围"), evidence_text(Some(snapshot))),
    ];
    if let Some(reason) = &snapshot.report.profile_selection_reason {
        lines.push(format!("{} {reason}", tr("资料选择：")));
    }
    for module in &snapshot.report.modules {
        lines.push(format!("\r\n{} · {:?}", module.name, module.status));
        if let Some(image) = &module.image {
            lines.push(format!("SHA-256: {}", image.sha256));
        }
        if let Some(reason) = &module.reason {
            lines.push(reason.clone());
        }
        if let Some(recognition) = &module.recognition {
            lines.push(format!(
                "{} {}",
                tr("识别方式："),
                tr(match recognition.basis {
                    litetray_adapter_protocol::compatibility::MatchBasis::ExactImage =>
                        "完整模块匹配",
                    litetray_adapter_protocol::compatibility::MatchBasis::ExecutionEquivalent =>
                        "实现等价（仅允许已定义的元数据变化）",
                })
            ));
            lines.push(recognition.implementation.clone());
            lines.push(format!(
                "{} {}",
                tr("参考实现："),
                recognition.evidence_profile
            ));
        } else {
            lines.push(tr(match module.status {
                inventory::ModuleStatus::Missing => "处理建议：确认系统组件完整，完成 Windows 更新后重新检测。",
                inventory::ModuleStatus::InvalidImage | inventory::ModuleStatus::ReadFailed => "处理建议：模块读取或结构核验失败；完成系统更新后重新检测，并保留报告中的具体错误。",
                _ => "此模块尚无内置记录。启用时会获取匹配符号并自动分析，运行结果可在时钟设置中查看。",
            }).into());
        }
    }
    if let Some(plan) = &snapshot.report.implementation {
        lines.push(format!(
            "\r\n{} {:?} / {:?}\r\nHostChild: {:#x}; ChildSource: {:#x}; Tray: {:?}",
            tr("当前实现组合："),
            plan.source_recipe,
            plan.topology,
            plan.host_child_offset,
            plan.child_source_offset,
            plan.tray_abi
        ));
        if let Some(notification) = &plan.notification_area {
            lines.push(format!(
                "NotificationHostChild: {:#x}; NotificationParent: {:#x}",
                notification.child_offset, notification.parent_offset
            ));
        }
        if let Some(geometry) = plan.tray_geometry {
            use litetray_adapter_protocol::compatibility::TrayGeometry;
            lines.push(tr(match geometry {
                TrayGeometry::NotificationAreaBounds => "坐标入口用途：通知区域与图标边界。拖放使用另一路径，完整交互仍待验收。",
                TrayGeometry::DragDropHitTesting => "坐标入口用途：托盘拖放命中测试。已与 Copilot 按钮的坐标入口区分，完整交互仍待验收。",
                TrayGeometry::LegacyUnclassified => "坐标入口用途：历史实现，尚未完成调用用途分类。",
            }).into());
        }
    }
    if let Some(profile) = selected_profile(snapshot) {
        for item in &profile.evidence {
            lines.push(format!(
                "\r\n{} · {}\r\n{}\r\n{}",
                scenario_name(item.scenario),
                validation_status(item.status),
                tr(item.scope),
                tr(item.detail)
            ));
        }
    }
    for feature in &snapshot.report.features {
        for reason in &feature.reasons {
            lines.push(format!("{}: {reason}", feature_name(feature.feature)));
        }
        for key in &feature.baseline_limitations {
            lines.push(format!(
                "{}: {} [{key}]",
                feature_name(feature.feature),
                limitation_text(key)
            ));
        }
    }
    lines.push(format!(
        "\r\n{}\r\n{}",
        tr("已收录的模块资料"),
        catalog_text(Some(snapshot))
    ));
    lines.join("\r\n")
}

fn export_snapshot(snapshot: &Snapshot, directory: &Path) -> Result<PathBuf, String> {
    // Do not rerun detection while exporting: this report is the displayed
    // snapshot, including its timestamp and the documented evidence limits.
    let value = serde_json::json!({
        "schema":1,"kind":"litetray_compatibility_check",
        "checked_at":snapshot.checked_at,"os":snapshot.os,
        "compatibility":snapshot.report,"supported_profiles":snapshot.supported_profiles,
    });
    let bytes = serde_json::to_vec_pretty(&value).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    static NEXT_EXPORT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let sequence = NEXT_EXPORT.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!(
            "compatibility-{}-{}-{sequence}.json",
            Utc::now().format("%Y%m%d-%H%M%S-%3f"),
            std::process::id()
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(&bytes)
                    .and_then(|_| file.sync_all())
                    .map_err(|error| error.to_string())?;
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("无法创建独立报告文件".into())
}

impl App {
    pub(super) unsafe fn compatibility_settings(&mut self, width: i32) {
        unsafe {
            let (x, w) = settings::content_column(width, 748);
            let summary = self.control("STATIC", "", SUMMARY, SS_LEFT as u32, x, 94, w - 170, 32);
            widgets::heading(summary, self.dpi);
            self.button("重新检查", CHECK, x + w - 146, 89, 146);
            self.control("STATIC", "", NEXT_STEP, SS_LEFT as u32, x, 137, w, 40);
            let os_w = (w * 54 / 100).clamp(240, 420);
            let os = self.control("STATIC", "", OS, SS_LEFT as u32, x, 180, os_w, 40);
            let message = self.control(
                "STATIC",
                "",
                MESSAGE,
                SS_LEFT as u32,
                x + os_w + 12,
                180,
                w - os_w - 12,
                40,
            );
            let column = 140;
            let support_x = x + w - column * 2 - 16;
            let activity_x = x + w - column;
            let name_width = w - column * 2 - 36;
            let name = self.label("功能", x, 232, name_width, 24);
            let support = self.control(
                "STATIC",
                "适配情况",
                0,
                SS_CENTER,
                support_x,
                232,
                column,
                24,
            );
            let activity = self.control(
                "STATIC",
                "当前状态",
                0,
                SS_CENTER,
                activity_x,
                232,
                column,
                24,
            );
            for field in [os, message, name, support, activity] {
                SetPropW(field, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
            }
            self.divider(x, 263, w);
            for (index, feature) in FEATURES.into_iter().enumerate() {
                let y = 281 + index as i32 * 88;
                self.label(feature_name(feature), x, y, name_width, 24);
                let note = self.control(
                    "STATIC",
                    "",
                    FEATURE_NOTE + index as u16,
                    SS_LEFT as u32,
                    x,
                    y + 26,
                    name_width,
                    42,
                );
                SetPropW(note, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
                for (base, left) in [(FEATURE_STATUS, support_x), (FEATURE_ACTIVITY, activity_x)] {
                    self.control(
                        "STATIC",
                        "",
                        base + index as u16,
                        SS_CENTER,
                        left,
                        y + 8,
                        column,
                        32,
                    );
                }
            }
            self.divider(x, 535, w);
            self.button("时钟设置", CLOCK_SETTINGS, x, 559, 160);
            self.button("交互与多屏", TRAY_SETTINGS, x + 172, 559, 190);
            self.button("查看诊断详情", DETAILS, x + w - 176, 559, 176);
            self.button("保存系统报告", EXPORT, x, 626, 178);
            self.button("打开报告文件夹", OPEN_REPORT, x + 190, 626, 202);
            self.control("STATIC", "", EXPORT_MESSAGE, SS_LEFT as u32, x, 675, w, 40);
            let details = self.control(
                "EDIT",
                "",
                DETAIL_TEXT,
                WS_TABSTOP
                    | WS_VSCROLL
                    | ES_MULTILINE as u32
                    | ES_READONLY as u32
                    | ES_AUTOVSCROLL as u32,
                x,
                722,
                w,
                280,
            );
            SendMessageW(details, EM_SETLIMITTEXT, 512 * 1024, 0);
            self.sync_compatibility_controls();
        }
    }
    pub(super) unsafe fn show_overview(&self, overview: Overview) {
        unsafe {
            set_text(self.field(SUMMARY), overview.title);
            set_text(self.field(NEXT_STEP), overview.hint);
            for id in [CLOCK_SETTINGS, TRAY_SETTINGS, CHECK, DETAILS] {
                let button = self.field(id);
                if id == overview.primary {
                    SetPropW(button, wide("LiteTray.Primary").as_ptr(), 1usize as HANDLE);
                } else {
                    RemovePropW(button, wide("LiteTray.Primary").as_ptr());
                }
                InvalidateRect(button, null(), 0);
            }
            for (index, row) in overview.rows.into_iter().enumerate() {
                let offset = index as u16;
                let support = match row.support {
                    Support::Ready => Badge::Ready,
                    Support::PrimaryOnly | Support::Pending | Support::Missing => Badge::Attention,
                    _ => Badge::Quiet,
                };
                let activity = match row.activity {
                    Activity::Running => Badge::Active,
                    Activity::Off | Activity::NoClock | Activity::NoDisplay | Activity::Unknown => {
                        Badge::Quiet
                    }
                    Activity::Connecting | Activity::Restoring | Activity::Desktop => Badge::Ready,
                    _ => Badge::Attention,
                };
                support.show(self.field(FEATURE_STATUS + offset), row.support.label());
                activity.show(self.field(FEATURE_ACTIVITY + offset), row.activity.label());
                set_text(self.field(FEATURE_NOTE + offset), row.note);
            }
        }
    }
    pub(super) unsafe fn refresh_compatibility_status(&self) {
        if self.page != PAGE {
            return;
        }
        let state = &self.compatibility;
        let session = self.taskbar.as_ref().map(|service| service.snapshot());
        if session.as_ref().is_some_and(|s| s.status == Status::Busy)
            && state.rendered.get().is_some()
        {
            return;
        }
        let overview = if self.classic_mode {
            State::classic_overview(
                &self.desktop_clocks,
                &self.saved,
                self.clock_enabled(),
                self.desktop_clock_error.is_some(),
                self.monitor_snapshot.displays.len() == 1,
            )
        } else {
            state.overview(
                &self.saved,
                session.as_ref(),
                self.monitor_snapshot.displays.len() == 1,
                !self.desktop_clocks.is_empty() && self.desktop_clock_error.is_none(),
            )
        };
        let reason = if self.classic_mode {
            self.desktop_clock_error
                .clone()
                .or_else(|| self.desktop_clocks.reservation_error().map(str::to_owned))
        } else {
            session.and_then(|s| s.reason)
        };
        let changed = state.rendered.replace(Some(overview)) != Some(overview);
        unsafe {
            if changed {
                self.show_overview(overview);
            }
            if state.details_open && (changed || *state.reason.borrow() != reason) {
                let mut text = state.diagnostic_details();
                if let Some(message) = reason.as_deref() {
                    text = format!("{}\r\n{message}\r\n\r\n{text}", tr("当前连接"));
                }
                set_text(self.field(DETAIL_TEXT), &text);
                state.reason.replace(reason);
            }
        }
    }
    pub(super) unsafe fn sync_compatibility_controls(&self) {
        unsafe {
            if self.page != PAGE || self.page_host.is_null() {
                return;
            }
            let state = &self.compatibility;
            let snapshot = state.snapshot.as_deref();
            let has_details =
                snapshot.is_some() || state.error.is_some() || state.export_error.is_some();
            state.rendered.set(None);
            self.refresh_compatibility_status();
            EnableWindow(self.field(CHECK), i32::from(!state.busy));
            EnableWindow(
                self.field(EXPORT),
                i32::from(snapshot.is_some() && !state.busy && !state.export_busy),
            );
            EnableWindow(self.field(DETAILS), i32::from(has_details));
            EnableWindow(
                self.field(OPEN_REPORT),
                i32::from(state.export_path.is_some() && !state.export_busy),
            );
            set_text(
                self.field(CHECK),
                if state.busy {
                    "检查中…"
                } else {
                    "重新检查"
                },
            );
            set_text(
                self.field(EXPORT),
                if state.export_busy {
                    "保存中…"
                } else {
                    "保存系统报告"
                },
            );
            set_text(
                self.field(OS),
                &snapshot
                    .map(|value| value.os.short_label())
                    .unwrap_or_else(|| tr("这台电脑").into()),
            );
            set_text(self.field(MESSAGE), &state.check_message());
            let export = state.export_message();
            set_text(
                self.field(EXPORT_MESSAGE),
                if export.is_empty() {
                    tr("报告仅包含系统版本和文件适配信息。")
                } else {
                    &export
                },
            );
            set_text(self.field(STATUS), &state.footer());
            set_text(
                self.field(DETAILS),
                if state.details_open {
                    "收起诊断详情"
                } else {
                    "查看诊断详情"
                },
            );
            for id in [EXPORT, OPEN_REPORT, EXPORT_MESSAGE, DETAIL_TEXT] {
                ShowWindow(
                    self.field(id),
                    if state.details_open && has_details {
                        SW_SHOWNA
                    } else {
                        SW_HIDE
                    },
                );
            }
            page::finish(self.page_host);
        }
    }
    pub(super) unsafe fn start_compatibility_check(&mut self) {
        unsafe {
            if self.compatibility.busy {
                return;
            }
            self.compatibility.attempted = true;
            self.compatibility.busy = true;
            self.compatibility.error = None;
            self.compatibility.last_attempt = Some(Utc::now());
            self.sync_compatibility_controls();
            let sender = self.tx.clone();
            let window = self.hwnd as usize;
            if let Err(error) = thread::Builder::new()
                .name("compatibility-check".into())
                .spawn(move || {
                    let result = collect_current().map(Box::new);
                    if sender.send(Event::Compatibility(result)).is_ok() {
                        PostMessageW(window as HWND, WM_RESULT, 0, 0);
                    }
                })
            {
                self.compatibility.finish(Err(error.to_string()));
                self.sync_compatibility_controls();
            }
        }
    }
    pub(super) unsafe fn receive_compatibility(&mut self, result: Result<Box<Snapshot>, String>) {
        unsafe {
            self.compatibility.finish(result);
            self.sync_compatibility_controls();
        }
    }
    pub(super) unsafe fn export_compatibility(&mut self) {
        unsafe {
            if self.compatibility.busy || self.compatibility.export_busy {
                return;
            }
            let Some(snapshot) = self.compatibility.snapshot.clone() else {
                return;
            };
            self.compatibility.export_busy = true;
            self.compatibility.export_error = None;
            self.sync_compatibility_controls();
            let directory = config::data_dir().join("reports");
            let sender = self.tx.clone();
            let window = self.hwnd as usize;
            if let Err(error) = thread::Builder::new()
                .name("compatibility-export".into())
                .spawn(move || {
                    let result = export_snapshot(&snapshot, &directory);
                    if sender.send(Event::CompatibilityExport(result)).is_ok() {
                        PostMessageW(window as HWND, WM_RESULT, 0, 0);
                    }
                })
            {
                self.compatibility.export_busy = false;
                self.compatibility.export_error = Some(error.to_string());
                self.sync_compatibility_controls();
            }
        }
    }
    pub(super) unsafe fn receive_compatibility_export(&mut self, result: Result<PathBuf, String>) {
        unsafe {
            self.compatibility.export_busy = false;
            match result {
                Ok(path) => {
                    self.compatibility.export_path = Some(path);
                    self.compatibility.export_error = None;
                }
                Err(error) => self.compatibility.export_error = Some(error),
            }
            self.sync_compatibility_controls();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classic_support_is_separate_from_connection_and_tray_mirroring() {
        let mut clocks = desktop_clock::DesktopClocks::new(true, 19045);
        let default_config = Config::default();
        assert!(default_config.tray.enabled && default_config.tray.show_icons);
        let mut config = default_config;
        config.tray.enabled = false;
        let off = State::classic_overview(&clocks, &config, false, false, false);
        assert_eq!(off.rows[0].activity, Activity::Off);
        assert_eq!(off.primary, CLOCK_SETTINGS);
        let missing = State::classic_overview(&clocks, &config, true, false, false);
        for row in &missing.rows[..2] {
            assert_eq!(row.support, Support::Ready);
            assert_eq!(row.activity, Activity::Disconnected);
        }
        assert_eq!(missing.rows[2].support, Support::Ready);
        let status = |clocks: &desktop_clock::DesktopClocks| {
            let mut mirror_config = Config::default();
            mirror_config.tray.enabled = true;
            mirror_config.tray.show_icons = true;
            State::classic_overview(clocks, &mirror_config, false, false, false).rows[2].activity
        };
        assert_eq!(status(&clocks), Activity::NoDisplay);
        clocks.tray_displays = 2;
        assert_eq!(status(&clocks), Activity::Disconnected);
        clocks.tray_active = 1;
        assert_eq!(status(&clocks), Activity::Partial);
        clocks.tray_active = 2;
        assert_eq!(status(&clocks), Activity::Running);
        assert_eq!(missing.rows[2].activity, Activity::Off);
    }

    fn snapshot() -> Snapshot {
        // Missing files are a real disk collector result, not a synthetic pass.
        let missing = std::env::temp_dir().join(format!(
            "litetray-compatibility-missing-{}",
            std::process::id()
        ));
        Snapshot {
            checked_at: Utc::now(),
            os: OperatingSystem {
                build: 26300,
                ubr: Some(9818),
                display_version: Some("26H2".into()),
                edition: Some("Professional".into()),
                architecture: "x64".into(),
                taskbar_shell: None,
            },
            report: inventory::collect(&missing, Some(26300)).unwrap(),
            supported_profiles: inventory::support_catalog().unwrap(),
        }
    }
    #[test]
    fn disk_match_never_claims_runtime_acceptance_and_partial_match_has_no_evidence() {
        i18n::set_language(Language::En);
        let mut value = snapshot();
        for feature in &mut value.report.features {
            feature.status = FeatureStatus::DiskMatchedLiveCheckRequired;
        }
        for feature in FEATURES {
            assert_eq!(system_support(Some(&value.report), feature), Support::Ready);
        }
        assert!(!details_text(&value).contains("notification_click_crash"));
        let tested_ids: Vec<_> = value
            .supported_profiles
            .iter()
            .filter(|profile| {
                matches!(
                    profile.profile_id.as_str(),
                    "windows11-26300.9818-x64"
                        | "windows11-26200.8457-x64"
                        | "windows11-26200.8037-x64"
                        | "windows11-26100.1742-x64"
                        | "windows11-22621.1702-x64"
                        | "windows11-22631.2861-x64"
                )
            })
            .map(|profile| profile.profile_id.clone())
            .collect();
        assert_eq!(tested_ids.len(), 6);
        for id in tested_ids {
            let tested = if id == "windows11-26200.8037-x64" {
                4
            } else {
                3
            };
            value.report.profile_id = Some(id);
            value.report.all_profile_images_matched = false;
            assert!(selected_profile(&value).is_none());
            assert!(evidence_text(Some(&value)).contains("cannot apply"));
            value.report.all_profile_images_matched = true;
            let evidence = evidence_text(Some(&value));
            assert!(evidence.contains("Tray mirroring"));
            assert!(evidence.contains("Recorded test (limited scope)"));
            assert_eq!(
                evidence.matches("Recorded test (limited scope)").count(),
                tested
            );
            assert_eq!(
                evidence
                    .matches("No test recorded for this version")
                    .count(),
                7 - tested
            );
        }
        for (id, version) in [
            ("windows11-26100.1742-x64", "5.16.0"),
            ("windows11-26200.8037-x64", "5.15.1"),
        ] {
            value.report.profile_id = Some(id.into());
            let details = details_text(&value);
            assert!(details.contains(version));
            assert!(details.contains("WHPX"));
            assert!(details.contains("not a live check"));
        }
        for (id, system) in [
            ("windows11-22621.1702-x64", "22H2 22621.1702"),
            ("windows11-22631.2861-x64", "23H2 22631.2861"),
        ] {
            value.report.profile_id = Some(id.into());
            let details = details_text(&value);
            assert!(details.contains(system));
            assert!(details.contains("frozen test package"));
            assert!(details.contains("56 DIP"));
            assert!(details.contains("Tray sessions and model replication were not activated."));
        }
        i18n::set_language(Language::ZhCn);
    }
    #[test]
    fn active_connection_reports_each_feature_independently_and_respects_fallbacks() {
        use chronotray::taskbar_service::ActiveFeatures;
        let mut config = Config::default();
        config.tray.clock_enabled = true;
        config.tray.enabled = true;
        let mut snapshot = snapshot();
        for feature in &mut snapshot.report.features {
            feature.status = FeatureStatus::UnsupportedModules;
        }
        let state = State {
            snapshot: Some(Arc::new(snapshot)),
            ..Default::default()
        };
        let mut service = ServiceSnapshot {
            enabled: true,
            clock_enabled: true,
            status: Status::Running,
            reason: None,
            active: Some(ActiveFeatures {
                clocks: 2,
                requested_clocks: 2,
                input: Some(true),
                tray: Some(true),
            }),
        };
        let live = state.overview(&config, Some(&service), false, false);
        assert!(
            live.rows
                .iter()
                .all(|r| r.support == Support::Ready && r.activity == Activity::Running)
        );
        let active = service.active.as_mut().unwrap();
        active.clocks = 1;
        active.input = Some(false);
        active.tray = Some(false);
        let partial = state.overview(&config, Some(&service), false, false);
        assert_eq!(partial.rows[0].activity, Activity::Partial);
        assert_eq!(partial.rows[1].activity, Activity::Disconnected);
        assert_eq!(partial.rows[2].support, Support::Pending);
        assert_eq!(partial.rows[2].activity, Activity::Disconnected);
        assert_eq!(
            state.overview(&config, Some(&service), true, false).rows[2].activity,
            Activity::NoDisplay
        );
        service.active.as_mut().unwrap().input = None;
        assert_eq!(
            state.overview(&config, Some(&service), false, false).rows[1].activity,
            Activity::Unknown
        );
        service.status = Status::Unsupported;
        let desktop = state.overview(&config, Some(&service), false, true);
        assert_eq!(desktop.rows[0].activity, Activity::Desktop);
        assert_eq!(desktop.rows[0].support, Support::Pending);
        for (status, expected) in [
            (Status::Preparing, Activity::Connecting),
            (Status::Waiting, Activity::Waiting),
            (Status::Suspended, Activity::Paused),
            (Status::RestoreBlocked, Activity::RestoreBlocked),
        ] {
            service.status = status;
            let view = state.overview(&config, Some(&service), false, false);
            assert!(view.rows.iter().all(|row| row.activity == expected));
        }
    }
    #[test]
    fn failed_rescan_retains_timestamp_and_last_report_without_claiming_fresh_success() {
        i18n::set_language(Language::En);
        let mut state = State::default();
        state.finish(Ok(Box::new(snapshot())));
        let previous = state.snapshot.as_ref().unwrap().checked_at;
        state.busy = true;
        state.finish(Err("fixture failure".into()));
        assert!(!state.busy);
        assert_eq!(state.snapshot.as_ref().unwrap().checked_at, previous);
        assert!(
            state
                .check_message()
                .contains(tr("本次检查失败 · 下方为上次结果"))
        );
        assert!(state.check_message().contains(tr("上次检查：")));
        assert_eq!(
            state.overview(&Config::default(), None, false, false).title,
            "未能完成检查"
        );
        assert!(state.diagnostic_details().contains("fixture failure"));
        i18n::set_language(Language::ZhCn);
    }
    #[test]
    fn reports_are_independent_files_and_keep_displayed_disk_boundary() {
        let value = snapshot();
        let dir = std::env::temp_dir().join(format!(
            "litetray-compatibility-export-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let first = export_snapshot(&value, &dir).unwrap();
        let before = std::fs::read(&first).unwrap();
        let second = export_snapshot(&value, &dir).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), before);
        let result: serde_json::Value = serde_json::from_slice(&before).unwrap();
        assert_eq!(result["compatibility"]["scope"], "disk_only");
        assert_eq!(result["compatibility"]["explorer_accessed"], false);
        assert_eq!(result["compatibility"]["all_profile_images_matched"], false);
        assert_eq!(result["checked_at"], serde_json::json!(value.checked_at));
        std::fs::remove_file(first).unwrap();
        std::fs::remove_file(second).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn classic_overview_distinguishes_input_display_vertical_and_failure_states() {
        let mut clocks = desktop_clock::DesktopClocks::new(true, 19045);
        let mut config = Config::default();
        config.clock.click_action = ClickAction::CalendarWeather;
        config.tray.enabled = true;
        config.tray.show_icons = true;

        // Clock disabled while input features are configured => NoClock, not Off.
        let off = State::classic_overview(&clocks, &config, false, false, true);
        assert_eq!(off.rows[0].activity, Activity::Off);
        assert_eq!(off.rows[1].activity, Activity::NoClock);
        assert_eq!(off.rows[2].activity, Activity::NoDisplay);

        // Mirror-only failure reports tray copy failure instead of clock failure.
        let mirror_fail = State::classic_overview(&clocks, &config, false, true, false);
        assert!(mirror_fail.hint.contains("托盘复制"));

        // Multi-monitor with only vertical secondary taskbar reports vertical limitation.
        clocks.tray_vertical_displays = 1;
        let vertical = State::classic_overview(&clocks, &config, false, false, false);
        assert_eq!(vertical.rows[2].activity, Activity::Disconnected);
        assert!(vertical.rows[2].note.contains("竖向任务栏"));

        // Multi-monitor with unselected secondary screen distinguishes from single screen.
        clocks.tray_vertical_displays = 0;
        let unselected = State::classic_overview(&clocks, &config, false, false, false);
        assert_eq!(unselected.rows[2].activity, Activity::NoDisplay);
        assert!(unselected.rows[2].note.contains("选择副屏"));

        // Classic shell with built-in secondary tray (e.g. StartAllBack) reports native tray.
        clocks.tray_native = 1;
        let native = State::classic_overview(&clocks, &config, true, false, false);
        assert_eq!(native.rows[2].activity, Activity::Running);
        assert!(native.rows[2].note.contains("自带副屏托盘"));

        // Classic shell managing secondary TrayNotifyWnd without a visible toolbar defers to it.
        clocks.tray_native = 0;
        clocks.tray_external_managed = 1;
        let external = State::classic_overview(&clocks, &config, true, false, false);
        assert_eq!(external.rows[2].activity, Activity::Off);
        assert!(external.rows[2].note.contains("任务栏工具管理"));
    }

    #[test]
    fn os_labels_include_active_taskbar_shell() {
        i18n::set_language(Language::ZhCn);
        let sab = OperatingSystem {
            build: 26300,
            ubr: Some(10075),
            display_version: Some("26H2".into()),
            edition: Some("Professional".into()),
            architecture: "x64".into(),
            taskbar_shell: Some(diagnostics::TaskbarShell {
                name: "StartAllBack".into(),
                version: Some("3.9.30.5441".into()),
                classic: true,
            }),
        };
        assert_eq!(
            sab.short_label(),
            "Windows 11 26H2 · StartAllBack 3.9.30.5441"
        );
        assert!(sab.label().ends_with(" · StartAllBack 3.9.30.5441"));

        let native = OperatingSystem {
            taskbar_shell: Some(diagnostics::TaskbarShell {
                name: "原生任务栏".into(),
                version: None,
                classic: false,
            }),
            ..sab
        };
        assert_eq!(native.short_label(), "Windows 11 26H2 · 原生任务栏");
        i18n::set_language(Language::En);
        assert_eq!(native.short_label(), "Windows 11 26H2 · Native taskbar");
        i18n::set_language(Language::ZhCn);
    }
}
