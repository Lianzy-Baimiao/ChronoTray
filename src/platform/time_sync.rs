//! Windows system clock adjustment, on-demand UAC elevation and Task Scheduler
//! integration for silent background time synchronization.
use crate::{
    config::{self, TimeSyncConfig, TimeSyncInterval, TimeSyncSource},
    time_sync::{self, SyncMeasurement, SyncRecord, SyncTrigger},
};
use chrono::{DateTime, Datelike, Local, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    mem::size_of,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::{Com::*, TaskScheduler::*, Variant::VARIANT};
use windows_core::{BSTR, Interface, PWSTR};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::ConvertSidToStringSidW, *},
    System::{SystemInformation::SetSystemTime, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
};

const SOURCE: &str = "ChronoTray.TimeSync.v1";
const SCHEDULED_ARGUMENTS: &str = "--sync-system-time --scheduled";
const ELEVATED_TIMEOUT_MS: u32 = 30_000;
const TRIGGER_POLL_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskChange {
    Enable(TimeSyncInterval),
    Disable,
    Upgrade,
    Uninstall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskStatus {
    Registered {
        enabled: bool,
        interval_iso: Option<String>,
        matches_exe: bool,
    },
    NotRegistered,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManualSyncOutcome {
    Synced(SyncRecord),
    Cancelled {
        measurement: SyncMeasurement,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum HelperReport {
    Synced { record: SyncRecord },
    Ok,
    Error { message: String },
}

pub fn datetime_to_systemtime(utc: DateTime<Utc>) -> Result<SYSTEMTIME, String> {
    let year = u16::try_from(utc.year()).map_err(|_| "目标年份超出 Windows 系统时间范围")?;
    if !(2020..=2100).contains(&year) {
        return Err(format!("目标年份 {year} 超出安全范围"));
    }
    Ok(SYSTEMTIME {
        wYear: year,
        wMonth: utc.month() as u16,
        wDayOfWeek: utc.weekday().num_days_from_sunday() as u16,
        wDay: utc.day() as u16,
        wHour: utc.hour() as u16,
        wMinute: utc.minute() as u16,
        wSecond: utc.second() as u16,
        wMilliseconds: (utc.timestamp_subsec_millis()).min(999) as u16,
    })
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut written = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut written,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

fn enable_system_time_privilege() -> Result<(), String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return Err(format!(
                "无法打开进程令牌：{}",
                std::io::Error::last_os_error()
            ));
        }
        let mut luid = LUID {
            LowPart: 0,
            HighPart: 0,
        };
        let priv_name = super::wide("SeSystemtimePrivilege");
        let lookup_ok = LookupPrivilegeValueW(null(), priv_name.as_ptr(), &mut luid);
        if lookup_ok == 0 {
            let err = std::io::Error::last_os_error();
            CloseHandle(token);
            return Err(format!("查询系统时间权限失败：{err}"));
        }
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let adjusted = AdjustTokenPrivileges(token, 0, &tp, 0, null_mut(), null_mut());
        let last_err = GetLastError();
        CloseHandle(token);
        if adjusted == 0 || last_err == ERROR_NOT_ALL_ASSIGNED {
            return Err("当前进程没有修改系统时间的管理员权限".into());
        }
        Ok(())
    }
}

pub fn apply_system_time(target_utc: DateTime<Utc>) -> Result<(), String> {
    enable_system_time_privilege()?;
    let st = datetime_to_systemtime(target_utc)?;
    let ok = unsafe { SetSystemTime(&st) };
    if ok == 0 {
        return Err(format!(
            "写入 Windows 系统时间失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// Performs SNTP measurement, applies it to the Windows system clock and records
/// the result in `time_sync_state.json`. Requires `SeSystemtimePrivilege`.
pub fn sync_in_process(
    sync_config: &TimeSyncConfig,
    trigger: SyncTrigger,
) -> Result<SyncRecord, String> {
    let state_file = time_sync::state_path();
    let mut state = time_sync::load_state(&state_file);
    let now_attempt = Utc::now();
    state.last_attempt_utc = Some(now_attempt);

    let outcome = (|| -> Result<SyncRecord, String> {
        let measurement = time_sync::query_config(sync_config)?;
        let adjusted_utc = measurement.current_target_utc();
        apply_system_time(adjusted_utc)?;
        Ok(SyncRecord {
            synced_at_utc: adjusted_utc,
            server: measurement.server,
            resolved_ip: measurement.resolved_ip,
            stratum: measurement.stratum,
            rtt_ms: measurement.rtt_ms,
            offset_ms: measurement.offset_ms,
            trigger,
        })
    })();

    match &outcome {
        Ok(record) => {
            state.last_success = Some(record.clone());
            state.last_error = None;
            state.last_attempt_utc = Some(record.synced_at_utc);
        }
        Err(error) => {
            state.last_error = Some(error.clone());
        }
    }
    let _ = time_sync::save_state(&state_file, &state);
    outcome
}

/// Performs manual synchronization from the UI worker thread:
/// 1. Direct write if the current process already holds `SeSystemtimePrivilege`.
/// 2. Trigger the existing elevated scheduled task (zero UAC) if permitted.
/// 3. Pre-check NTP reachability without elevation, then elevate once via UAC.
pub fn sync_manual(sync_config: &TimeSyncConfig) -> Result<ManualSyncOutcome, String> {
    time_sync::validate_config(sync_config)?;

    if is_elevated() {
        return sync_in_process(sync_config, SyncTrigger::Manual).map(ManualSyncOutcome::Synced);
    }

    // Check reachability first so unreachable servers fail immediately without a UAC prompt.
    let precheck = time_sync::query_config(sync_config)?;

    // If the background task is registered and points to this binary and saved config matches,
    // attempt to trigger it without UAC; fall back cleanly if Windows denies standard-user Run().
    if matches!(
        query_task_status(),
        TaskStatus::Registered {
            enabled: true,
            matches_exe: true,
            ..
        }
    ) && let Ok(saved) = config::load(&config::data_dir().join("config.json"))
        && saved.time_sync.source == sync_config.source
        && saved.time_sync.custom_server == sync_config.custom_server
        && let Ok(Some(record)) = try_trigger_registered_task()
    {
        return Ok(ManualSyncOutcome::Synced(record));
    }

    let token = make_result_token();
    let report_path = result_token_path(&token)?;
    let args = build_sync_cli_args(sync_config, &token)?;
    let exit_code = match run_elevated(&args) {
        Ok(code) => code,
        Err(ElevationError::Cancelled) => {
            return Ok(ManualSyncOutcome::Cancelled {
                measurement: precheck,
            });
        }
        Err(ElevationError::Failed(error)) => return Err(error),
    };

    let report = read_and_remove_report(&report_path);
    match (exit_code, report) {
        (0, Some(HelperReport::Synced { record })) => Ok(ManualSyncOutcome::Synced(record)),
        (_, Some(HelperReport::Error { message })) => Err(message),
        (0, _) => {
            // Fallback to reading the persisted state if report file wasn't flushed.
            let state = time_sync::load_state(&time_sync::state_path());
            if let Some(record) = state.last_success {
                Ok(ManualSyncOutcome::Synced(record))
            } else {
                Err("提权同步未返回结果".into())
            }
        }
        (code, _) => Err(format!("提权同步失败（退出码 {code}）")),
    }
}

/// Applies a scheduled-task state change from the UI save path.
/// Only invokes UAC elevation when non-elevated and a task mutation is actually required.
pub fn configure_task(change: TaskChange) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    match apply_task_in_process(change, &exe) {
        Ok(()) => Ok(()),
        Err(error) if is_access_denied(&error) && !is_elevated() => {
            let token = make_result_token();
            let report_path = result_token_path(&token)?;
            let args = build_task_cli_args(change, &token);
            match run_elevated(&args) {
                Ok(0) => {
                    let _ = read_and_remove_report(&report_path);
                    Ok(())
                }
                Ok(code) => {
                    if let Some(HelperReport::Error { message }) =
                        read_and_remove_report(&report_path)
                    {
                        Err(message)
                    } else {
                        Err(format!("更新自动对时计划任务失败（退出码 {code}）"))
                    }
                }
                Err(ElevationError::Cancelled) => {
                    let _ = fs::remove_file(&report_path);
                    Err("已取消管理员授权，未能更新自动对时计划任务".into())
                }
                Err(ElevationError::Failed(message)) => {
                    let _ = fs::remove_file(&report_path);
                    Err(message)
                }
            }
        }
        Err(error) => Err(format!("无法更新自动对时计划任务：{error}")),
    }
}

/// Best-effort hook called from `--upgrade-startup` / `--uninstall-startup`.
/// Never blocks non-elevated Setup/Uninstall if the elevated task cannot be modified.
pub fn try_lifecycle_sync(uninstall: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let change = if uninstall {
        TaskChange::Uninstall
    } else {
        TaskChange::Upgrade
    };
    if let Err(error) = apply_task_in_process(change, &exe) {
        crate::event_log::record("time sync task", &format!("lifecycle skipped: {error}"));
    }
}

pub fn query_task_status() -> TaskStatus {
    let Ok(exe) = std::env::current_exe() else {
        return TaskStatus::Unavailable;
    };
    with_scheduler(|scheduler| {
        let Some(task) = scheduler.existing()? else {
            return Ok(TaskStatus::NotRegistered);
        };
        let enabled = unsafe { task.Enabled()? }.as_bool();
        let (path, _args) = task_command(&task)?;
        let interval_iso = task_interval(&task).ok().flatten();
        Ok(TaskStatus::Registered {
            enabled,
            interval_iso,
            matches_exe: Path::new(&path) == exe,
        })
    })
    .unwrap_or(TaskStatus::Unavailable)
}

/// CLI entrypoint for `ChronoTray.exe --sync-system-time [...]`.
pub fn run_sync_cli(args: &[String]) -> Result<(), String> {
    let mut scheduled = false;
    let mut result_token: Option<String> = None;
    let mut source_override: Option<TimeSyncSource> = None;
    let mut server_override: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scheduled" => {
                scheduled = true;
                i += 1;
            }
            "--result-token" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "缺少 --result-token 参数值".to_string())?;
                validate_result_token(value)?;
                result_token = Some(value.clone());
                i += 2;
            }
            "--source" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "缺少 --source 参数值".to_string())?;
                source_override = Some(
                    TimeSyncSource::from_cli_value(value)
                        .ok_or_else(|| format!("无效的对时节点类型：{value}"))?,
                );
                i += 2;
            }
            "--server" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "缺少 --server 参数值".to_string())?;
                time_sync::parse_server_endpoint(value)?;
                server_override = Some(value.clone());
                i += 2;
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }

    let mut cfg = config::load(&config::data_dir().join("config.json"))
        .unwrap_or_default()
        .time_sync;
    if let Some(source) = source_override {
        cfg.source = source;
    }
    if let Some(server) = server_override {
        cfg.custom_server = server;
    }

    let trigger = if scheduled {
        SyncTrigger::Scheduled
    } else {
        SyncTrigger::Manual
    };
    let result = sync_in_process(&cfg, trigger);
    if let Some(token) = result_token
        && let Ok(path) = result_token_path(&token)
    {
        let report = match &result {
            Ok(record) => HelperReport::Synced {
                record: record.clone(),
            },
            Err(message) => HelperReport::Error {
                message: message.clone(),
            },
        };
        write_report(&path, &report);
    }
    result.map(|_| ())
}

