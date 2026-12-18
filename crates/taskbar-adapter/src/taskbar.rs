//! Experimental taskbar-thread entry. Prepared sessions never change visible
//! content. The DLL stays pinned for Explorer's lifetime so no late timer or
//! routed delegate can call unloaded code, even if the host disappears.
use crate::{
    discovery::View,
    routing::{self, BoundView},
    watchdog::Watchdog,
};
use litetray_adapter_protocol::{VERSION, clock::SessionStatus, taskbar::*};
use std::{cell::RefCell, ptr::null_mut, rc::Rc};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        DataExchange::COPYDATASTRUCT, LibraryLoader::*, SystemInformation::GetTickCount64,
        Threading::*,
    },
    UI::WindowsAndMessaging::*,
};
struct Active {
    watchdog: Watchdog,
}
thread_local! {static ACTIVE:RefCell<Option<Rc<Active>>>=const{RefCell::new(None)};static PREPARING:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
struct Preparing;
fn retain_clocks(plan: &mut litetray_adapter_protocol::routing::Plan) {
    plan.source = None;
    plan.targets.retain(|target| target.clock);
    for target in &mut plan.targets {
        target.models.clear();
        target.visibility.clear();
    }
}
impl Drop for Preparing {
    fn drop(&mut self) {
        PREPARING.with(|v| v.set(false));
    }
}
unsafe fn prepare(request: &Prepare) -> Result<Reply, String> {
    unsafe {
        if PREPARING.with(|v| v.replace(true)) {
            return Err("任务栏准备正在进行".into());
        }
        let _busy = Preparing;
        let previous = ACTIVE.with(|v| v.borrow().clone());
        if previous
            .as_ref()
            .is_some_and(|p| p.watchdog.status() != SessionStatus::Closed)
        {
            return Err("已有任务栏会话，须先停止并确认恢复".into());
        }
        ACTIVE.with(|v| v.borrow_mut().take());
        drop(previous);
        let mut plan = request.plan()?;
        let mut notices = Vec::new();
        let mut routes = request.routes.clone();
        if let Some(source) = &plan.source
            && !routes.iter().any(|r| r.window == source.window)
        {
            routes.push(source.clone());
        }
        let mut valid_routes = Vec::new();
        for route in &routes {
            let checked = (|| {
                let hwnd = route.window as HWND;
                let mut pid = 0;
                if GetWindowThreadProcessId(hwnd, &mut pid) != GetCurrentThreadId()
                    || pid != GetCurrentProcessId()
                    || pid != route.process_id
                    || route.thread_id != GetCurrentThreadId()
                    || !crate::is_taskbar(hwnd)
                    || route.secondary != (crate::class_name(hwnd) == "Shell_SecondaryTrayWnd")
                {
                    return Err("任务栏窗口身份不匹配".into());
                }
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
                let mut info: MONITORINFOEXW = std::mem::zeroed();
                info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
                if monitor.is_null()
                    || GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast()) == 0
                {
                    return Err("无法核对任务栏屏幕".into());
                }
                let n = info
                    .szDevice
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(info.szDevice.len());
                if !String::from_utf16_lossy(&info.szDevice[..n])
                    .eq_ignore_ascii_case(&route.device)
                {
                    return Err("任务栏屏幕已变化".into());
                }
                Ok::<_, String>(())
            })();
            match checked {
                Ok(()) => valid_routes.push(route.clone()),
                Err(error) => notices.push(format!("{} 窗口已变化：{error}", route.device)),
            }
        }
        let implementation = match crate::compatibility::resolve_adaptive(
            &request.layout,
            request.mirror_icons,
            request.adaptive.as_ref(),
        ) {
            Ok(plan) => plan,
            Err(error) if request.clocks && request.mirror_icons => {
                notices.push(format!("托盘复制检查未通过：{error}"));
                retain_clocks(&mut plan);
                crate::compatibility::resolve_adaptive(
                    &request.layout,
                    false,
                    request.adaptive.as_ref(),
                )?
            }
            Err(error) => return Err(error),
        };
        let mut captured = Vec::new();
        for route in valid_routes {
            let found = crate::taskbar_source::resolve(route.window as HWND, &implementation)
                .and_then(|source| {
                    View::discover(&source.root, implementation.topology).map(|view| (source, view))
                });
            match found {
                Ok((source, view)) => captured.push((route, Rc::new(source), view)),
                Err(error) => notices.push(format!("{} 原生控件尚不可用：{error}", route.device)),
            }
        }
        let mut bound = Vec::new();
        for (route, source, view) in &captured {
            match BoundView::capture_bound(route.clone(), view, source.binding.clone()) {
                Ok(view) => bound.push(view),
                Err(error) => notices.push(format!("{} 窗口绑定检查未通过：{error}", route.device)),
            }
        }
        // Once registered callbacks can outlive a timed-out caller. Pin once;
        // no detached worker or remote unload is needed for this first build.
        let mut module = null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            crate::LiteTrayCallWndProc as *const u16,
            &mut module,
        ) == 0
        {
            return Err("无法保持适配模块生命周期".into());
        }
        let receiver = request.owner.receiver as HWND;
        let (mut session, mut plan, pending) =
            routing::prepare_available(&plan, &bound, request.owner.clone(), GetTickCount64())
                .map_err(|error| format!("{} {error}", notices.join("；")))?;
        notices.extend(pending);
        let interaction = if plan.targets.iter().any(|t| !t.models.is_empty()) {
            let interaction = (|| {
                let hosts = bound
                    .iter()
                    .filter(|view| {
                        plan.targets.iter().any(|t| t.route.window == view.window())
                            || plan
                                .source
                                .as_ref()
                                .is_some_and(|r| r.window == view.window())
                    })
                    .map(BoundView::interaction_host)
                    .collect::<Result<Vec<_>, _>>()?;
                crate::tray_interaction::install(
                    implementation.tray.as_ref().ok_or("托盘实现未准备")?,
                )?;
                Ok::<_, String>(crate::tray_interaction::Runtime::new(hosts))
            })();
            match interaction {
                Ok(interaction) => Some(interaction),
                Err(error) if plan.targets.iter().any(|t| t.clock) => {
                    notices.push(format!("托盘交互暂未启用：{error}"));
                    drop(session);
                    retain_clocks(&mut plan);
                    session =
                        routing::prepare(&plan, &bound, request.owner.clone(), GetTickCount64())?;
                    None
                }
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        session.retain_sources(
            captured
                .iter()
                .map(|(_, source, _)| source.clone())
                .collect(),
        )?;
        let mut watchdog = Watchdog::attach(session)?;
        let mut input = false;
        if request.custom_calendar || request.volume_scroll || request.volume_mute {
            let result = routing::prepare_inputs(
                &watchdog,
                &plan,
                &bound,
                request.input_options(),
                move |event| {
                    let Ok(bytes) = serde_json::to_vec(&event) else {
                        return false;
                    };
                    let copy = COPYDATASTRUCT {
                        dwData: litetray_adapter_protocol::activation::EVENT_TAG,
                        cbData: bytes.len() as u32,
                        lpData: bytes.as_ptr() as *mut _,
                    };
                    let mut accepted = 0;
                    SendMessageTimeoutW(
                        receiver,
                        WM_COPYDATA,
                        event.source_window as usize,
                        &copy as *const _ as isize,
                        SMTO_ABORTIFHUNG,
                        500,
                        &mut accepted,
                    ) != 0
                        && accepted == 1
                },
            );
            match result {
                Ok(()) => input = plan.targets.iter().any(|t| t.clock),
                Err(error) => {
                    if let Err(restore) = watchdog.stop() {
                        ACTIVE.with(|v| *v.borrow_mut() = Some(Rc::new(Active { watchdog })));
                        return Err(format!("交互准备失败，恢复尚未完成：{error}；{restore}"));
                    }
                    notices.push(format!("时钟交互暂未启用：{error}"));
                    drop(watchdog);
                    let mut session =
                        routing::prepare(&plan, &bound, request.owner.clone(), GetTickCount64())?;
                    session.retain_sources(
                        captured
                            .iter()
                            .map(|(_, source, _)| source.clone())
                            .collect(),
                    )?;
                    watchdog = Watchdog::attach(session)?;
                }
            }
        }
        // Retain callbacks and their sources before any later preparation
        // error can return to the host. Owner loss drives watchdog restoration.
        let active = Rc::new(Active { watchdog });
        ACTIVE.with(|v| *v.borrow_mut() = Some(active.clone()));
        let endpoint = active.watchdog.endpoint().ok_or("任务栏端点未建立")?;
        let reply = Reply {
            version: VERSION,
            owner: request.owner.clone(),
            endpoint: endpoint as u64,
            targets: bound
                .iter()
                .filter(|b| {
                    plan.targets
                        .iter()
                        .any(|t| t.clock && t.route.window == b.window())
                })
                .map(|b| (b.window(), b.input_window()))
                .collect(),
            error: None,
            enabled: Some(Enabled {
                clocks: plan
                    .targets
                    .iter()
                    .filter(|t| t.clock)
                    .map(|t| t.route.window)
                    .collect(),
                tray: plan
                    .targets
                    .iter()
                    .any(|target| !target.models.is_empty() || !target.visibility.is_empty()),
                input,
                notices: notices
                    .into_iter()
                    .take(64)
                    .map(|s| s.chars().take(500).collect())
                    .collect(),
            }),
        };
        // Session releases private hosts only after callbacks/properties have
        // restored successfully, including watchdog expiry after host loss.
        if let Some(interaction) = interaction {
            active.watchdog.prepare_interaction(interaction)?;
        }
        Ok(reply)
    }
}
pub(crate) unsafe fn request(taskbar: HWND, sender: HWND, data: isize) {
    unsafe {
        let copy = &*(data as *const COPYDATASTRUCT);
        if copy.dwData != PREPARE_TAG
            || copy.cbData == 0
            || copy.cbData as usize > litetray_adapter_protocol::MAX_REQUEST
            || copy.lpData.is_null()
        {
            return;
        }
        let bytes =
            std::slice::from_raw_parts(copy.lpData.cast::<u8>(), copy.cbData as usize).to_vec();
        let Ok(request) = Prepare::decode(&bytes) else {
            return;
        };
        let mut pid = 0;
        GetWindowThreadProcessId(sender, &mut pid);
        if sender as u64 != request.owner.receiver
            || pid != request.owner.process_id
            || crate::class_name(sender) != RECEIVER_CLASS
            || !crate::same_installation(pid)
            || !request.routes.iter().any(|r| r.window == taskbar as u64)
        {
            return;
        }
        let reply = crate::events::install_fault_beacon()
            .and_then(|()| prepare(&request))
            .unwrap_or_else(|error| Reply {
                version: VERSION,
                owner: request.owner.clone(),
                endpoint: 0,
                targets: vec![],
                error: Some(error.chars().take(1000).collect()),
                enabled: None,
            });
        let Ok(bytes) = serde_json::to_vec(&reply) else {
            return;
        };
        let copy = COPYDATASTRUCT {
            dwData: REPLY_TAG,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let mut accepted = 0;
        let sent = SendMessageTimeoutW(
            sender,
            WM_COPYDATA,
            taskbar as usize,
            &copy as *const _ as isize,
            SMTO_ABORTIFHUNG,
            1000,
            &mut accepted,
        );
        match &reply.error {
            Some(error) => crate::events::record("prepare refused", error),
            None if sent == 0 => {
                crate::events::record("prepare reply failed", "receiver unavailable or timed out")
            }
            None if accepted != 1 => crate::events::record(
                "prepare reply rejected",
                "receiver did not accept the session",
            ),
            None => crate::events::record("prepared", "session awaiting start"),
        }
        if (sent == 0 || accepted != 1)
            && reply.error.is_none()
            && let Some(active) = ACTIVE.with(|v| v.borrow().clone())
        {
            let _ = active.watchdog.stop();
        }
    }
}
