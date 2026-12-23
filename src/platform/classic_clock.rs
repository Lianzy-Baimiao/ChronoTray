//! Host-side client for Windows 10 classic taskbar clock width reservation.
//! Uses the existing content-named `litetray_taskbar_adapter.dll` to ask
//! Explorer's taskbar thread to hook `ClockButton::CalculateMinimumSize` and
//! reserve our desired width for primary `TrayClockWClass` and secondary
//! `ClockButton` clocks. If connection fails or Explorer restarts, the overlay
//! still runs cleanly inside Explorer's default clock rectangle.
use crate::{
    config,
    platform::{adapter, dll, wide},
    taskbar_safety,
};
use litetray_adapter_protocol::{
    MAX_REQUEST, VERSION,
    classic::{
        Action, CLASSIC_COMMAND_TAG, CLASSIC_PREPARE_TAG, CLASSIC_RECEIVER_CLASS,
        CLASSIC_REPLY_TAG, Command, Prepare, Reply, Target, Width,
    },
    clock::{HEARTBEAT_MILLIS, Owner},
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ptr::{null, null_mut},
    rc::Rc,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::COPYDATASTRUCT, LibraryLoader::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

struct ReceiverState {
    request: Prepare,
    reply: RefCell<Option<Reply>>,
    pid: u32,
    tid: u32,
}

struct HookGuard {
    hook: HHOOK,
    _module: dll::Library,
}

impl Drop for HookGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.hook.is_null() {
                UnhookWindowsHookEx(self.hook);
            }
        }
    }
}

/// Prepared DLL + armed safety permit produced on a background worker so the
/// UI thread never blocks on DLL hashing, copying, or safety-journal I/O.
pub struct PreparedConnect {
    prepared: dll::Prepared,
    permit: taskbar_safety::Permit,
    pub mirror_icons: bool,
}

pub fn prepare_connect(
    os_build: u32,
    mirror_icons: bool,
    retry: bool,
) -> Result<PreparedConnect, String> {
    let prepared = dll::prepare_current()?;
    let key = taskbar_safety::classic_identity(&prepared.sha256, os_build, mirror_icons)?;
    let journal = taskbar_safety::for_process(config::data_dir().join("taskbar-safety.json"))?;
    let permit = journal.arm(&key, retry)?;
    Ok(PreparedConnect {
        prepared,
        permit,
        mirror_icons,
    })
}

struct SharedLink {
    receiver: usize,
    endpoint: AtomicUsize,
    process: AtomicUsize,
    pid: u32,
    tid: u32,
    owner: Owner,
    sequence: AtomicU64,
    last_heartbeat: Mutex<Instant>,
    send_lock: Mutex<()>,
}

impl SharedLink {
    fn endpoint_hwnd(&self) -> HWND {
        self.endpoint.load(Ordering::Acquire) as HWND
    }

    fn process_handle(&self) -> HANDLE {
        self.process.load(Ordering::Acquire) as HANDLE
    }

    fn process_alive(&self) -> bool {
        let process = self.process_handle();
        !process.is_null() && unsafe { WaitForSingleObject(process, 0) == WAIT_TIMEOUT }
    }

    fn verify_endpoint(&self) -> Result<(), String> {
        verify_endpoint_handles(
            self.process_handle(),
            self.endpoint_hwnd(),
            self.pid,
            self.tid,
        )
    }

    fn send_action_locked(&self, action: Action, timeout_ms: u32) -> Result<(), String> {
        self.verify_endpoint()?;
        let sequence = self
            .sequence
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                current.checked_add(1)
            })
            .map_err(|_| "经典任务栏命令序号耗尽".to_owned())?
            + 1;
        let command = Command {
            version: VERSION,
            owner: self.owner.clone(),
            sequence,
            action,
        };
        command.validate()?;
        let bytes = serde_json::to_vec(&command).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_REQUEST {
            return Err("经典任务栏命令内容过大".into());
        }
        unsafe {
            send_copy(
                self.endpoint_hwnd(),
                self.receiver as HWND,
                CLASSIC_COMMAND_TAG,
                &bytes,
                timeout_ms,
            )
        }
        .map_err(|e| format!("发送经典任务栏命令失败：{e}"))
    }
}