/// CLI entrypoint for `ChronoTray.exe --configure-time-sync-task <action> [...]`.
pub fn run_configure_task_cli(args: &[String]) -> Result<(), String> {
    let action = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| "缺少任务操作类型（enable/disable/upgrade/uninstall）".to_string())?;
    let mut interval = TimeSyncInterval::default();
    let mut result_token: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--interval" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "缺少 --interval 参数值".to_string())?;
                interval = TimeSyncInterval::from_cli_value(value)
                    .ok_or_else(|| format!("无效的同步频率：{value}"))?;
                i += 2;
            }
            "--result-token" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "缺少 --result-token 参数值".to_string())?;
                validate_result_token(value)?;
                result_token = Some(value.clone());
                i += 2;
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }

    let change = match action {
        "enable" => TaskChange::Enable(interval),
        "disable" => TaskChange::Disable,
        "upgrade" => TaskChange::Upgrade,
        "uninstall" => TaskChange::Uninstall,
        other => return Err(format!("未知的任务操作：{other}")),
    };

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let result = apply_task_in_process(change, &exe).map_err(|e| format!("无法更新自动对时计划任务：{e}"));
    if let Some(token) = result_token
        && let Ok(path) = result_token_path(&token)
    {
        let report = match &result {
            Ok(()) => HelperReport::Ok,
            Err(message) => HelperReport::Error {
                message: message.clone(),
            },
        };
        write_report(&path, &report);
    }
    result
}

