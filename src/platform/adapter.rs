//! Synchronous inspection session. The owner holds every OS resource until
//! after the callback roundtrip; the returned snapshot contains no COM pointer.
use litetray_adapter_protocol::{
    HostLayout, InspectRequest, InspectResponse, MAX_REQUEST, MAX_RESPONSE, RECEIVER_CLASS,
    REQUEST_TAG, RESPONSE_TAG, VERSION,
};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::COPYDATASTRUCT, LibraryLoader::*, Threading::GetCurrentProcessId},
    UI::WindowsAndMessaging::*,
};
thread_local! {
    static REPLY:RefCell<Option<Result<InspectResponse, String>>>=const{RefCell::new(None)};
    static EXPECTED:std::cell::Cell<Option<(u64,u32,u32)>>=const{std::cell::Cell::new(None)};
}
struct Session {
    window: HWND,
    library: super::dll::Library,
    hook: HHOOK,
}
/// Exercise XAML controls in this process and a child of this same executable.
/// No taskbar discovery or hook installation is involved.
pub fn self_test_clock() -> Result<serde_json::Value, String> {
    isolated_check(c"LiteTraySelfTestClock", true)
}
/// Separate CLI process: the private host must own the first XAML lifetime.
pub fn self_test_shell_source() -> Result<serde_json::Value, String> {
    isolated_check(c"LiteTraySelfTestShellSource", false)
}
fn isolated_check(
    export: &std::ffi::CStr,
    include_recovery: bool,
) -> Result<serde_json::Value, String> {
    unsafe {
        let session = Session {
            window: null_mut(),
            hook: null_mut(),
            library: super::dll::load(super::dll::Kind::Taskbar)?,
        };
        let function = GetProcAddress(session.library.handle(), export.as_ptr().cast())
            .ok_or("适配 DLL 缺少隔离检查接口")?;
        let check: unsafe extern "system" fn(*mut u8, usize) -> i32 = std::mem::transmute(function);
        let mut output = vec![0u8; 16384];
        let status = check(output.as_mut_ptr(), output.len());
        let length = output.iter().position(|b| *b == 0).ok_or("检查响应过长")?;
        let mut value: serde_json::Value =
            serde_json::from_slice(&output[..length]).map_err(|_| "检查响应无效")?;
        if status != 0 {
            return Err(format!("隔离 XAML 检查失败：{value}"));
        }
        if include_recovery {
            // Keep this DLL reference across both suites. Each owns a separate
            // STA lifetime; recovery itself keeps its runtime between sessions.
            let host_checks = std::thread::spawn(super::clock_preview::self_test)
                .join()
                .map_err(|_| "预览恢复检查线程失败")??;
            value["checks"]
                .as_array_mut()
                .ok_or("检查列表无效")?
                .extend(host_checks.into_iter().map(serde_json::Value::from));
        }
        Ok(value)
    }
}
/// Internal test participant. Sends a bounded clock update from its own HWND,
/// then waits for the test to terminate it to exercise actual process loss.
pub fn self_test_clock_owner() -> Result<(), String> {
    use litetray_adapter_protocol::clock::{COMMAND_TAG, Change, Command, Owner, Text};
    use std::io::{BufRead, Write};
    // If the parent fails before cleanup, the helper still has a finite life.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(20));
        std::process::exit(2);
    });
    unsafe {
        let window = CreateWindowExW(
            0,
            super::wide("STATIC").as_ptr(),
            super::wide("LiteTray isolated child receiver").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if window.is_null() {
            return Err("创建隔离子进程窗口失败".into());
        }
        struct Receiver(HWND);
        impl Drop for Receiver {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        let receiver = Receiver(window);
        let mut out = std::io::stdout().lock();
        writeln!(
            out,
            "{}",
            serde_json::json!({"process_id":GetCurrentProcessId(),"receiver":window as u64})
        )
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            endpoint: u64,
            nonce: u64,
        }
        let mut line = String::new();
        std::io::Read::take(std::io::stdin().lock(), 1025)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if line.len() > 1024 {
            return Err("隔离测试输入过长".into());
        }
        let input: Input = serde_json::from_str(&line).map_err(|_| "隔离测试输入无效")?;
        if input.endpoint == 0 || input.nonce == 0 {
            return Err("隔离测试身份无效".into());
        }
        // This helper can address only another copy of this executable's
        // clock-test endpoint; never a shell/taskbar window.
        let mut class = [0u16; 256];
        let count = GetClassNameW(
            input.endpoint as HWND,
            class.as_mut_ptr(),
            class.len() as i32,
        );
        let mut target_pid = 0;
        GetWindowThreadProcessId(input.endpoint as HWND, &mut target_pid);
        if !String::from_utf16_lossy(&class[..count.max(0) as usize])
            .starts_with("LiteTray.ClockWatchdog.v1.")
            || target_pid == 0
            || target_pid == GetCurrentProcessId()
        {
            return Err("隔离测试目标不是另一 LiteTray 进程的时钟端点".into());
        }
        use windows_sys::Win32::System::Threading::*;
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, target_pid);
        if process.is_null() {
            return Err("无法验证隔离测试目标".into());
        }
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        let queried = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) != 0;
        CloseHandle(process);
        if !queried
            || !String::from_utf16_lossy(&path[..length as usize]).eq_ignore_ascii_case(
                &std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy(),
            )
        {
            return Err("隔离测试目标程序不匹配".into());
        }
        let command = Command {
            version: VERSION,
            owner: Owner {
                nonce: input.nonce,
                process_id: GetCurrentProcessId(),
                receiver: receiver.0 as u64,
            },
            sequence: 1,
            change: Change::Tick {
                text: Text {
                    top: "Child process tick".into(),
                    bottom: "跨进程天气 25°C".into(),
                    tooltip: None,
                },
            },
        };
        let bytes = serde_json::to_vec(&command).map_err(|e| e.to_string())?;
        let copy = COPYDATASTRUCT {
            dwData: COMMAND_TAG,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let mut accepted = 0;
        let sent = SendMessageTimeoutW(
            input.endpoint as HWND,
            WM_COPYDATA,
            receiver.0 as usize,
            &copy as *const _ as isize,
            SMTO_ABORTIFHUNG,
            2000,
            &mut accepted,
        );
        writeln!(
            out,
            "{}",
            serde_json::json!({"accepted":sent!=0 && accepted==1})
        )
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())?;
        drop(out);
        // The parent owns stdin and intentionally kills this child after the
        // acknowledgment. EOF is a clean fallback if the parent disappears.
        line.clear();
        std::io::Read::take(std::io::stdin().lock(), 1025)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        EXPECTED.with(|e| e.set(None));
        unsafe {
            if !self.hook.is_null() {
                UnhookWindowsHookEx(self.hook);
            }
            if !self.window.is_null() {
                DestroyWindow(self.window);
            }
        }
    }
}

