//! Flyout lifetime is owned by each window, independently of settings/modal
//! borrows. A detached calendar is a persistent, draggable topmost window.
use super::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
mod input;
const OBSERVE: usize = 71;
pub(super) const DETACH: u16 = 45;
pub(super) const CLOSE: u16 = 46;
const OPEN_GRACE: u64 = 250;
struct State {
    detached: bool,
    opened: u64,
    clock_press: Option<u64>,
    settled_foreground: Option<HWND>,
    anchor: popup::Rect,
    buttons: bool,
}
unsafe fn state(hwnd: HWND) -> Option<&'static RefCell<State>> {
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>).as_ref() }
}
// Keep an explicit message target. A Win32 owner couples the settings
// window's z-order and minimize state to the topmost calendar.
const HOST: &str = "LiteTray.Calendar.Host";
pub(super) unsafe fn host(child: HWND) -> HWND {
    unsafe {
        let root = owner(GetAncestor(child, GA_ROOT));
        let target = GetPropW(root, wide(HOST).as_ptr()) as HWND;
        if target.is_null() { root } else { target }
    }
}
pub(super) unsafe fn init(hwnd: HWND, main: HWND, anchor: popup::Rect) -> bool {
    unsafe {
        if SetPropW(hwnd, wide(HOST).as_ptr(), main) == 0 {
            return false;
        }
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            Box::into_raw(Box::new(RefCell::new(State {
                detached: false,
                opened: GetTickCount64(),
                clock_press: None,
                settled_foreground: None,
                anchor,
                buttons: buttons_down(),
            }))) as isize,
        );
        true
    }
}
pub(super) unsafe fn detached(hwnd: HWND) -> bool {
    unsafe {
        state(hwnd)
            .and_then(|s| s.try_borrow().ok())
            .is_some_and(|s| s.detached)
    }
}
pub(super) unsafe fn set_detached(hwnd: HWND, value: bool) {
    unsafe {
        if let Some(cell) = state(hwnd)
            && let Ok(mut s) = cell.try_borrow_mut()
        {
            s.detached = value;
            s.opened = GetTickCount64();
            s.clock_press = None;
        }
        dashboard::set_detached(GetDlgItem(hwnd, dashboard::ID as i32), value);
        if value {
            KillTimer(hwnd, OBSERVE);
            input::stop(hwnd);
        } else {
            SetTimer(hwnd, OBSERVE, 50, None);
            if IsWindowVisible(hwnd) != 0 {
                input::start(hwnd);
            }
        }
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}
unsafe fn sync_cards(hwnd: HWND) {
    unsafe {
        for parent in [GetDlgItem(hwnd, dashboard::ID as i32), hwnd] {
            let extra = overflow(parent);
            if !extra.is_null() {
                let mut r = RECT::default();
                GetClientRect(extra, &mut r);
                position_extra(extra, parent, r.right, r.bottom);
                if GetWindowLongW(GetWindow(extra, GW_CHILD), GWL_STYLE) as u32 & WS_VISIBLE != 0
                    && IsWindowVisible(hwnd) != 0
                {
                    ShowWindow(extra, SW_SHOWNOACTIVATE);
                    present(extra);
                }
            }
        }
    }
}
pub(super) unsafe fn open(hwnd: HWND, anchor: popup::Rect, activate: bool) {
    unsafe {
        if let Some(cell) = state(hwnd)
            && let Ok(mut s) = cell.try_borrow_mut()
        {
            s.opened = GetTickCount64();
            s.clock_press = None;
            s.settled_foreground = None;
            s.anchor = anchor;
            s.buttons = buttons_down();
        }
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        sync_cards(hwnd);
        // Foreground activation can block on another input queue. Finish the
        // first frame before asking Windows to transfer activation.
        present(hwnd);
        if !detached(hwnd) {
            SetTimer(hwnd, OBSERVE, 50, None);
            input::start(hwnd);
        }
        if activate && SetForegroundWindow(hwnd) != 0 {
            let view = timer(hwnd);
            if view.is_null() {
                dashboard::focus_content(GetDlgItem(hwnd, dashboard::ID as i32));
            } else {
                agenda::focus_timer(view);
            }
            present(GetAncestor(GetFocus(), GA_ROOT));
        }
    }
}
// Flush only dirty regions after the view has released its mutable borrow.
pub(super) unsafe fn present(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            RedrawWindow(hwnd, null(), null_mut(), RDW_UPDATENOW | RDW_ALLCHILDREN);
        }
    }
}
pub(super) unsafe fn hide(hwnd: HWND) {
    unsafe {
        KillTimer(hwnd, OBSERVE);
        input::stop(hwnd);
        ShowWindow(hwnd, SW_HIDE);
    }
}
// When modules are hidden the clock can be as short as its header. A card
// that cannot fit uses an owned tool window, anchored to the same monitor.
const OVERFLOW: &str = "LiteTray.Overflow";
const ANCHOR: &str = "LiteTray.Anchor";
unsafe fn overflow(parent: HWND) -> HWND {
    unsafe { GetPropW(parent, wide(OVERFLOW).as_ptr()) }
}
pub(super) unsafe fn card_parent(child: HWND) -> HWND {
    unsafe {
        let parent = GetParent(child);
        let anchor = GetPropW(parent, wide(ANCHOR).as_ptr());
        if anchor.is_null() { parent } else { anchor }
    }
}
pub(super) unsafe fn owner(root: HWND) -> HWND {
    unsafe {
        if GetPropW(root, wide(ANCHOR).as_ptr()).is_null() {
            root
        } else {
            GetWindow(root, GW_OWNER)
        }
    }
}
pub(super) unsafe fn card(parent: HWND, id: u16) -> HWND {
    unsafe {
        let child = GetDlgItem(parent, id as i32);
        if !child.is_null() {
            return child;
        }
        let extra = overflow(parent);
        if extra.is_null() {
            null_mut()
        } else {
            GetDlgItem(extra, id as i32)
        }
    }
}
unsafe extern "system" fn overflow_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let anchor = GetPropW(hwnd, wide(ANCHOR).as_ptr());
        match msg {
            WM_COMMAND | WM_KEYDOWN | WM_CLOSE => {
                let command = if msg == WM_CLOSE {
                    IDCANCEL as usize
                } else {
                    w
                };
                PostMessageW(
                    GetWindow(hwnd, GW_OWNER),
                    if msg == WM_KEYDOWN { msg } else { WM_COMMAND },
                    command,
                    l,
                );
                0
            }
            WM_NCDESTROY => {
                RemovePropW(hwnd, wide(ANCHOR).as_ptr());
                if overflow(anchor) == hwnd {
                    RemovePropW(anchor, wide(OVERFLOW).as_ptr());
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
unsafe fn position_extra(extra: HWND, parent: HWND, width: i32, height: i32) {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(parent, &mut r);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(
            MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST),
            &mut info,
        );
        let work = info.rcWork;
        let gap = (GetDpiForWindow(parent) * 8 / 96) as i32;
        let above = r.top - height - gap;
        let y = if above >= work.top {
            above
        } else if r.bottom + gap + height <= work.bottom {
            r.bottom + gap
        } else {
            (r.bottom - height).max(work.top)
        };
        let x = if y < r.bottom && y + height > r.top && r.left - width - gap >= work.left {
            r.left - width - gap
        } else {
            r.right - width
        };
        SetWindowPos(
            extra,
            HWND_TOPMOST,
            x.max(work.left),
            y,
            width,
            height,
            SWP_NOACTIVATE,
        );
    }
}
pub(super) unsafe fn place_card(parent: HWND, child: HWND, bounds: RECT) {
    unsafe {
        if child.is_null() {
            return;
        }
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        let mut client = RECT::default();
        GetClientRect(parent, &mut client);
        let mut extra = overflow(parent);
        let separate = bounds.bottom > client.bottom + 1;
        if separate && extra.is_null() {
            let class = wide("LiteTray.Card.1");
            let module = GetModuleHandleW(null());
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(overflow_proc),
                hInstance: module,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            });
            extra = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT | WS_EX_TOPMOST | WS_EX_COMPOSITED,
                class.as_ptr(),
                wide(&window_text(child)).as_ptr(),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                width,
                height,
                GetAncestor(parent, GA_ROOT),
                null_mut(),
                module,
                null(),
            );
            if extra.is_null() {
                return;
            }
            SetPropW(parent, wide(OVERFLOW).as_ptr(), extra);
            SetPropW(extra, wide(ANCHOR).as_ptr(), parent);
        }
        let (target, x, y) = if separate {
            position_extra(extra, parent, width, height);
            interface::apply_corners(extra, design::Theme::new(false).high_contrast);
            (extra, 0, 0)
        } else {
            (parent, bounds.left, bounds.top)
        };
        if GetParent(child) != target {
            SetParent(child, target);
        }
        SetWindowPos(child, HWND_TOP, x, y, width, height, SWP_NOACTIVATE);
        if !extra.is_null() {
            if !separate {
                DestroyWindow(extra);
            } else if IsWindowVisible(parent) != 0
                && GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0
            {
                ShowWindow(extra, SW_SHOWNOACTIVATE);
            }
        }
    }
}
pub(super) unsafe fn show_card(child: HWND) {
    unsafe {
        let parent = GetParent(child);
        let anchor = card_parent(child);
        ShowWindow(child, SW_SHOWNA);
        if parent != anchor && IsWindowVisible(anchor) != 0 {
            ShowWindow(parent, SW_SHOWNOACTIVATE);
        }
    }
}
pub(super) unsafe fn hide_card(child: HWND) {
    unsafe {
        let parent = GetParent(child);
        if parent != card_parent(child) {
            ShowWindow(parent, SW_HIDE);
        }
        ShowWindow(child, SW_HIDE);
    }
}
pub(super) unsafe fn timer(hwnd: HWND) -> HWND {
    unsafe {
        let view = card(hwnd, agenda::ID);
        // The active card keeps WS_VISIBLE when the entire flyout is hidden.
        if !view.is_null() && GetWindowLongW(view, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
            view
        } else {
            null_mut()
        }
    }
}
pub(super) fn content_size() -> (i32, i32) {
    let geo = dashboard::Layout::current();
    (geo.width, geo.height)
}
pub(super) unsafe fn timer_bounds(hwnd: HWND) -> RECT {
    unsafe {
        let geo = dashboard::Layout::current();
        let mut bounds = RECT::default();
        GetClientRect(hwnd, &mut bounds);
        let factor = geo.scale(bounds);
        let s = |v: i32| (v as f64 * factor).round() as i32;
        let card = geo.timer_bounds();
        design::rect(
            s(card.left),
            s(card.top),
            s(card.right - card.left),
            s(card.bottom - card.top),
        )
    }
}
pub(super) unsafe fn show_timer(hwnd: HWND, dark: bool, store: Rc<RefCell<organizer::Store>>) {
    unsafe {
        if back_to_calendar(hwnd) {
            return;
        }
        let calendar = GetDlgItem(hwnd, dashboard::ID as i32);
        let bounds = timer_bounds(hwnd);
        let mut view = card(hwnd, agenda::ID);
        if view.is_null() {
            view = agenda::create(hwnd, bounds, dark, store, agenda::TIMERS, None);
            if view.is_null() {
                return;
            }
        } else {
            agenda::resume(view);
        }
        place_card(hwnd, view, bounds);
        show_card(view);
        InvalidateRect(GetDlgItem(calendar, dashboard::FOCUS as i32), null(), 0);
        if IsWindowVisible(view) != 0 {
            agenda::focus_timer(view);
            present(GetAncestor(view, GA_ROOT));
        }
    }
}
pub(super) unsafe fn back_to_calendar(hwnd: HWND) -> bool {
    unsafe {
        let view = timer(hwnd);
        if view.is_null() {
            return false;
        }
        hide_card(view);
        let calendar = GetDlgItem(hwnd, dashboard::ID as i32);
        let button = GetDlgItem(calendar, dashboard::FOCUS as i32);
        InvalidateRect(button, null(), 0);
        if IsWindowVisible(hwnd) != 0 {
            SetFocus(button);
        }
        present(hwnd);
        true
    }
}
pub(super) unsafe fn scale_for_interface(hwnd: HWND) {
    unsafe {
        resize(hwnd, content_size());
    }
}
unsafe fn resize(hwnd: HWND, size: (i32, i32)) {
    unsafe {
        if state(hwnd).is_none() {
            return;
        }
        let mut bounds: RECT = std::mem::zeroed();
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetWindowRect(hwnd, &mut bounds) == 0
            || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0
        {
            return;
        }
        let work = info.rcWork;
        let dpi = interface::layout_dpi(GetDpiForWindow(hwnd).max(96));
        let area = popup::Rect {
            left: work.left,
            top: work.top,
            right: work.right,
            bottom: work.bottom,
        };
        let Ok(placement) = popup::place_sized(area, area, dpi, size.0 + 2, size.1 + 2) else {
            return;
        };
        let margin = (10 * dpi / 96) as i32;
        let width = placement.rect.right - placement.rect.left;
        let height = placement.rect.bottom - placement.rect.top;
        SetWindowPos(
            hwnd,
            null_mut(),
            (bounds.right - width).clamp(
                work.left + margin,
                (work.right - margin - width).max(work.left + margin),
            ),
            (bounds.bottom - height).clamp(
                work.top + margin,
                (work.bottom - margin - height).max(work.top + margin),
            ),
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
fn contains(rect: popup::Rect, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}
unsafe fn buttons_down() -> bool {
    unsafe {
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .iter()
            .any(|&key| GetAsyncKeyState(key as i32) < 0)
    }
}
unsafe fn shell_window(hwnd: HWND) -> bool {
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        let mut text = [0u16; 128];
        let n = GetClassNameW(root, text.as_mut_ptr(), 128).max(0) as usize;
        matches!(
            String::from_utf16_lossy(&text[..n]).as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
    }
}
unsafe fn belongs_to_panel(hwnd: HWND, target: HWND) -> bool {
    unsafe {
        if target.is_null() {
            return false;
        }
        let mut current = target;
        for _ in 0..16 {
            if current == hwnd || IsChild(hwnd, current) != 0 {
                return true;
            }
            let root = GetAncestor(current, GA_ROOT);
            if root == hwnd {
                return true;
            }
            current = GetWindow(root, GW_OWNER);
            if current.is_null() {
                break;
            }
        }
        false
    }
}
// Explorer can shift the clock while the flyout is open (e.g. as icons
// load at logon). Only the release event has the current XAML bounds.
unsafe fn may_toggle(hwnd: HWND, anchor: popup::Rect, point: POINT) -> bool {
    contains(anchor, point)
        || unsafe {
            shell_window(WindowFromPoint(point))
                && MonitorFromPoint(point, MONITOR_DEFAULTTONULL)
                    == MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        }
}
// Keep the flyout visible through a long press and the queued activation.
fn awaiting_toggle(state: &mut State) -> bool {
    let Some(pressed) = &mut state.clock_press else {
        return false;
    };
    let now = unsafe { GetTickCount64() };
    if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0 {
        *pressed = now;
    }
    now.saturating_sub(*pressed) < OPEN_GRACE
}
pub(super) unsafe fn pointer_down(hwnd: HWND, point: POINT, buttons: u16, time: u32) {
    unsafe {
        if buttons == 0 || IsWindowVisible(hwnd) == 0 {
            return;
        }
        let Some(cell) = state(hwnd) else {
            return;
        };
        let Ok(mut s) = cell.try_borrow_mut() else {
            return;
        };
        if s.detached || (time.wrapping_sub(s.opened as u32) as i32) < 0 {
            return;
        }
        let mut bounds: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut bounds) == 0 {
            return;
        }
        // The clock's left click is handled by the existing toggle on release.
        // Hiding on down there would make that same release reopen the panel.
        let clock_toggle = buttons == input::LEFT_DOWN && may_toggle(hwnd, s.anchor, point);
        s.clock_press = clock_toggle.then(|| GetTickCount64());
        let inside =
            PtInRect(&bounds, point) != 0 || belongs_to_panel(hwnd, WindowFromPoint(point));
        drop(s);
        if !inside && !clock_toggle {
            hide(hwnd);
        }
    }
}
unsafe fn observe(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            KillTimer(hwnd, OBSERVE);
            return;
        }
        let Some(cell) = state(hwnd) else {
            return;
        };
        let Ok(mut s) = cell.try_borrow_mut() else {
            return;
        };
        if s.detached {
            return;
        }
        let pressed = !input::active(hwnd) && buttons_down();
        let click = pressed && !s.buttons;
        s.buttons = pressed;
        let mut point: POINT = std::mem::zeroed();
        GetCursorPos(&mut point);
        if click && GetAsyncKeyState(VK_LBUTTON as i32) < 0 && may_toggle(hwnd, s.anchor, point) {
            s.clock_press = Some(GetTickCount64());
        }
        if awaiting_toggle(&mut s) || GetTickCount64().saturating_sub(s.opened) < OPEN_GRACE {
            return;
        }
        // No clock activation followed the taskbar press. Dismiss even if
        // the target was a tray icon that never took foreground focus.
        if s.clock_press.take().is_some() {
            drop(s);
            hide(hwnd);
            return;
        }
        let foreground = GetForegroundWindow();
        let mut bounds: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut bounds);
        let inside = PtInRect(&bounds, point) != 0
            || (click && belongs_to_panel(hwnd, WindowFromPoint(point)));
        // Explorer can reclaim foreground while finishing the very click
        // which opened us. That is not an outside click or a user app switch.
        let outside_click = click && !inside && !contains(s.anchor, point);
        let changed_app = s
            .settled_foreground
            .is_some_and(|previous| previous != foreground)
            && !foreground.is_null()
            && !belongs_to_panel(hwnd, foreground)
            && !shell_window(foreground);
        if !foreground.is_null() && !shell_window(foreground) {
            s.settled_foreground = Some(foreground);
        }
        drop(s);
        if outside_click || changed_app {
            hide(hwnd);
        }
    }
}
pub(super) unsafe fn message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    unsafe {
        match msg {
            WM_NCDESTROY => {
                RemovePropW(hwnd, wide(HOST).as_ptr());
                KillTimer(hwnd, OBSERVE);
                input::stop(hwnd);
                let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<State>;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if !raw.is_null() {
                    drop(Box::from_raw(raw));
                }
                None
            }
            WM_ACTIVATE if w & 0xffff == WA_INACTIVE as usize => {
                // Hiding the active popup synchronously during ShowWindow can
                // give foreground back to the application behind it. The
                // settings command dismisses this popup after the transfer.
                if settings_open::activating_from(hwnd) {
                    return Some(0);
                }
                if !detached(hwnd) && IsWindowVisible(hwnd) != 0 {
                    let target = l as HWND;
                    let opening = state(hwnd)
                        .and_then(|s| s.try_borrow_mut().ok())
                        .is_none_or(|mut s| {
                            GetTickCount64().saturating_sub(s.opened) < OPEN_GRACE
                                || awaiting_toggle(&mut s)
                        });
                    if !opening
                        && !target.is_null()
                        && !shell_window(target)
                        && !belongs_to_panel(hwnd, target)
                    {
                        hide(hwnd);
                    } else {
                        SetTimer(hwnd, OBSERVE, 50, None);
                    }
                }
                Some(0)
            }
            WM_INPUT => {
                input::receive(hwnd, l as _);
                // Required cleanup for foreground raw-input packets. This
                // does not consume the legacy click destined for another app.
                Some(DefWindowProcW(hwnd, msg, w, l))
            }
            WM_SHOWWINDOW if w == 0 => {
                for parent in [hwnd, GetDlgItem(hwnd, dashboard::ID as i32)] {
                    let extra = overflow(parent);
                    if !extra.is_null() {
                        ShowWindow(extra, SW_HIDE);
                    }
                }
                input::stop(hwnd);
                KillTimer(hwnd, OBSERVE);
                None
            }
            WM_TIMER if w == OBSERVE => {
                observe(hwnd);
                Some(0)
            }
            WM_CLOSE => {
                hide(hwnd);
                Some(0)
            }
            WM_KEYDOWN if w == VK_ESCAPE as usize => {
                if back_to_calendar(hwnd)
                    || dashboard::dismiss_editor(GetDlgItem(hwnd, dashboard::ID as i32))
                {
                    return Some(0);
                }
                if !detached(hwnd) {
                    hide(hwnd);
                }
                Some(0)
            }
            WM_COMMAND if w & 0xffff == agenda::BACK as usize => {
                back_to_calendar(hwnd);
                Some(0)
            }
            WM_COMMAND if w & 0xffff == DETACH as usize => {
                set_detached(hwnd, !detached(hwnd));
                Some(0)
            }
            WM_COMMAND if w & 0xffff == CLOSE as usize => {
                hide(hwnd);
                set_detached(hwnd, false);
                KillTimer(hwnd, OBSERVE);
                Some(0)
            }
            WM_COMMAND if w & 0xffff == IDCANCEL as usize || w & 0xffff == 41 => {
                if back_to_calendar(hwnd)
                    || dashboard::dismiss_editor(GetDlgItem(hwnd, dashboard::ID as i32))
                {
                    return Some(0);
                }
                if !detached(hwnd) {
                    hide(hwnd);
                }
                Some(0)
            }
            WM_NCHITTEST if detached(hwnd) => {
                let mut point = POINT {
                    x: l as u16 as i16 as i32,
                    y: (l >> 16) as u16 as i16 as i32,
                };
                ScreenToClient(hwnd, &mut point);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                let geo = dashboard::Layout::current();
                let factor = geo.scale(r);
                if point.y >= 0
                    && point.y < (72. * factor) as i32
                    && point.x < (geo.drag_width(true) as f64 * factor) as i32
                {
                    Some(HTCAPTION as isize)
                } else {
                    None
                }
            }
            WM_MOVE => {
                sync_cards(hwnd);
                None
            }
            WM_SIZE => {
                agenda::resize_timer(card(hwnd, agenda::ID), None);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                SetWindowPos(
                    GetDlgItem(hwnd, dashboard::ID as i32),
                    null_mut(),
                    0,
                    0,
                    r.right,
                    r.bottom,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                Some(0)
            }
            WM_DPICHANGED if detached(hwnd) => {
                let r = &*(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE,
                );
                Some(0)
            }
            WM_DISPLAYCHANGE if detached(hwnd) => {
                clamp_to_workarea(hwnd);
                Some(0)
            }
            _ => None,
        }
    }
}
pub(super) unsafe fn clamp_to_workarea(hwnd: HWND) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut r);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) != 0 {
            let width = (r.right - r.left).min(info.rcWork.right - info.rcWork.left);
            let height = (r.bottom - r.top).min(info.rcWork.bottom - info.rcWork.top);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                r.left.clamp(info.rcWork.left, info.rcWork.right - width),
                r.top.clamp(info.rcWork.top, info.rcWork.bottom - height),
                width,
                height,
                SWP_NOACTIVATE,
            );
        }
    }
}