fn validate_result_token(token: &str) -> Result<(), String> {
    if token.is_empty()
        || token.len() > 64
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("无效的结果令牌".into());
    }
    Ok(())
}

fn make_result_token() -> String {
    let mut bytes = [0u8; 12];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = Utc::now().timestamp_nanos_opt().unwrap_or(0) as u64;
        bytes[0..8].copy_from_slice(&nanos.to_le_bytes());
    }
    let mut hex = String::with_capacity(24);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!("{}-{hex}", std::process::id())
}

fn result_token_path(token: &str) -> Result<PathBuf, String> {
    validate_result_token(token)?;
    Ok(config::data_dir().join(format!("time_sync_result-{token}.json")))
}

fn write_report(path: &Path, report: &HelperReport) {
    if let Ok(bytes) = serde_json::to_vec(report) {
        let _ = config::atomic_write(path, &bytes);
    }
}

fn read_and_remove_report(path: &Path) -> Option<HelperReport> {
    let bytes = fs::read(path).ok()?;
    let _ = fs::remove_file(path);
    serde_json::from_slice(&bytes).ok()
}

fn build_sync_cli_args(cfg: &TimeSyncConfig, token: &str) -> Result<String, String> {
    time_sync::validate_config(cfg)?;
    validate_result_token(token)?;
    let mut args = format!(
        "--sync-system-time --result-token {token} --source {}",
        cfg.source.as_cli_value()
    );
    if cfg.source == TimeSyncSource::Custom {
        let server = cfg.custom_server.trim();
        time_sync::parse_server_endpoint(server)?;
        args.push_str(" --server ");
        args.push_str(server);
    }
    Ok(args)
}