pub fn inspect() -> Result<InspectResponse, String> {
    let system = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .ok_or("SystemRoot 不可用")?;
    let prepared = super::adaptive::prepare(&system, true, false, false).map_err(|f| f.error)?;
    inspect_with_layout(prepared.layout, prepared.evidence)
}
fn inspect_with_layout(
    layout: HostLayout,
    adaptive: Option<litetray_adapter_protocol::adaptive::Reference>,
) -> Result<InspectResponse, String> {
    unsafe {
        layout.validate()?;
        let library = super::dll::load(super::dll::Kind::Taskbar)?;
        let diagnostics = super::diagnostics::collect();
        let taskbar = diagnostics.primary_taskbar()?;
        let class = super::wide(RECEIVER_CLASS);
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(receive),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err("无法注册适配接收窗口".into());
        }
        let mut session = Session {
            window: CreateWindowExW(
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
            ),
            library,
            hook: null_mut(),
        };
        if session.window.is_null() {
            return Err("无法创建适配接收窗口".into());
        }
        let function = GetProcAddress(
            session.library.handle(),
            c"LiteTrayCallWndProc".as_ptr().cast(),
        )
        .ok_or("适配 DLL 版本不匹配")?;
        let hook: unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT =
            std::mem::transmute(function);
        session.hook = SetWindowsHookExW(
            WH_CALLWNDPROC,
            Some(hook),
            session.library.handle(),
            taskbar.thread_id,
        );
        if session.hook.is_null() {
            return Err(format!(
                "任务栏线程接入失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos() as u64;
        let request = InspectRequest {
            version: VERSION,
            nonce,
            receiver: session.window as u64,
            host_pid: GetCurrentProcessId(),
            layout,
            adaptive,
        };
        let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_REQUEST {
            return Err("任务栏请求过大".into());
        }
        REPLY.with(|r| *r.borrow_mut() = None);
        EXPECTED.with(|e| e.set(Some((nonce, taskbar.process_id, taskbar.thread_id))));
        let message = COPYDATASTRUCT {
            dwData: REQUEST_TAG,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let response = send_inspection(taskbar.hwnd as HWND, session.window, &message, 5000)?;
        drop(session);
        Ok(response)
    }
}
unsafe fn dispatch_inspection_replies(receiver: HWND) {
    unsafe {
        let mut pending = std::mem::zeroed();
        PeekMessageW(
            &mut pending,
            receiver,
            0,
            0,
            PM_NOREMOVE | PM_QS_SENDMESSAGE,
        );
    }
}

unsafe fn send_inspection(
    taskbar: HWND,
    receiver: HWND,
    message: &COPYDATASTRUCT,
    timeout_millis: u32,
) -> Result<InspectResponse, String> {
    unsafe {
        let started = std::time::Instant::now();
        let timeout = std::time::Duration::from_millis(u64::from(timeout_millis));
        // A cold symbol probe can leave this thread without a message check
        // for over five seconds. Poll before sending so the adapter's
        // SMTO_ABORTIFHUNG reply can reach us during the synchronous call.
        dispatch_inspection_replies(receiver);
        let mut result = 0;
        let sent = SendMessageTimeoutW(
            taskbar,
            WM_COPYDATA,
            receiver as usize,
            message as *const _ as isize,
            SMTO_ABORTIFHUNG,
            timeout_millis,
            &mut result,
        );
        if sent == 0 {
            return Err("任务栏检查超时或访问受限，未启用接管".into());
        }

        // ReplyMessage can release the original send before the hook finishes
        // collecting its snapshot. Keep the session alive and dispatch sent
        // messages until a validated response arrives within the same budget.
        loop {
            let response = REPLY.with(|reply| {
                let mut stored = reply.borrow_mut();
                if matches!(stored.as_ref(), Some(Ok(_))) {
                    stored.take()
                } else {
                    None
                }
            });
            if let Some(response) = response {
                return response;
            }
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            let waited = MsgWaitForMultipleObjectsEx(
                0,
                null(),
                remaining.as_millis().max(1) as u32,
                QS_SENDMESSAGE,
                MWMO_INPUTAVAILABLE,
            );
            if waited == WAIT_FAILED {
                return Err(format!(
                    "等待任务栏兼容响应失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            dispatch_inspection_replies(receiver);
        }
        REPLY
            .with(|reply| reply.borrow_mut().take())
            .ok_or("任务栏未返回兼容响应，未启用接管")?
    }
}
unsafe extern "system" fn receive(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_COPYDATA && l != 0 {
            let Some((nonce, expected_pid, expected_tid)) = EXPECTED.with(|e| e.get()) else {
                return 0;
            };
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(w as HWND, &mut pid);
            if pid != expected_pid || tid != expected_tid {
                return 0;
            }
            let message = &*(l as *const COPYDATASTRUCT);
            if message.dwData != RESPONSE_TAG {
                return 0;
            }
            let response = if message.cbData == 0
                || message.cbData as usize > MAX_RESPONSE
                || message.lpData.is_null()
            {
                Err(format!(
                    "任务栏响应尺寸或数据无效（{} 字节，上限 {} 字节）",
                    message.cbData, MAX_RESPONSE
                ))
            } else {
                let bytes = std::slice::from_raw_parts(
                    message.lpData.cast::<u8>(),
                    message.cbData as usize,
                );
                InspectResponse::decode(bytes, nonce, pid, tid)
            };
            let accepted = response.is_ok();
            REPLY.with(|reply| {
                let mut stored = reply.borrow_mut();
                // Duplicate hooks or rejected late messages must not replace
                // the first response that passed every session check.
                if !matches!(stored.as_ref(), Some(Ok(_))) {
                    *stored = Some(response);
                }
            });
            return isize::from(accepted);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;

    const NONCE: u64 = 42;

    struct Receiver(HWND);
    impl Receiver {
        fn new() -> Self {
            unsafe {
                let class = super::super::wide("LiteTray.InspectReceiver.Test.v1");
                let instance = GetModuleHandleW(null());
                let definition = WNDCLASSW {
                    lpfnWndProc: Some(receive),
                    hInstance: instance,
                    lpszClassName: class.as_ptr(),
                    ..std::mem::zeroed()
                };
                assert!(
                    RegisterClassW(&definition) != 0
                        || GetLastError() == ERROR_CLASS_ALREADY_EXISTS
                );
                let window = CreateWindowExW(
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
                assert!(!window.is_null());
                let mut process_id = 0;
                let thread_id = GetWindowThreadProcessId(window, &mut process_id);
                REPLY.with(|reply| *reply.borrow_mut() = None);
                EXPECTED.with(|expected| expected.set(Some((NONCE, process_id, thread_id))));
                Self(window)
            }
        }

        fn response(&self) -> InspectResponse {
            let mut process_id = 0;
            let thread_id = unsafe { GetWindowThreadProcessId(self.0, &mut process_id) };
            InspectResponse {
                version: VERSION,
                nonce: NONCE,
                process_id,
                thread_id,
                changes_applied: false,
                taskbars: Vec::new(),
                error: None,
                tray_input: None,
            }
        }

        fn send(&self, response: &InspectResponse) -> LRESULT {
            self.send_bytes(&serde_json::to_vec(response).unwrap())
        }

        fn send_bytes(&self, bytes: &[u8]) -> LRESULT {
            let message = COPYDATASTRUCT {
                dwData: RESPONSE_TAG,
                cbData: bytes.len() as u32,
                lpData: bytes.as_ptr() as *mut _,
            };
            unsafe {
                SendMessageW(
                    self.0,
                    WM_COPYDATA,
                    self.0 as usize,
                    &message as *const _ as isize,
                )
            }
        }
    }
    impl Drop for Receiver {
        fn drop(&mut self) {
            EXPECTED.with(|expected| expected.set(None));
            REPLY.with(|reply| *reply.borrow_mut() = None);
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn native_receiver_retains_first_valid_response_after_stale_and_duplicate_messages() {
        let receiver = Receiver::new();
        let valid = receiver.response();
        assert_eq!(receiver.send(&valid), 1);

        let mut stale = valid.clone();
        stale.nonce += 1;
        assert_eq!(receiver.send(&stale), 0);
        assert_eq!(receiver.send_bytes(&vec![b' '; MAX_RESPONSE + 1]), 0);

        let mut duplicate = valid;
        duplicate.error = Some("later snapshot".into());
        assert_eq!(receiver.send(&duplicate), 1);
        let retained = REPLY
            .with(|reply| reply.borrow_mut().take())
            .unwrap()
            .unwrap();
        assert_eq!(retained.nonce, NONCE);
        assert!(retained.error.is_none());
    }

    #[test]
    fn native_receiver_accepts_valid_response_after_recording_rejected_nonce() {
        let receiver = Receiver::new();
        let valid = receiver.response();
        let mut stale = valid.clone();
        stale.nonce += 1;
        assert_eq!(receiver.send(&stale), 0);
        REPLY.with(|reply| {
            assert!(reply.borrow().as_ref().unwrap().is_err());
        });

        assert_eq!(receiver.send(&valid), 1);
        let retained = REPLY
            .with(|reply| reply.borrow_mut().take())
            .unwrap()
            .unwrap();
        assert_eq!(retained.nonce, NONCE);
        assert!(retained.error.is_none());
    }

    thread_local! {
        static SENT: RefCell<Vec<(isize, usize)>> = const { RefCell::new(Vec::new()) };
    }

    #[derive(Clone, Copy)]
    enum SnapshotSequence {
        Valid,
        StaleThenValid,
        Missing,
        StaleOnly,
        AfterSlowPreparation,
    }

    unsafe extern "system" fn reply_to_inspection(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            if code == HC_ACTION as i32 && lparam != 0 {
                let call = &*(lparam as *const CWPSTRUCT);
                if call.message == WM_COPYDATA && call.lParam != 0 {
                    let request = &*(call.lParam as *const COPYDATASTRUCT);
                    if request.dwData == REQUEST_TAG && request.cbData == 1 {
                        let sequence = *request.lpData.cast::<u8>();
                        let sender = call.wParam as HWND;
                        let taskbar = call.hwnd;
                        if sequence != SnapshotSequence::AfterSlowPreparation as u8 {
                            ReplyMessage(1);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        let mut response = InspectResponse {
                            version: VERSION,
                            nonce: NONCE,
                            process_id: GetCurrentProcessId(),
                            thread_id: GetCurrentThreadId(),
                            changes_applied: false,
                            taskbars: Vec::new(),
                            error: None,
                            tray_input: None,
                        };
                        let nonces: &[u64] = match sequence {
                            0 | 4 => &[NONCE],
                            1 => &[NONCE + 1, NONCE],
                            2 => &[],
                            3 => &[NONCE + 1],
                            _ => unreachable!(),
                        };
                        for nonce in nonces {
                            response.nonce = *nonce;
                            let bytes = serde_json::to_vec(&response).unwrap();
                            let message = COPYDATASTRUCT {
                                dwData: RESPONSE_TAG,
                                cbData: bytes.len() as u32,
                                lpData: bytes.as_ptr() as *mut _,
                            };
                            let mut accepted = 0;
                            let sent = SendMessageTimeoutW(
                                sender,
                                WM_COPYDATA,
                                taskbar as usize,
                                &message as *const _ as isize,
                                SMTO_ABORTIFHUNG,
                                1000,
                                &mut accepted,
                            );
                            SENT.with(|results| results.borrow_mut().push((sent, accepted)));
                        }
                        PostQuitMessage(0);
                    }
                }
            }
            CallNextHookEx(null_mut(), code, wparam, lparam)
        }
    }

    fn inspection_roundtrip(
        sequence: SnapshotSequence,
    ) -> (Result<InspectResponse, String>, Vec<(isize, usize)>) {
        let receiver = Receiver::new();
        if matches!(sequence, SnapshotSequence::AfterSlowPreparation) {
            // Simulate a cold symbol probe exceeding the Windows hung-thread
            // threshold before the receiver asks for a synchronous snapshot.
            std::thread::sleep(std::time::Duration::from_secs(6));
        }
        let (ready, endpoint) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || unsafe {
            let instance = GetModuleHandleW(null());
            let window = CreateWindowExW(
                0,
                super::super::wide("STATIC").as_ptr(),
                null(),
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
            assert!(!window.is_null());
            let thread_id = GetCurrentThreadId();
            let hook = SetWindowsHookExW(
                WH_CALLWNDPROC,
                Some(reply_to_inspection),
                null_mut(),
                thread_id,
            );
            assert!(!hook.is_null());
            ready.send((window as usize, thread_id)).unwrap();
            let mut message = std::mem::zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            UnhookWindowsHookEx(hook);
            DestroyWindow(window);
            SENT.with(|results| results.borrow_mut().drain(..).collect::<Vec<_>>())
        });
        let (taskbar, thread_id) = endpoint.recv().unwrap();
        EXPECTED.with(|expected| {
            expected.set(Some((NONCE, unsafe { GetCurrentProcessId() }, thread_id)))
        });
        let behavior = sequence as u8;
        let message = COPYDATASTRUCT {
            dwData: REQUEST_TAG,
            cbData: 1,
            lpData: &behavior as *const _ as *mut _,
        };
        let started = std::time::Instant::now();
        let response = unsafe { send_inspection(taskbar as HWND, receiver.0, &message, 200) };
        let elapsed = started.elapsed();
        drop(receiver);
        let sent = worker.join().unwrap();
        assert!(elapsed < std::time::Duration::from_secs(2));
        if let Ok(response) = &response {
            assert_eq!(response.nonce, NONCE);
            assert_eq!(response.thread_id, thread_id);
        }
        (response, sent)
    }

    #[test]
    fn inspection_accepts_synchronous_response_after_slow_preparation() {
        let (response, sent) = inspection_roundtrip(SnapshotSequence::AfterSlowPreparation);
        response.unwrap();
        assert_eq!(sent, vec![(1, 1)]);
    }

    #[test]
    fn inspection_waits_for_snapshot_after_hook_replies_early() {
        let (response, sent) = inspection_roundtrip(SnapshotSequence::Valid);
        response.unwrap();
        assert_eq!(sent, vec![(1, 1)]);
    }

    #[test]
    fn inspection_waits_for_valid_snapshot_after_early_reply_and_stale_response() {
        let (response, sent) = inspection_roundtrip(SnapshotSequence::StaleThenValid);
        response.unwrap();
        assert_eq!(sent, vec![(1, 0), (1, 1)]);
    }

    #[test]
    fn inspection_times_out_when_early_reply_has_no_snapshot() {
        let (response, sent) = inspection_roundtrip(SnapshotSequence::Missing);
        assert_eq!(response.unwrap_err(), "任务栏未返回兼容响应，未启用接管");
        assert!(sent.is_empty());
    }

    #[test]
    fn inspection_preserves_rejection_when_no_valid_snapshot_arrives() {
        let (response, sent) = inspection_roundtrip(SnapshotSequence::StaleOnly);
        assert_eq!(response.unwrap_err(), "任务栏响应会话或操作类型不匹配");
        assert_eq!(sent, vec![(1, 0)]);
    }
}
