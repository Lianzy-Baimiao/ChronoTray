//! Per-user Task Scheduler registration shared by settings and Setup.
use std::{path::Path, ptr::null_mut};
use windows::Win32::System::{Com::*, TaskScheduler::*, Variant::VARIANT};
use windows_core::{BSTR, Interface, PWSTR};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::ConvertSidToStringSidW, *},
    System::{Registry::*, Threading::*},
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const SOURCE: &str = "LiteTray.Logon.v1";
const ARGUMENTS: &str = "--background";

pub enum Change {
    Set(bool),
    Upgrade,
    Uninstall,
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    apply(Change::Set(enabled))
}

pub fn apply(change: Change) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    with_scheduler(|scheduler| scheduler.update(change, &exe))
}

fn current_sid() -> Result<String, String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // TokenUser writes an aligned TOKEN_USER followed by its variable-length SID.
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

fn with_scheduler(
    action: impl FnOnce(&mut Scheduler) -> windows_core::Result<()>,
) -> Result<(), String> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let sid = current_sid()?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let _apartment = Apartment;
        Scheduler::connect(sid)
            .and_then(|mut scheduler| action(&mut scheduler))
            .map_err(|e| format!("无法更新登录计划任务：{e}"))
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
            let name = BSTR::from(format!("LiteTray-{sid}"));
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
                    "同名计划任务由其他程序创建",
                ));
            }
            Ok(Some(task))
        }
    }

    fn register(&self, exe: &Path, replace: bool, enabled: bool) -> windows_core::Result<()> {
        unsafe {
            let task = self.service.NewTask(0)?;
            task.RegistrationInfo()?.SetSource(&SOURCE.into())?;
            let sid = BSTR::from(self.sid.as_str());
            let principal = task.Principal()?;
            principal.SetUserId(&sid)?;
            principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
            principal.SetRunLevel(TASK_RUNLEVEL_LUA)?;
            let trigger: ILogonTrigger = task.Triggers()?.Create(TASK_TRIGGER_LOGON)?.cast()?;
            trigger.SetUserId(&sid)?;
            let settings = task.Settings()?;
            settings.SetEnabled(enabled.into())?;
            settings.SetDisallowStartIfOnBatteries(false.into())?;
            settings.SetStopIfGoingOnBatteries(false.into())?;
            settings.SetExecutionTimeLimit(&"PT0S".into())?;
            settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;
            let action: IExecAction = task.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
            action.SetPath(&BSTR::from(exe.to_string_lossy().as_ref()))?;
            action.SetArguments(&ARGUMENTS.into())?;
            let empty = VARIANT::default();
            self.folder.RegisterTaskDefinition(
                &self.name,
                &task,
                if replace { TASK_UPDATE } else { TASK_CREATE }.0,
                &VARIANT::from(self.sid.as_str()),
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )?;
            Ok(())
        }
    }

    fn update(&self, change: Change, exe: &Path) -> windows_core::Result<()> {
        let legacy = legacy_entry()?;
        let task = self.existing()?;
        match change {
            Change::Upgrade if task.is_none() && legacy.is_none() => return Ok(()),
            Change::Set(true) | Change::Upgrade => {
                if let Some(task) = &task {
                    let (path, args) = task_command(task)?;
                    let enabled = unsafe { task.Enabled()? }.as_bool();
                    let desired = enabled || matches!(change, Change::Set(true));
                    if Path::new(&path) != exe || args != ARGUMENTS || desired != enabled {
                        self.register(exe, true, desired)?;
                    }
                } else {
                    self.register(exe, false, true)?;
                }
                // Keep the old Run value until Task Scheduler confirms success.
                if legacy.is_some()
                    && let Err(error) = delete_legacy()
                {
                    if task.is_none() {
                        unsafe { self.folder.DeleteTask(&self.name, 0)? };
                    }
                    return Err(error);
                }
                return Ok(());
            }
            Change::Set(false) => {
                if legacy.is_some() {
                    delete_legacy()?;
                }
            }
            Change::Uninstall => {
                let run_path = legacy
                    .as_deref()
                    .and_then(|value| value.strip_prefix('"')?.split_once('"'));
                if run_path.is_some_and(|(path, _)| same_install(exe, Path::new(path))) {
                    delete_legacy()?;
                }
                if let Some(task) = &task
                    && !same_install(exe, Path::new(&task_command(task)?.0))
                {
                    return Ok(());
                }
            }
        }
        if task.is_some() {
            unsafe { self.folder.DeleteTask(&self.name, 0)? };
        }
        Ok(())
    }
}

// Setup stores each build in <app>\versions\<build>\ChronoTray.exe. Paths
// may differ in case and an older build can already have been removed.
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

fn legacy_entry() -> windows_core::Result<Option<String>> {
    let mut buffer = vec![0u16; 32768];
    let mut size = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            super::wide(RUN).as_ptr(),
            super::wide("LiteTray").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        ERROR_SUCCESS if size <= 2 => Ok(None),
        ERROR_SUCCESS => Ok(Some(String::from_utf16_lossy(
            &buffer[..size as usize / 2 - 1],
        ))),
        _ => Err(windows_core::HRESULT::from_win32(status).into()),
    }
}

fn delete_legacy() -> windows_core::Result<()> {
    let status = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            super::wide(RUN).as_ptr(),
            super::wide("LiteTray").as_ptr(),
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_SUCCESS => Ok(()),
        _ => Err(windows_core::HRESULT::from_win32(status).into()),
    }
}

#[cfg(test)]
#[path = "startup_checks.rs"]
mod tests;