fn build_task_cli_args(change: TaskChange, token: &str) -> String {
    match change {
        TaskChange::Enable(interval) => format!(
            "--configure-time-sync-task enable --interval {} --result-token {token}",
            interval.as_cli_value()
        ),
        TaskChange::Disable => {
            format!("--configure-time-sync-task disable --result-token {token}")
        }
        TaskChange::Upgrade => {
            format!("--configure-time-sync-task upgrade --result-token {token}")
        }
        TaskChange::Uninstall => {
            format!("--configure-time-sync-task uninstall --result-token {token}")
        }
    }
}

enum ElevationError {
    Cancelled,
    Failed(String),
}

fn run_elevated(arguments: &str) -> Result<u32, ElevationError> {
    let exe = std::env::current_exe().map_err(|e| ElevationError::Failed(e.to_string()))?;
    let exe_w = super::wide(&exe.to_string_lossy());
    let verb_w = super::wide("runas");
    let params_w = super::wide(arguments);
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb_w.as_ptr();
        info.lpFile = exe_w.as_ptr();
        info.lpParameters = params_w.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            let code = GetLastError();
            if code == ERROR_CANCELLED {
                return Err(ElevationError::Cancelled);
            }
            return Err(ElevationError::Failed(format!(
                "请求管理员权限失败：{}",
                std::io::Error::from_raw_os_error(code as i32)
            )));
        }
        if info.hProcess.is_null() {
            return Err(ElevationError::Failed("未能获取提权子进程句柄".into()));
        }
        let wait = WaitForSingleObject(info.hProcess, ELEVATED_TIMEOUT_MS);
        let mut exit_code = 1u32;
        let got_code = if wait == WAIT_OBJECT_0 {
            GetExitCodeProcess(info.hProcess, &mut exit_code) != 0
        } else {
            false
        };
        CloseHandle(info.hProcess);
        if wait == WAIT_TIMEOUT {
            return Err(ElevationError::Failed("管理员子进程执行超时".into()));
        }
        if !got_code {
            return Err(ElevationError::Failed("未能获取管理员子进程退出状态".into()));
        }
        Ok(exit_code)
    }
}