/// Lightweight heartbeat handle kept outside `STATE` so modal menus or dialogs
/// on the UI thread never let the Explorer watchdog lease expire.
#[derive(Clone)]
pub struct HeartbeatHandle {
    link: Arc<SharedLink>,
}

impl HeartbeatHandle {
    pub fn keep_alive(&self) -> bool {
        let Ok(_guard) = self.link.send_lock.try_lock() else {
            return true;
        };
        if self.link.endpoint_hwnd().is_null() {
            return false;
        }
        if self.link.verify_endpoint().is_err() {
            return false;
        }
        let elapsed = self
            .link
            .last_heartbeat
            .lock()
            .map(|t| t.elapsed())
            .unwrap_or(Duration::ZERO);
        if elapsed < Duration::from_millis(HEARTBEAT_MILLIS) {
            return true;
        }
        if self.link.send_action_locked(Action::Heartbeat, 300).is_ok() {
            if let Ok(mut last) = self.link.last_heartbeat.lock() {
                *last = Instant::now();
            }
            true
        } else {
            false
        }
    }
}

pub struct Reservation {
    link: Arc<SharedLink>,
    targets: BTreeMap<u64, u32>,
    state: Rc<ReceiverState>,
    permit: taskbar_safety::Permit,
}

impl Reservation {
    pub fn connect(targets: Vec<Target>, prepared: PreparedConnect) -> Result<Self, String> {
        if targets.is_empty() {
            return Err("没有可预留宽度的经典任务栏时钟".into());
        }
        let PreparedConnect {
            prepared: prepared_dll,
            permit,
            ..
        } = prepared;
        unsafe {
            let first = &targets[0];
            let taskbar = first.taskbar as HWND;
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(taskbar, &mut pid);
            if pid == 0 || tid == 0 {
                return Err("无法确定经典任务栏线程".into());
            }
            let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if process.is_null() {
                return Err("无法监视经典任务栏进程".into());
            }
            if let Err(err) = verify_targets_live(process, &targets, pid, tid) {
                CloseHandle(process);
                return Err(err);
            }

            let class = wide(CLASSIC_RECEIVER_CLASS);
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(receiver_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                CloseHandle(process);
                return Err("无法注册经典任务栏接收窗口".into());
            }
            let receiver = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            );
            if receiver.is_null() {
                CloseHandle(process);
                return Err("无法创建经典任务栏接收窗口".into());
            }
            ChangeWindowMessageFilterEx(receiver, WM_COPYDATA, MSGFLT_ALLOW, null_mut());

            let owner = Owner {
                nonce: next_nonce(),
                process_id: GetCurrentProcessId(),
                receiver: receiver as u64,
            };
            let request = Prepare {
                version: VERSION,
                owner: owner.clone(),
                targets: targets.clone(),
            };
            let state = Rc::new(ReceiverState {
                request,
                reply: RefCell::new(None),
                pid,
                tid,
            });
            let link = Arc::new(SharedLink {
                receiver: receiver as usize,
                endpoint: AtomicUsize::new(0),
                process: AtomicUsize::new(process as usize),
                pid,
                tid,
                owner,
                sequence: AtomicU64::new(0),
                last_heartbeat: Mutex::new(Instant::now()),
                send_lock: Mutex::new(()),
            });
            // Own both handles before any fallible validation or communication.
            let mut reservation = Self {
                link,
                targets: BTreeMap::new(),
                state: Rc::clone(&state),
                permit,
            };
            state.request.validate()?;
            let bytes = serde_json::to_vec(&state.request).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_REQUEST {
                return Err("经典任务栏准备请求过大".into());
            }
            SetWindowLongPtrW(receiver, GWLP_USERDATA, Rc::as_ptr(&state) as isize);

            let library = prepared_dll.load()?;
            let Some(entry) =
                GetProcAddress(library.handle(), c"LiteTrayCallWndProc".as_ptr().cast())
            else {
                return Err("DLL 缺少任务栏入口".into());
            };
            // Re-verify process and target handles immediately before installing the hook.
            verify_targets_live(process, &targets, pid, tid)?;
            reservation.permit.mark_used();
            let hook = SetWindowsHookExW(
                WH_CALLWNDPROC,
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT,
                >(entry)),
                library.handle(),
                tid,
            );
            if hook.is_null() {
                reservation.permit.fault();
                return Err(format!(
                    "经典任务栏线程接入失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            let _hook = HookGuard {
                hook,
                _module: library,
            };
            if let Err(err) = verify_targets_live(process, &targets, pid, tid) {
                reservation.permit.fault();
                return Err(err);
            }

            const PREPARE_MILLIS: u32 = 3000;
            let deadline = Instant::now() + Duration::from_millis(u64::from(PREPARE_MILLIS));
            adapter::dispatch_replies(receiver);
            let sent = send_copy(
                taskbar,
                receiver,
                CLASSIC_PREPARE_TAG,
                &bytes,
                PREPARE_MILLIS,
            );
            let wait_result = if sent.is_ok() {
                adapter::wait_for_reply(receiver, deadline, || state.reply.borrow().is_some())
            } else {
                Ok(())
            };
            drop(_hook);

            let reply = match state.reply.borrow_mut().take() {
                Some(reply) => reply,
                None => {
                    reservation.permit.fault();
                    let detail = match (sent, wait_result) {
                        (Err(send_err), _) => send_err,
                        (Ok(()), Err(wait_err)) => wait_err,
                        (Ok(()), Ok(())) => "超时".into(),
                    };
                    return Err(format!("经典任务栏未返回宽度预留响应：{detail}"));
                }
            };
            if let Err(err) = reply.validate(&state.request) {
                reservation.permit.fault();
                return Err(err);
            }
            let endpoint = reply.endpoint as HWND;
            if let Err(err) = verify_endpoint_handles(process, endpoint, pid, tid) {
                reservation.permit.fault();
                return Err(err);
            }
            reservation
                .link
                .endpoint
                .store(endpoint as usize, Ordering::Release);
            for target in targets {
                if reply.attached.contains(&target.clock) {
                    reservation.targets.insert(target.clock, target.width);
                }
            }
            reservation.permit.healthy();
            Ok(reservation)
        }
    }

