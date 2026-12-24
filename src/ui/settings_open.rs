//! All main-window entry points share one activation path. Keep the request
//! outside App's RefCell so a modal/reentrant borrow cannot consume the click.
use super::*;
const RETRY: usize = 74;
pub(super) const OPEN_FOCUS: u32 = WM_APP + 88;
pub(super) const OPEN_WEATHER: u32 = WM_APP + 89;
#[derive(Clone, Copy)]
enum Target {
    Current,
    Date(i32),
    Entry(u64),
    Alarms,
    History,
    Focus,
    Weather,
}
#[derive(Clone, Copy)]
struct Request {
    window: HWND,
    source: HWND,
    started: Instant,
    target: Target,
}
thread_local! {
    static PENDING: Cell<Option<Request>> = const { Cell::new(None) };
    static ACTIVATING_FROM: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub(super) fn activating_from(panel: HWND) -> bool {
    ACTIVATING_FROM.get() == panel
}
pub(super) unsafe fn message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    unsafe {
        let target = match msg {
            WM_SHOW_SETTINGS => Some(Target::Current),
            WM_COMMAND if w & 0xffff == 40 && w >> 16 == BN_CLICKED as usize => {
                Some(Target::Current)
            }
            agenda::OPEN_DATE => Some(Target::Date(w as i32)),
            agenda::OPEN_ENTRY => Some(Target::Entry(w as u64)),
            agenda::OPEN_ALARMS => Some(Target::Alarms),
            OPEN_WEATHER => Some(Target::Weather),
            OPEN_FOCUS => Some(Target::Focus),
            WM_TRAY if l as u32 == NIN_BALLOONUSERCLICK => Some(Target::History),
            _ => None,
        };
        if msg == WM_NCDESTROY || msg == WM_CLOSE {
            if PENDING.with(|p| p.get().is_some_and(|r| r.window == hwnd)) {
                PENDING.with(|p| p.set(None));
            }
            KillTimer(hwnd, RETRY);
            return None;
        }
        if target.is_none() && !(msg == WM_TIMER && w == RETRY) {
            return None;
        }
        if let Some(target) = target {
            // WM_COMMAND carries the clicked native button in lParam. The
            // single-instance WM_SHOW_SETTINGS has no source popup.
            let source = owned_source(hwnd, l as HWND);
            PENDING.with(|p| {
                p.set(Some(Request {
                    window: hwnd,
                    source,
                    started: Instant::now(),
                    target,
                }))
            });
            increment(hwnd, "LiteTray.SettingsOpen.Requested");
        }
        let Some(pending) = PENDING.with(Cell::get).filter(|r| r.window == hwnd) else {
            KillTimer(hwnd, RETRY);
            return Some(0);
        };
        let ready = STATE.with(|state| {
            let Ok(mut state) = state.try_borrow_mut() else {
                return None;
            };
            let app = state.as_mut()?;
            if app.hwnd != hwnd || IsWindowEnabled(hwnd) == 0 {
                return None;
            }
            // Preserve settings drafts before navigating; invalid text stays
            // in its existing controls and the visible window shows the error.
            if !matches!(pending.target, Target::Current) {
                if let Err(error) = app.collect_page() {
                    app.set_status(error);
                } else {
                    app.page = match pending.target {
                        Target::Alarms | Target::History => 6,
                        Target::Entry(id)
                            if app
                                .organizer
                                .borrow()
                                .data
                                .entries
                                .iter()
                                .any(|e| e.id == id && e.kind == organizer::Kind::Alarm) =>
                        {
                            6
                        }
                        Target::Focus => 9,
                        Target::Weather => 3,
                        _ => 8,
                    };
                    app.render();
                    match pending.target {
                        Target::Date(days) => {
                            if let Some(date) = chrono::NaiveDate::from_num_days_from_ce_opt(days) {
                                agenda::open_date(app.field(agenda::ID), date);
                            }
                        }
                        Target::Entry(id) => agenda::open_entry(app.field(agenda::ID), id),
                        Target::Alarms | Target::Focus => {
                            agenda::open_tab(app.field(agenda::ID), 0)
                        }
                        Target::History => {
                            agenda::open_tab(app.field(agenda::ID), agenda::HISTORY_TAB)
                        }
                        _ => {}
                    }
                }
            } else if app.page_host.is_null() {
                app.render();
            }
            app.schedule_tick();
            Some(if pending.source.is_null() {
                owned_source(hwnd, app.panel)
            } else {
                pending.source
            })
        });
        let Some(source) = ready else {
            SetTimer(hwnd, RETRY, 16, None);
            return Some(0);
        };
        PENDING.with(|p| p.set(None));
        KillTimer(hwnd, RETRY);
        // ShowWindow/restore can synchronously send WM_SIZE and WM_ACTIVATE.
        // No App borrow is held here, so native callbacks can finish layout.
        let foreground = GetForegroundWindow();
        let from_active_panel =
            !source.is_null() && (foreground == source || GetActiveWindow() == source);
        let minimized = IsIconic(hwnd) != 0;
        let previous = ACTIVATING_FROM.replace(source);
        if !minimized && IsZoomed(hwnd) == 0 && IsWindowVisible(hwnd) == 0 {
            // A menu or a second launch has no originating flyout. The last
            // cached panel can be hidden on an entirely different monitor.
            center_before_show(hwnd, pending.source);
        }
        ShowWindow(hwnd, if minimized { SW_RESTORE } else { SW_SHOW });
        // On a process's first ShowWindow, Windows can replace our command
        // with STARTUPINFO.wShowWindow (e.g. Start-Process -WindowStyle Hidden).
        // An explicit user open must still show a usable window on that click.
        let show_retried = IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0;
        if show_retried && IsWindow(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        if IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
            SetForegroundWindow(hwnd);
            if from_active_panel {
                // SW_SHOW can leave a previously visible window behind other
                // windows. Raise it once, without making it always-on-top.
                SetActiveWindow(hwnd);
                BringWindowToTop(hwnd);
            }
        }
        ACTIVATING_FROM.set(previous);
        if IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
            increment(hwnd, "LiteTray.SettingsOpen.Completed");
            // Retain the source's foreground entitlement through activation.
            // A detached popup has an independent lifetime and stays open.
            if !source.is_null() && IsWindow(source) != 0 && !panel::detached(source) {
                panel::hide(source);
            }
        }
        // Small inspectable diagnostics, without disk I/O on the click path.
        property(hwnd, "LiteTray.SettingsOpen.Source", source as usize);
        property(
            hwnd,
            "LiteTray.SettingsOpen.ForegroundBefore",
            foreground as usize,
        );
        property(
            hwnd,
            "LiteTray.SettingsOpen.ForegroundAfter",
            GetForegroundWindow() as usize,
        );
        property(
            hwnd,
            "LiteTray.SettingsOpen.Activated",
            (GetForegroundWindow() == hwnd) as usize,
        );
        property(hwnd, "LiteTray.SettingsOpen.Restored", minimized as usize);
        property(
            hwnd,
            "LiteTray.SettingsOpen.ShowRetried",
            show_retried as usize,
        );
        property(
            hwnd,
            "LiteTray.SettingsOpen.Micros",
            pending.started.elapsed().as_micros().max(1) as usize,
        );
        Some(0)
    }
}
unsafe fn center_before_show(hwnd: HWND, source: HWND) {
    unsafe {
        let mut cursor = POINT::default();
        let monitor = if IsWindow(source) != 0 {
            MonitorFromWindow(source, MONITOR_DEFAULTTONEAREST)
        } else if GetCursorPos(&mut cursor) != 0 {
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let work = info.rcWork;
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        let mut bounds = RECT::default();
        if GetWindowRect(hwnd, &mut bounds) == 0 {
            return;
        }
        let work_width = work.right - work.left;
        let work_height = work.bottom - work.top;
        let original_dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let center_x = |width| work.left + (work_width - width) / 2;
        let center_y = |height| work.top + (work_height - height) / 2;
        if monitor != MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) {
            // Move first so the synchronous DPI change and minimum track size
            // both use the destination monitor for the final placement.
            SetWindowPos(
                hwnd,
                null_mut(),
                center_x(bounds.right - bounds.left),
                center_y(bounds.bottom - bounds.top),
                0,
                0,
                flags | SWP_NOSIZE,
            );
        }
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let scale = |value: i32| (value * dpi + original_dpi / 2) / original_dpi;
        let width = scale(bounds.right - bounds.left).min(work_width);
        let height = scale(bounds.bottom - bounds.top).min(work_height);
        SetWindowPos(
            hwnd,
            null_mut(),
            center_x(width),
            center_y(height),
            width,
            height,
            flags,
        );
    }
}

unsafe fn owned_source(main: HWND, child: HWND) -> HWND {
    unsafe {
        if child.is_null() || IsWindow(child) == 0 {
            return null_mut();
        }
        let root = panel::owner(GetAncestor(child, GA_ROOT));
        let mut process = 0;
        GetWindowThreadProcessId(root, &mut process);
        if root != main && process == GetCurrentProcessId() && panel::host(root) == main {
            root
        } else {
            null_mut()
        }
    }
}
unsafe fn property(hwnd: HWND, key: &str, value: usize) {
    unsafe {
        SetPropW(hwnd, wide(key).as_ptr(), value as HANDLE);
    }
}
unsafe fn increment(hwnd: HWND, key: &str) {
    unsafe {
        property(
            hwnd,
            key,
            (GetPropW(hwnd, wide(key).as_ptr()) as usize).wrapping_add(1),
        );
    }
}