fn is_access_denied(error: &windows_core::Error) -> bool {
    let code = error.code();
    code == windows_core::HRESULT::from_win32(ERROR_ACCESS_DENIED)
        || code == windows_core::HRESULT(0x80070005u32 as i32)
}

fn current_sid() -> Result<String, String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        #[repr(C)]
        struct UserBuffer {
            user: TOKEN_USER,
            sid: [u8; SECURITY_MAX_SID_SIZE as usize],
        }
        let mut buffer: UserBuffer = std::mem::zeroed();
        let mut written = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            (&raw mut buffer).cast(),
            size_of::<UserBuffer>() as u32,
            &mut written,
        );
        let error = std::io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error.to_string());
        }
        let mut sid = null_mut();
        if ConvertSidToStringSidW(buffer.user.User.Sid, &mut sid) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let value = PWSTR(sid).to_string().map_err(|e| e.to_string());
        LocalFree(sid.cast());
        value
    }
}

struct Scheduler {
    service: ITaskService,
    folder: ITaskFolder,
    name: BSTR,
    sid: String,
}

fn with_scheduler<T>(
    action: impl FnOnce(&mut Scheduler) -> windows_core::Result<T>,
) -> windows_core::Result<T> {
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let sid = current_sid().map_err(|msg| {
        windows_core::Error::new(windows_core::HRESULT::from_win32(ERROR_ACCESS_DENIED), msg)
    })?;
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = init.is_ok();
        let _apartment = Apartment(should_uninit);
        let mut scheduler = Scheduler::connect(sid)?;
        action(&mut scheduler)
    }
}