    pub fn heartbeat_handle(&self) -> HeartbeatHandle {
        HeartbeatHandle {
            link: Arc::clone(&self.link),
        }
    }

    pub fn matches_clocks(&self, clocks: &[(u64, bool)]) -> bool {
        if self.targets.len() != clocks.len() {
            return false;
        }
        if !self.alive() {
            return false;
        }
        clocks.iter().all(|&(clock, want_mirror)| {
            self.targets.contains_key(&clock)
                && self
                    .state
                    .request
                    .targets
                    .iter()
                    .any(|target| target.clock == clock && target.mirror == want_mirror)
        })
    }

    pub fn alive(&self) -> bool {
        if self.link.verify_endpoint().is_ok() {
            true
        } else {
            if !self.link.process_alive() {
                self.permit.fault();
            }
            false
        }
    }

    pub fn current_width(&self, clock: u64) -> Option<u32> {
        self.targets.get(&clock).copied()
    }

    pub fn update_widths(&mut self, widths: &[(u64, u32)]) -> Result<bool, String> {
        let mut changed = Vec::new();
        for &(clock, width) in widths {
            if let Some(current) = self.targets.get(&clock)
                && *current != width
            {
                changed.push(Width { clock, width });
            }
        }
        if !changed.is_empty() {
            self.send_action(Action::SetWidths {
                widths: changed.clone(),
            })?;
            for item in changed {
                if let Some(slot) = self.targets.get_mut(&item.clock) {
                    *slot = item.width;
                }
            }
            if let Ok(mut last) = self.link.last_heartbeat.lock() {
                *last = Instant::now();
            }
            return Ok(true);
        }
        let due = self
            .link
            .last_heartbeat
            .lock()
            .map(|t| t.elapsed() >= Duration::from_millis(HEARTBEAT_MILLIS))
            .unwrap_or(true);
        if due {
            self.send_action(Action::Heartbeat)?;
            if let Ok(mut last) = self.link.last_heartbeat.lock() {
                *last = Instant::now();
            }
        }
        Ok(false)
    }

