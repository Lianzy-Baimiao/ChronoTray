//! Host-side client for Windows 10 classic taskbar clock width reservation.
//! Uses the existing content-named `litetray_taskbar_adapter.dll` to ask
//! Explorer's taskbar thread to hook `ClockButton::CalculateMinimumSize` and
//! reserve our desired width for primary `TrayClockWClass` and secondary
//! `ClockButton` clocks. If connection fails or Explorer restarts, the overlay
//! still runs cleanly inside Explorer's default clock rectangle.
use crate::platform::{adapter, dll, wide};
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

pub struct Reservation {
    receiver: HWND,
    endpoint: HWND,
    process: HANDLE,
    owner: Owner,
    sequence: u64,
    last_heartbeat: Instant,
    targets: BTreeMap<u64, u32>,
    state: Rc<ReceiverState>,
}

impl Reservation {
    pub fn connect(targets: Vec<Target>) -> Result<Self, String> {
        if targets.is_empty() {
            return Err("没有可预留宽度的经典任务栏时钟".into());
        }
        unsafe {
            let first = &targets[0];
            let taskbar = first.taskbar as HWND;
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(taskbar, &mut pid);
            if pid == 0 || tid == 0 {
                return Err("无法确定经典任务栏线程".into());
            }
            for target in &targets[1..] {
                let mut tpid = 0;
                let ttid = GetWindowThreadProcessId(target.taskbar as HWND, &mut tpid);
                if tpid != pid || ttid != tid {
                    return Err("经典任务栏窗口不属于同一线程".into());
                }
            }
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos() as u64;
            let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if process.is_null() {
                return Err("无法监视经典任务栏进程".into());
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

            let owner = Owner {
                nonce: nonce.max(1),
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
            // Own both handles before any fallible validation or communication.
            let mut reservation = Self {
                receiver,
                endpoint: null_mut(),
                process,
                owner,
                sequence: 0,
                last_heartbeat: Instant::now(),
                targets: BTreeMap::new(),
                state: Rc::clone(&state),
            };
            state.request.validate()?;
            let bytes = serde_json::to_vec(&state.request).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_REQUEST {
                return Err("经典任务栏准备请求过大".into());
            }
            SetWindowLongPtrW(receiver, GWLP_USERDATA, Rc::as_ptr(&state) as isize);

            let library = dll::load()?;
            let Some(entry) =
                GetProcAddress(library.handle(), c"LiteTrayCallWndProc".as_ptr().cast())
            else {
                return Err("DLL 缺少任务栏入口".into());
            };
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
                let err = format!(
                    "经典任务栏线程接入失败：{}",
                    std::io::Error::last_os_error()
                );
                return Err(err);
            }
            let _hook = HookGuard {
                hook,
                _module: library,
            };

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
            if sent.is_ok() {
                let _ =
                    adapter::wait_for_reply(receiver, deadline, || state.reply.borrow().is_some());
            }
            drop(_hook);

            let reply = state.reply.borrow_mut().take().ok_or_else(|| {
                format!(
                    "经典任务栏未返回宽度预留响应：{}",
                    sent.err().unwrap_or("超时")
                )
            })?;
            reply.validate(&state.request)?;
            reservation.endpoint = reply.endpoint as HWND;
            for target in targets {
                if reply.attached.contains(&target.clock) {
                    reservation.targets.insert(target.clock, target.width);
                }
            }
            Ok(reservation)
        }
    }

    pub fn matches_clocks(&self, clocks: &[u64], mirror: bool) -> bool {
        if self
            .state
            .request
            .targets
            .iter()
            .any(|target| target.mirror != (mirror && target.secondary))
        {
            return false;
        }
        if self.targets.len() != clocks.len() {
            return false;
        }
        if !self.alive() {
            return false;
        }
        clocks.iter().all(|c| self.targets.contains_key(c))
    }

    pub fn alive(&self) -> bool {
        unsafe {
            WaitForSingleObject(self.process, 0) == WAIT_TIMEOUT && IsWindow(self.endpoint) != 0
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
            self.last_heartbeat = Instant::now();
            return Ok(true);
        }
        if self.last_heartbeat.elapsed() >= Duration::from_millis(HEARTBEAT_MILLIS) {
            self.send_action(Action::Heartbeat)?;
            self.last_heartbeat = Instant::now();
        }
        Ok(false)
    }

    fn send_action(&mut self, action: Action) -> Result<(), String> {
        if !self.alive() {
            return Err("经典任务栏宽度预留端点已失效".into());
        }
        self.sequence += 1;
        let command = Command {
            version: VERSION,
            owner: self.owner.clone(),
            sequence: self.sequence,
            action,
        };
        command.validate()?;
        let bytes = serde_json::to_vec(&command).map_err(|e| e.to_string())?;
        unsafe {
            send_copy(
                self.endpoint,
                self.receiver,
                CLASSIC_COMMAND_TAG,
                &bytes,
                500,
            )
        }
        .map_err(|e| format!("发送经典任务栏命令失败：{e}"))
    }

    pub fn stop(&mut self) {
        if !self.endpoint.is_null() && self.alive() {
            let _ = self.send_action(Action::Stop);
        }
        self.endpoint = null_mut();
        self.targets.clear();
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.stop();
        unsafe {
            if !self.receiver.is_null() {
                SetWindowLongPtrW(self.receiver, GWLP_USERDATA, 0);
                DestroyWindow(self.receiver);
                self.receiver = null_mut();
            }
            if !self.process.is_null() {
                CloseHandle(self.process);
                self.process = null_mut();
            }
        }
    }
}

unsafe fn send_copy(
    target: HWND,
    sender: HWND,
    tag: usize,
    bytes: &[u8],
    timeout_ms: u32,
) -> Result<(), &'static str> {
    let copy = COPYDATASTRUCT {
        dwData: tag,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    let mut accepted = 0;
    let sent = unsafe {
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
        Err("任务栏未响应")
    } else if tag == CLASSIC_COMMAND_TAG && accepted != 1 {
        Err("任务栏拒绝了命令")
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
                {
                    let mut pid = 0;
                    let tid = GetWindowThreadProcessId(w as HWND, &mut pid);
                    if pid == state.pid && tid == state.tid {
                        let bytes = std::slice::from_raw_parts(
                            copy.lpData.cast::<u8>(),
                            copy.cbData as usize,
                        );
                        if let Ok(reply) = serde_json::from_slice::<Reply>(bytes)
                            && reply.owner == state.request.owner
                        {
                            *state.reply.borrow_mut() = Some(reply);
                            return 1;
                        }
                    }
                }
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