impl Scheduler {
    fn connect(sid: String) -> windows_core::Result<Self> {
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let empty = VARIANT::default();
            service.Connect(&empty, &empty, &empty, &empty)?;
            let folder = service.GetFolder(&BSTR::from(r"\"))?;
            let name = BSTR::from(format!("ChronoTray-TimeSync-{sid}"));
            Ok(Self {
                service,
                folder,
                name,
                sid,
            })
        }
    }

    fn existing(&self) -> windows_core::Result<Option<IRegisteredTask>> {
        unsafe {
            let task = match self.folder.GetTask(&self.name) {
                Ok(task) => task,
                Err(e) if e.code() == windows_core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND) => {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            };
            let mut source = BSTR::new();
            task.Definition()?.RegistrationInfo()?.Source(&mut source)?;
            if source != SOURCE {
                return Err(windows_core::Error::new(
                    windows_core::HRESULT::from_win32(ERROR_ALREADY_EXISTS),
                    "同名时间同步计划任务由其他程序创建",
                ));
            }
            Ok(Some(task))
        }
    }

    fn register(
        &self,
        exe: &Path,
        interval: TimeSyncInterval,
        replace: bool,
    ) -> windows_core::Result<()> {
        unsafe {
            let task = self.service.NewTask(0)?;
            let reg = task.RegistrationInfo()?;
            reg.SetSource(&SOURCE.into())?;
            reg.SetDescription(&"ChronoTray automatic system time synchronization".into())?;

            let sid = BSTR::from(self.sid.as_str());
            let principal = task.Principal()?;
            principal.SetUserId(&sid)?;
            principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
            principal.SetRunLevel(TASK_RUNLEVEL_HIGHEST)?;

            let triggers = task.Triggers()?;
            // 1. Periodic repeating time trigger (starts 1 minute from now, repeats indefinitely)
            let time_trigger: ITimeTrigger = triggers.Create(TASK_TRIGGER_TIME)?.cast()?;
            let start = (Local::now() + chrono::Duration::minutes(1))
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string();
            time_trigger.SetStartBoundary(&BSTR::from(start))?;
            let rep = time_trigger.Repetition()?;
            rep.SetInterval(&BSTR::from(interval.task_repetition_iso8601()))?;
            rep.SetStopAtDurationEnd(false.into())?;

            // 2. Logon trigger with 1-minute delay so clock calibrates shortly after sign-in
            let logon_trigger: ILogonTrigger = triggers.Create(TASK_TRIGGER_LOGON)?.cast()?;
            logon_trigger.SetUserId(&sid)?;
            logon_trigger.SetDelay(&BSTR::from("PT1M"))?;

            let settings = task.Settings()?;
            settings.SetEnabled(true.into())?;
            settings.SetStartWhenAvailable(true.into())?;
            settings.SetRunOnlyIfNetworkAvailable(true.into())?;
            settings.SetDisallowStartIfOnBatteries(false.into())?;
            settings.SetStopIfGoingOnBatteries(false.into())?;
            settings.SetExecutionTimeLimit(&BSTR::from("PT1M"))?;
            settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;

            let action: IExecAction = task.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
            action.SetPath(&BSTR::from(exe.to_string_lossy().as_ref()))?;
            action.SetArguments(&BSTR::from(SCHEDULED_ARGUMENTS))?;

            let empty = VARIANT::default();
            self.folder.RegisterTaskDefinition(
                &self.name,
                &task,
                if replace {
                    TASK_CREATE_OR_UPDATE
                } else {
                    TASK_CREATE
                }
                .0,
                &VARIANT::from(self.sid.as_str()),
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )?;
            Ok(())
        }
    }
}

fn apply_task_in_process(change: TaskChange, exe: &Path) -> windows_core::Result<()> {
    with_scheduler(|scheduler| {
        let existing = scheduler.existing()?;
        match change {
            TaskChange::Enable(interval) => {
                if let Some(task) = &existing {
                    let (path, args) = task_command(task)?;
                    let enabled = unsafe { task.Enabled()? }.as_bool();
                    let current_iso = task_interval(task).ok().flatten();
                    if Path::new(&path) == exe
                        && args == SCHEDULED_ARGUMENTS
                        && enabled
                        && current_iso.as_deref() == Some(interval.task_repetition_iso8601())
                    {
                        return Ok(());
                    }
                    scheduler.register(exe, interval, true)?;
                } else {
                    scheduler.register(exe, interval, false)?;
                }
                Ok(())
            }
            TaskChange::Upgrade => {
                let Some(task) = &existing else {
                    return Ok(());
                };
                let (path, args) = task_command(task)?;
                if Path::new(&path) == exe && args == SCHEDULED_ARGUMENTS {
                    return Ok(());
                }
                let interval = task_interval(task)
                    .ok()
                    .flatten()
                    .and_then(|iso| interval_from_iso8601(&iso))
                    .unwrap_or_default();
                scheduler.register(exe, interval, true)
            }
            TaskChange::Disable => {
                if existing.is_some() {
                    unsafe { scheduler.folder.DeleteTask(&scheduler.name, 0)? };
                }
                Ok(())
            }
            TaskChange::Uninstall => {
                if let Some(task) = &existing {
                    let (path, _) = task_command(task)?;
                    if same_install(exe, Path::new(&path)) || Path::new(&path) == exe {
                        unsafe { scheduler.folder.DeleteTask(&scheduler.name, 0)? };
                    }
                }
                Ok(())
            }
        }
    })
}

fn try_trigger_registered_task() -> windows_core::Result<Option<SyncRecord>> {
    let state_file = time_sync::state_path();
    let before = time_sync::load_state(&state_file).last_attempt_utc;

    let ran = with_scheduler(|scheduler| {
        let Some(task) = scheduler.existing()? else {
            return Ok(false);
        };
        let empty = VARIANT::default();
        let instance = unsafe { task.Run(&empty)? };
        let deadline = Instant::now() + TRIGGER_POLL_TIMEOUT;
        while Instant::now() < deadline {
            unsafe {
                let _ = instance.Refresh();
                match instance.State() {
                    Ok(state) if state == TASK_STATE_RUNNING || state == TASK_STATE_QUEUED => {
                        thread::sleep(Duration::from_millis(150));
                    }
                    _ => break,
                }
            }
        }
        Ok(true)
    })?;

    if !ran {
        return Ok(None);
    }

    let after = time_sync::load_state(&state_file);
    if after.last_attempt_utc != before
        && let Some(record) = after.last_success
    {
        return Ok(Some(record));
    }
    Ok(None)
}

fn task_command(task: &IRegisteredTask) -> windows_core::Result<(String, String)> {
    unsafe {
        let action: IExecAction = task.Definition()?.Actions()?.get_Item(1)?.cast()?;
        let mut path = BSTR::new();
        let mut args = BSTR::new();
        action.Path(&mut path)?;
        action.Arguments(&mut args)?;
        Ok((path.to_string(), args.to_string()))
    }
}

fn task_interval(task: &IRegisteredTask) -> windows_core::Result<Option<String>> {
    unsafe {
        let triggers = task.Definition()?.Triggers()?;
        let mut count = 0i32;
        triggers.Count(&mut count)?;
        for idx in 1..=count {
            let trigger = triggers.get_Item(idx)?;
            let mut interval = BSTR::new();
            if trigger.Repetition()?.Interval(&mut interval).is_ok() {
                let s = interval.to_string();
                if !s.is_empty() {
                    return Ok(Some(s));
                }
            }
        }
        Ok(None)
    }
}

fn interval_from_iso8601(iso: &str) -> Option<TimeSyncInterval> {
    TimeSyncInterval::ALL
        .into_iter()
        .find(|item| item.task_repetition_iso8601().eq_ignore_ascii_case(iso))
}

fn same_install(exe: &Path, target: &Path) -> bool {
    let Some(versions) = exe.parent().and_then(Path::parent) else {
        return false;
    };
    versions
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("versions"))
        && target.file_name().is_some_and(|name| {
            name.eq_ignore_ascii_case("ChronoTray.exe") || name.eq_ignore_ascii_case("LiteTray.exe")
        })
        && target
            .parent()
            .and_then(Path::parent)
            .is_some_and(|folder| {
                folder
                    .as_os_str()
                    .eq_ignore_ascii_case(versions.as_os_str())
            })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn converts_utc_datetime_to_windows_systemtime() {
        let dt = Utc.with_ymd_and_hms(2026, 12, 24, 15, 30, 45).unwrap()
            + chrono::Duration::milliseconds(678);
        let st = datetime_to_systemtime(dt).unwrap();
        assert_eq!(st.wYear, 2026);
        assert_eq!(st.wMonth, 12);
        assert_eq!(st.wDay, 24);
        assert_eq!(st.wHour, 15);
        assert_eq!(st.wMinute, 30);
        assert_eq!(st.wSecond, 45);
        assert_eq!(st.wMilliseconds, 678);
        assert_eq!(st.wDayOfWeek, 4); // Thursday
    }