    fn send_action(&mut self, action: Action) -> Result<(), String> {
        let _guard = self
            .link
            .send_lock
            .lock()
            .map_err(|_| "经典任务栏通信锁失效".to_owned())?;
        let result = self.link.send_action_locked(action, 500);
        if result.is_err() && !self.link.process_alive() {
            self.permit.fault();
        }
        result
    }

    pub fn stop(&mut self) {
        let _guard = self.link.send_lock.lock();
        let endpoint = self.link.endpoint_hwnd();
        if !endpoint.is_null() {
            let sent = if self.link.verify_endpoint().is_ok() {
                self.link.send_action_locked(Action::Stop, 500).is_ok()
            } else {
                false
            };
            self.link.endpoint.store(0, Ordering::Release);
            if sent || self.link.process_alive() {
                self.permit.restored();
            } else {
                self.permit.fault();
            }
        }
        self.targets.clear();
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.stop();
        unsafe {
            let receiver = self.link.receiver as HWND;
            if !receiver.is_null() {
                SetWindowLongPtrW(receiver, GWLP_USERDATA, 0);
                DestroyWindow(receiver);
            }
            let process = self.link.process.swap(0, Ordering::AcqRel) as HANDLE;
            if !process.is_null() {
                CloseHandle(process);
            }
        }
    }
}

fn next_nonce() -> u64 {
    static SEED: OnceLock<u64> = OnceLock::new();
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seed = *SEED.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9e37_79b9_7f4a_7c15, |d| d.as_nanos() as u64);
        let pid = u64::from(std::process::id());
        let mut x = nanos ^ pid.rotate_left(32) ^ 0xa076_1d64_78bd_642f;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        x
    });
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = seed.wrapping_add(seq.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    if mixed == 0 { 1 } else { mixed }
}

fn valid_watchdog_class(name: &str, tid: u32) -> bool {
    name.starts_with(&format!("LiteTray.ClassicWatchdog.v1.{tid}."))
}

fn expected_taskbar_class(secondary: bool) -> &'static str {
    if secondary {
        "Shell_SecondaryTrayWnd"
    } else {
        "Shell_TrayWnd"
    }
}

fn window_class_name(hwnd: HWND) -> String {
    let mut name = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&name[..n])
}

fn verify_targets_live(
    process: HANDLE,
    targets: &[Target],
    pid: u32,
    tid: u32,
) -> Result<(), String> {
    unsafe {
        if process.is_null() || WaitForSingleObject(process, 0) != WAIT_TIMEOUT {
            return Err("Explorer 已退出，无法连接经典任务栏".into());
        }
        for target in targets {
            let hwnd = target.taskbar as HWND;
            let mut tpid = 0;
            let ttid = GetWindowThreadProcessId(hwnd, &mut tpid);
            if tpid != pid || ttid != tid {
                return Err("经典任务栏窗口不属于同一线程或已重建".into());
            }
            if window_class_name(hwnd) != expected_taskbar_class(target.secondary) {
                return Err("经典任务栏窗口类型不匹配".into());
            }
        }
        Ok(())
    }
}