    #[test]
    fn rejects_unsafe_years_for_systemtime() {
        let old = Utc.with_ymd_and_hms(2010, 1, 1, 0, 0, 0).unwrap();
        assert!(datetime_to_systemtime(old).is_err());
    }

    #[test]
    fn maps_iso8601_intervals_roundtrip() {
        for item in TimeSyncInterval::ALL {
            assert_eq!(interval_from_iso8601(item.task_repetition_iso8601()), Some(item));
            assert_eq!(
                TimeSyncInterval::from_cli_value(item.as_cli_value()),
                Some(item)
            );
        }
    }

    #[test]
    fn validates_result_tokens_and_cli_arguments() {
        assert!(validate_result_token("1234-abcdef0123").is_ok());
        for bad in ["", "../escape", "a/b", "a\\b", "tok en", "tok;id"] {
            assert!(validate_result_token(bad).is_err(), "expected err for {bad}");
        }
        let mut cfg = TimeSyncConfig::default();
        let args = build_sync_cli_args(&cfg, "99-abc").unwrap();
        assert!(args.contains("--sync-system-time"));
        assert!(args.contains("--source auto_china"));
        assert!(!args.contains("--server"));

        cfg.source = TimeSyncSource::Custom;
        cfg.custom_server = "ntp.aliyun.com:123".into();
        let custom_args = build_sync_cli_args(&cfg, "99-abc").unwrap();
        assert!(custom_args.contains("--source custom"));
        assert!(custom_args.contains("--server ntp.aliyun.com:123"));
    }
}