fn verify_endpoint_handles(
    process: HANDLE,
    endpoint: HWND,
    pid: u32,
    tid: u32,
) -> Result<(), String> {
    unsafe {
        if process.is_null() || WaitForSingleObject(process, 0) != WAIT_TIMEOUT {
            return Err("Explorer 已退出，经典任务栏连接失效".into());
        }
        if endpoint.is_null() {
            return Err("经典任务栏宽度预留端点无效".into());
        }
        let mut epid = 0;
        let etid = GetWindowThreadProcessId(endpoint, &mut epid);
        if epid != pid || etid != tid {
            return Err("经典任务栏会话端点归属不匹配".into());
        }
        if !valid_watchdog_class(&window_class_name(endpoint), tid) {
            return Err("经典任务栏会话窗口类型不匹配".into());
        }
        Ok(())
    }
}

unsafe fn send_copy(
    target: HWND,
    sender: HWND,
    tag: usize,
    bytes: &[u8],
    timeout_ms: u32,
) -> Result<(), String> {
    let copy = COPYDATASTRUCT {
        dwData: tag,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    let mut accepted = 0;
    let sent = unsafe {
        SetLastError(0);
        SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            sender as usize,
            &copy as *const _ as isize,
            SMTO_ABORTIFHUNG,
            timeout_ms,
            &mut accepted,
        )
    };
    if sent == 0 {
        let code = unsafe { GetLastError() };
        match code {
            ERROR_TIMEOUT => Err("任务栏响应超时".into()),
            ERROR_ACCESS_DENIED => Err("任务栏拒绝接收消息（权限隔离）".into()),
            0 => Err("任务栏未响应".into()),
            _ => Err(format!("任务栏未响应（错误 {code}）")),
        }
    } else if tag == CLASSIC_COMMAND_TAG && accepted != 1 {
        Err("任务栏拒绝了命令".into())
    } else {
        Ok(())
    }
}

unsafe extern "system" fn receiver_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_COPYDATA && l != 0 {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const ReceiverState;
            if let Some(state) = ptr.as_ref() {
                let copy = &*(l as *const COPYDATASTRUCT);
                if copy.dwData == CLASSIC_REPLY_TAG
                    && copy.cbData > 0
                    && copy.cbData as usize <= MAX_REQUEST
                    && !copy.lpData.is_null()
                    && w != 0
                    && state
                        .request
                        .targets
                        .iter()
                        .any(|target| target.taskbar == w as u64)
                {
                    let mut pid = 0;
                    let tid = GetWindowThreadProcessId(w as HWND, &mut pid);
                    if pid == state.pid && tid == state.tid {
                        let bytes = std::slice::from_raw_parts(
                            copy.lpData.cast::<u8>(),
                            copy.cbData as usize,
                        );
                        if let Ok(reply) = Reply::decode(bytes)
                            && reply.version == VERSION
                            && reply.owner == state.request.owner
                            && let Ok(mut slot) = state.reply.try_borrow_mut()
                            && slot.is_none()
                        {
                            *slot = Some(reply);
                            return 1;
                        }
                    }
                }
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonces_are_nonzero_and_unique_without_wall_clock_collisions() {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..256 {
            let n = next_nonce();
            assert_ne!(n, 0);
            assert!(seen.insert(n));
        }
    }

    #[test]
    fn watchdog_and_taskbar_class_helpers_match_exact_prefixes() {
        assert!(valid_watchdog_class(
            "LiteTray.ClassicWatchdog.v1.42.99",
            42
        ));
        assert!(!valid_watchdog_class(
            "LiteTray.ClassicWatchdog.v1.43.99",
            42
        ));
        assert!(!valid_watchdog_class("LiteTray.ClockWatchdog.v1.42.99", 42));
        assert_eq!(expected_taskbar_class(false), "Shell_TrayWnd");
        assert_eq!(expected_taskbar_class(true), "Shell_SecondaryTrayWnd");
    }
}
