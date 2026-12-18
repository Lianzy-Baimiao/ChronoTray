//! Native input stays in Explorer. Scope coordinate conversion to the island
//! dispatching real input and reattach shared system menus before that input.
use crate::{
    hooks::{self, Entry},
    island::{Binding, RestoreTarget},
    property::{Property, same_object},
    tray::{Field, read},
    tray_menu::Menus,
    wide,
    xaml::{self, Object, check, factory},
    xaml_abi::*,
};
use litetray_adapter_protocol::{compatibility::TrayAbi, topology::Role};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::null_mut,
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    },
    System::{LibraryLoader::*, SystemInformation::GetTickCount64, Threading::GetCurrentProcessId},
    UI::{
        Controls::{WM_MOUSEHOVER, WM_MOUSELEAVE},
        HiDpi::GetDpiForWindow,
        Input::Pointer::{GetPointerInfo, POINTER_FLAG_PRIMARY, POINTER_INFO},
        WindowsAndMessaging::*,
    },
};

#[path = "tray_drag.rs"]
mod drag;
#[path = "tray_recovery_checks.rs"]
mod recovery_checks;
pub(crate) use recovery_checks::run as check_recovery;
#[path = "tray_stop_checks.rs"]
mod stop_checks;
pub(crate) use stop_checks::run as check_stop_callbacks;
#[path = "tray_menu_lifecycle_checks.rs"]
mod menu_lifecycle_checks;
pub(crate) use menu_lifecycle_checks::run as check_inactive_menus;

#[derive(Clone, Copy)]
struct PopupAnchor {
    taskbar: usize,
    island: usize,
    source_island: usize,
    process_id: u32,
    thread_id: u32,
    monitor: usize,
    taskbar_bounds: RECT,
    bounds: RECT,
    work: RECT,
    source_dpi: u32,
    target_dpi: u32,
    tick: u64,
    popup: usize,
}
static OVERFLOW: std::sync::Mutex<Option<PopupAnchor>> = std::sync::Mutex::new(None);
const OVERFLOW_POPUP_PROPERTY: &str = "LiteTray.OverflowPopup.v1";
/// Explorer defers the first open until the overflow XAML has loaded, so the
/// show can trail the chevron press. Any other taskbar press retires it.
const OVERFLOW_CLAIM_MS: u64 = 5000;
fn clear_overflow() {
    let anchor = OVERFLOW.lock().ok().and_then(|mut state| state.take());
    if let Some(anchor) = anchor.filter(|anchor| anchor.popup != 0) {
        // The marker is ours even after a display change made the anchor
        // stale. A leftover marker must not outlive its lease.
        release_popup(anchor.popup as HWND);
    }
}
fn release_popup(popup: HWND) {
    unsafe {
        let mut process_id = 0;
        let property = wide(OVERFLOW_POPUP_PROPERTY);
        if IsWindow(popup) != 0
            && GetWindowThreadProcessId(popup, &mut process_id) != 0
            && process_id == GetCurrentProcessId()
            && GetPropW(popup, property.as_ptr()) == overflow_popup_tag()
        {
            RemovePropW(popup, property.as_ptr());
        }
    }
}
pub(crate) struct Surface {
    pub role: Role,
    pub element: Object,
    pub items: Option<Object>,
}
pub(crate) struct Host {
    pub taskbar: HWND,
    pub secondary: bool,
    pub binding: Rc<Binding>,
    pub root: Object,
    pub surfaces: Vec<Surface>,
}
pub(crate) struct Runtime {
    hosts: Vec<Host>,
    active: Cell<bool>,
    started: Cell<bool>,
    restored: Cell<bool>,
    busy: Cell<bool>,
    owners: RefCell<Vec<(Role, usize)>>,
    last: Cell<Option<(usize, u64)>>,
}
thread_local! {
    static RUNTIME: RefCell<Option<Rc<Runtime>>> = const { RefCell::new(None) };
    static DISPATCH: Cell<Option<usize>> = const { Cell::new(None) };
    static RAW_DISPATCH: Cell<(u64, u32)> = const { Cell::new((0, 0)) };
    static TRACE: RefCell<std::collections::VecDeque<serde_json::Value>> = const { RefCell::new(std::collections::VecDeque::new()) };
    static MENUS: RefCell<Menus> = RefCell::new(Menus::default());
    static MENU_BUSY: Cell<bool> = const { Cell::new(false) };
}
fn trace(kind: &str, details: serde_json::Value) {
    TRACE.with(|values| {
        if let Ok(mut values) = values.try_borrow_mut() {
            if values.len() == 32 { values.pop_front(); }
            let (window, message) = RAW_DISPATCH.with(Cell::get);
            values.push_back(serde_json::json!({"kind":kind,"message":message,"window":window,"details":details}));
        }
    });
}
pub(crate) fn diagnostics() -> serde_json::Value {
    serde_json::json!({
        "active": runtime().is_some(),
        "recent": TRACE.with(|values| values.borrow().clone()),
        "clock_clicks": crate::input::click_counts(),
    })
}
fn runtime() -> Option<Rc<Runtime>> {
    RUNTIME
        .with(|state| state.borrow().clone())
        .filter(|r| r.active.get())
}
struct MenuBusy;
impl MenuBusy {
    fn enter() -> Result<Self, String> {
        if MENU_BUSY.with(|busy| busy.replace(true)) {
            return Err("托盘菜单正在处理原生回调".into());
        }
        Ok(Self)
    }
}
impl Drop for MenuBusy {
    fn drop(&mut self) {
        MENU_BUSY.with(|busy| busy.set(false));
    }
}
pub(crate) fn restore_menus() -> Result<(), String> {
    let _busy = MenuBusy::enter()?;
    MENUS.with(|menus| {
        menus
            .try_borrow_mut()
            .map_err(|_| "托盘菜单恢复正在进行".to_string())?
            .retire()
    })
}
pub(crate) fn prepare_menus(
    resolve: impl FnOnce() -> Result<(Object, Object, bool), String>,
) -> Result<Option<Object>, String> {
    let _busy = MenuBusy::enter()?;
    let (menu, root, copied_root) = resolve()?;
    MENUS.with(|menus| {
        menus
            .try_borrow_mut()
            .map_err(|_| "托盘菜单准备正在进行".to_string())?
            .prepare(&menu, &root, copied_root)
    })
}
#[cfg(test)]
pub(crate) fn with_test_menus<T>(menus: Menus, apply: impl FnOnce() -> T) -> T {
    struct Restore(Option<Menus>);
    impl Drop for Restore {
        fn drop(&mut self) {
            MENU_BUSY.with(|busy| busy.set(false));
            MENUS.with(|menus| {
                menus.replace(self.0.take().unwrap());
            });
        }
    }
    let _restore = Restore(Some(MENUS.with(|state| state.replace(menus))));
    apply()
}
impl Runtime {
    pub fn new(hosts: Vec<Host>) -> Rc<Self> {
        Rc::new(Self {
            hosts,
            active: Cell::new(false),
            started: Cell::new(false),
            restored: Cell::new(false),
            busy: Cell::new(false),
            owners: RefCell::new(vec![]),
            last: Cell::new(None),
        })
    }
    pub fn start(self: &Rc<Self>) -> Result<(), String> {
        for host in &self.hosts {
            host.binding.validate()?;
        }
        hooks::activate()?;
        RUNTIME.with(|state| *state.borrow_mut() = Some(self.clone()));
        self.active.set(true);
        self.started.set(true);
        Ok(())
    }
    /// Disable dispatch and positioning before another component's native
    /// restoration can pump messages. Keep menus and model owners for stop.
    pub fn deactivate(&self) {
        self.active.set(false);
        if !self.started.get() || self.restored.get() {
            return;
        }
        self.last.set(None);
        clear_overflow();
        let previous = RUNTIME.with(|state| {
            let mut state = state.borrow_mut();
            if state
                .as_ref()
                .is_some_and(|value| std::ptr::eq(value.as_ref(), self))
            {
                state.take()
            } else {
                None
            }
        });
        drop(previous);
    }
    pub fn stop(&self) -> Result<(), String> {
        if !self.started.get() || self.restored.get() {
            return Ok(());
        }
        self.deactivate();
        hooks::suspend()?;
        restore_menus()?;
        // Attaching the primary last restores the shell's per-item owner.
        if let Some(primary) = self.hosts.iter().find(|h| !h.secondary) {
            // Active coordinates must match the capture, but stopping after a
            // display change only needs the original window/source identity.
            // A retired primary has no current surface to reattach; never use
            // its HWND to discover or mutate the replacement taskbar.
            let mut target = primary.binding.restore_target()?;
            for surface in &primary.surfaces {
                if target == RestoreTarget::Retired {
                    break;
                }
                if let Some(items) = &surface.items {
                    if !same_object(&xaml::root_content(items)?, &primary.root)? {
                        return Err("恢复托盘项目不再属于原始 XAML 根".into());
                    }
                    if primary.binding.restore_target()? == RestoreTarget::Retired {
                        break;
                    }
                    reattach(items)?;
                    target = primary.binding.restore_target()?;
                }
            }
        }
        self.restored.set(true);
        Ok(())
    }
    fn host(&self, message: &MSG) -> Option<usize> {
        if !is_input(message.message) {
            return None;
        }
        self.hosts.iter().position(|host| unsafe {
            !message.hwnd.is_null() && GetAncestor(message.hwnd, GA_ROOT) == host.taskbar
        })
    }
    fn arm(&self, index: usize, point: POINT) -> Result<(), String> {
        // Recreating item containers while a button is held can consume the
        // press/drag. Transfer ownership on hover, before the press arrives.
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
        };
        if [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .into_iter()
            .any(|key| unsafe { GetAsyncKeyState(key as i32) < 0 })
        {
            return Ok(());
        }
        let host = &self.hosts[index];
        host.binding.validate()?;
        for surface in &host.surfaces {
            if !matches!(
                surface.role,
                Role::SystemIcons | Role::PrivacyIndicators | Role::ControlCenter
            ) {
                continue;
            }
            let Ok(bounds) = crate::input::bounds(&surface.element, host.binding.window()) else {
                continue;
            };
            if point.x < bounds.left
                || point.x >= bounds.right
                || point.y < bounds.top
                || point.y >= bounds.bottom
            {
                continue;
            }
            if self.owners.borrow().contains(&(surface.role, index)) {
                return Ok(());
            }
            if let Some(items) = &surface.items {
                reattach(items)?;
                let mut owners = self.owners.borrow_mut();
                owners.retain(|(role, _)| *role != surface.role);
                owners.push((surface.role, index));
            }
            break;
        }
        Ok(())
    }
    fn arm_overflow(&self, index: usize, message: &MSG) {
        if !self.active.get() || !is_left_press(message.message) {
            return;
        }
        if message.message == WM_POINTERDOWN && !pointer_is_primary(message.wParam) {
            return;
        }
        // Every left press on a taskbar starts a new interaction, including
        // the primary chevron. Explorer hides the overflow with ShowWindow,
        // so no SetWindowPos hide retires the previous lease.
        clear_overflow();
        let host = &self.hosts[index];
        if !host.secondary {
            return;
        }
        let Some(surface) = host.surfaces.iter().find(|s| s.role == Role::HiddenIcons) else {
            return;
        };
        let Ok(rect) = crate::input::bounds(&surface.element, host.binding.window()) else {
            return;
        };
        if message.pt.x < rect.left
            || message.pt.x >= rect.right
            || message.pt.y < rect.top
            || message.pt.y >= rect.bottom
        {
            return;
        }
        unsafe {
            let monitor = MonitorFromWindow(host.taskbar, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return;
            }
            let mut taskbar_bounds: RECT = std::mem::zeroed();
            let mut process_id = 0;
            let thread_id = GetWindowThreadProcessId(host.taskbar, &mut process_id);
            if thread_id == 0
                || process_id != GetCurrentProcessId()
                || GetWindowRect(host.taskbar, &mut taskbar_bounds) == 0
            {
                return;
            }
            let Some(source) = self.hosts.iter().find(|source| !source.secondary) else {
                return;
            };
            if source.binding.validate().is_err() {
                return;
            }
            let source_dpi = GetDpiForWindow(source.binding.window());
            if source_dpi == 0 {
                return;
            }
            let target_dpi = GetDpiForWindow(host.binding.window()).max(96);
            if let Ok(mut anchor) = OVERFLOW.lock() {
                *anchor = Some(PopupAnchor {
                    taskbar: host.taskbar as usize,
                    island: host.binding.window() as usize,
                    source_island: source.binding.window() as usize,
                    process_id,
                    thread_id,
                    monitor: monitor as usize,
                    taskbar_bounds,
                    bounds: RECT {
                        left: rect.left,
                        top: rect.top,
                        right: rect.right,
                        bottom: rect.bottom,
                    },
                    work: info.rcWork,
                    source_dpi,
                    target_dpi,
                    tick: GetTickCount64(),
                    popup: 0,
                });
            }
        }
    }
    fn preferred(&self) -> Option<usize> {
        let mut point = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut point) } != 0 {
            for (index, host) in self.hosts.iter().enumerate() {
                let mut rect: RECT = unsafe { std::mem::zeroed() };
                if unsafe { GetWindowRect(host.taskbar, &mut rect) } != 0
                    && point.x >= rect.left
                    && point.x < rect.right
                    && point.y >= rect.top
                    && point.y < rect.bottom
                {
                    return Some(index);
                }
            }
        }
        self.last
            .get()
            .filter(|(_, tick)| unsafe { GetTickCount64() }.saturating_sub(*tick) < 5000)
            .map(|(i, _)| i)
    }
    fn point(&self, index: usize, point: Point) -> Result<Point, String> {
        let host = &self.hosts[index];
        host.binding.validate()?;
        let root = xaml::root(&host.root)?;
        let mut scale = 0.;
        let mut origin = POINT { x: 0, y: 0 };
        unsafe {
            check(
                (root.table::<IXamlRoot_Vtbl>().RasterizationScale)(root.raw(), &mut scale),
                "Tray scale",
            )?;
            if ClientToScreen(host.binding.window(), &mut origin) == 0 {
                return Err("无法读取托盘原点".into());
            }
        }
        if !scale.is_finite() || scale <= 0. || !point.X.is_finite() || !point.Y.is_finite() {
            return Err("托盘坐标无效".into());
        }
        Ok(Point {
            X: (origin.x as f64 + point.X as f64 * scale).round() as f32,
            Y: (origin.y as f64 + point.Y as f64 * scale).round() as f32,
        })
    }
    fn owner(&self, element: &Object) -> Result<usize, String> {
        let root = xaml::root_content(element)?;
        self.hosts
            .iter()
            .position(|h| same_object(&h.root, &root).unwrap_or(false))
            .ok_or_else(|| "非托盘元素".into())
    }
    fn rect(&self, element: &Object) -> Result<RECT, String> {
        let owner = self.owner(element)?;
        let selected = self.preferred().unwrap_or(owner);
        let host = &self.hosts[selected];
        host.binding.validate()?;
        let target = if owner == selected {
            element.clone()
        } else {
            let field = Field::DataContext.property()?;
            let model = read(element, &field)?.ok_or("托盘元素没有模型")?;
            let class = element.class_name()?;
            let mut twin = None;
            xaml::walk(host.root.clone(), |candidate, info| {
                if info.class_name == class
                    && let Some(other) = read(candidate, &field)?
                    && same_object(&other, &model)?
                {
                    twin = Some(candidate.clone());
                }
                Ok(())
            })?;
            twin.ok_or("目标屏幕没有对应图标")?
        };
        screen_bounds(&target, host.binding.window())
    }
}
fn screen_bounds(element: &Object, window: HWND) -> Result<RECT, String> {
    let rect = crate::input::bounds(element, window)?;
    Ok(RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    })
}
fn reattach(element: &Object) -> Result<(), String> {
    if element.try_query(&IID_IItemsControl)?.is_none() {
        return Ok(());
    }
    let property = Field::ItemsSource.property()?;
    if read(element, &property)?.is_none() {
        return Ok(());
    }
    let mut lease = Property::capture(element, property)?;
    lease.set_nullable(None)?;
    lease.restore()?;
    let ui = element.query(&IID_IUIElement)?;
    unsafe {
        check(
            (ui.table::<IUIElement_Vtbl>().UpdateLayout)(ui.raw()),
            "Reattach tray layout",
        )
    }
}
fn is_input(message: u32) -> bool {
    (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&message)
        || (0x0238..=0x0257).contains(&message)
        || (WM_KEYFIRST..=WM_KEYLAST).contains(&message)
        || matches!(
            message,
            WM_CONTEXTMENU
                | WM_TIMER
                | WM_MOUSEHOVER
                | WM_MOUSELEAVE
                | WM_NCMOUSEHOVER
                | WM_NCMOUSELEAVE
        )
}
pub(crate) fn check_hover_routes(
    hosts: Vec<Host>,
    drop_target: &Object,
) -> Result<&'static str, String> {
    let runtime = Runtime::new(hosts);
    // The native manager supplies its primary HWND even for a replica. The
    // target must be measured on its own root regardless of the last hover.
    runtime.last.set(Some((0, unsafe { GetTickCount64() })));
    let expected = screen_bounds(drop_target, runtime.hosts[1].binding.window())?;
    if runtime.owner(drop_target)? != 1
        || !rect_eq(
            expected,
            drag::bounds(&runtime, drop_target, runtime.hosts[0].taskbar)?,
        )
    {
        return Err("副屏托盘拖放命中区域未使用实际 XAML 根".into());
    }
    for (index, host) in runtime.hosts.iter().enumerate() {
        for event in [WM_MOUSEMOVE, WM_TIMER, WM_MOUSEHOVER, WM_MOUSELEAVE] {
            let message = MSG {
                hwnd: host.binding.window(),
                message: event,
                ..unsafe { std::mem::zeroed() }
            };
            if runtime.host(&message) != Some(index) {
                return Err(format!(
                    "原生延迟悬停路由丢失：message=0x{event:X}, target={index}"
                ));
            }
            let mapped = runtime.point(index, Point { X: 0., Y: 0. })?;
            let mut origin = POINT { x: 0, y: 0 };
            unsafe {
                if ClientToScreen(host.binding.window(), &mut origin) == 0 {
                    return Err("悬停夹具坐标无效".into());
                }
            }
            if mapped.X != origin.x as f32 || mapped.Y != origin.y as f32 {
                return Err("延迟悬停未映射到所属屏幕".into());
            }
        }
    }
    let unowned = MSG {
        message: WM_TIMER,
        ..unsafe { std::mem::zeroed() }
    };
    if runtime.host(&unowned).is_some() {
        return Err("无窗口定时器被误认成托盘悬停".into());
    }
    Ok("native_island_delayed_hover_timer_and_leave_keep_screen_coordinates")
}
static DISPATCH_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static POINT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static BOUNDS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static RECT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static POSITION_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static MENU_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static MENU_OPTIONS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static FLYOUT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static FLYOUT_OPTIONS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
unsafe extern "system" fn dispatch(message: *const MSG) -> LRESULT {
    unsafe {
        let original: unsafe extern "system" fn(*const MSG) -> LRESULT =
            std::mem::transmute(DISPATCH_ORIGINAL.load(Ordering::Acquire));
        let state = runtime();
        let selected = state
            .as_ref()
            .and_then(|r| message.as_ref().and_then(|m| r.host(m)));
        if let (Some(state), Some(index), Some(message)) = (&state, selected, message.as_ref())
            && !state.busy.replace(true)
        {
            let _ = state.arm(index, message.pt);
            state.arm_overflow(index, message);
            state.busy.set(false);
        }
        let previous = DISPATCH.with(|value| value.replace(selected));
        let raw = RAW_DISPATCH.with(|value| {
            value.replace(
                message
                    .as_ref()
                    .map(|m| (m.hwnd as u64, m.message))
                    .unwrap_or_default(),
            )
        });
        let result = original(message);
        RAW_DISPATCH.with(|value| value.set(raw));
        DISPATCH.with(|value| value.set(previous));
        result
    }
}
fn anchor_is_current(anchor: &PopupAnchor) -> bool {
    unsafe {
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(anchor.taskbar as HWND, &mut pid);
        let island = anchor.island as HWND;
        let source_island = anchor.source_island as HWND;
        let mut island_pid = 0;
        let island_tid = GetWindowThreadProcessId(island, &mut island_pid);
        let mut source_pid = 0;
        let source_tid = GetWindowThreadProcessId(source_island, &mut source_pid);
        let mut bounds: RECT = std::mem::zeroed();
        let monitor = MonitorFromWindow(anchor.taskbar as HWND, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        IsWindow(anchor.taskbar as HWND) != 0
            && IsWindow(island) != 0
            && IsWindow(source_island) != 0
            && tid == anchor.thread_id
            && island_tid == anchor.thread_id
            && source_tid == anchor.thread_id
            && pid == anchor.process_id
            && island_pid == anchor.process_id
            && source_pid == anchor.process_id
            && pid == GetCurrentProcessId()
            && crate::class_name(anchor.taskbar as HWND) == "Shell_SecondaryTrayWnd"
            && GetParent(island) == anchor.taskbar as HWND
            && monitor as usize == anchor.monitor
            && GetDpiForWindow(source_island) == anchor.source_dpi
            && GetDpiForWindow(island) == anchor.target_dpi
            && GetMonitorInfoW(monitor, &mut info) != 0
            && GetWindowRect(anchor.taskbar as HWND, &mut bounds) != 0
            && rect_eq(bounds, anchor.taskbar_bounds)
            && info.rcWork.left == anchor.work.left
            && info.rcWork.top == anchor.work.top
            && info.rcWork.right == anchor.work.right
            && info.rcWork.bottom == anchor.work.bottom
    }
}
fn rect_eq(left: RECT, right: RECT) -> bool {
    (left.left, left.top, left.right, left.bottom)
        == (right.left, right.top, right.right, right.bottom)
}
fn is_left_press(message: u32) -> bool {
    matches!(message, WM_LBUTTONDOWN | WM_POINTERDOWN)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    /// First placement after a secondary chevron press: lease the popup.
    Claim,
    /// Explorer re-runs its primary-anchored placement for the leased popup.
    Follow,
    /// Drop the lease and keep Explorer's placement.
    Release,
    Native,
}
/// Explorer shows the overflow with SetWindowPos(SWP_SHOWWINDOW) but hides it
/// with ShowWindow, so a lease can only end at the next press or placement.
/// `owned`: the anchor leases this HWND. `marked`: it carries our marker.
fn overflow_placement(
    hide: bool,
    current: bool,
    fresh: bool,
    unclaimed: bool,
    owned: bool,
    marked: bool,
    visible: bool,
) -> Placement {
    if hide {
        return if owned || marked {
            Placement::Release
        } else {
            Placement::Native
        };
    }
    if unclaimed && fresh {
        // A pending secondary press decides the next open. A marker left by
        // an earlier lease must never block it.
        return if current {
            Placement::Claim
        } else {
            Placement::Release
        };
    }
    // Explorer re-places only a visible overflow. A hidden one is being
    // reopened without a secondary press, e.g. from the primary chevron.
    if owned && marked && current && visible {
        return Placement::Follow;
    }
    if owned || marked {
        Placement::Release
    } else {
        Placement::Native
    }
}
fn pointer_is_primary(wparam: WPARAM) -> bool {
    let pointer_id = wparam as u32 & 0xffff;
    if pointer_id == 0 {
        return false;
    }
    let mut info = POINTER_INFO::default();
    unsafe {
        GetPointerInfo(pointer_id, &mut info) != 0 && info.pointerFlags & POINTER_FLAG_PRIMARY != 0
    }
}
fn request_to_physical_dpi(source_dpi: u32, target_dpi: u32, resize: bool) -> bool {
    resize && source_dpi > 0 && target_dpi > 0 && source_dpi != target_dpi
}
unsafe extern "system" fn position(
    hwnd: HWND,
    after: HWND,
    mut x: i32,
    mut y: i32,
    mut cx: i32,
    mut cy: i32,
    mut flags: u32,
) -> i32 {
    unsafe {
        let original: unsafe extern "system" fn(HWND, HWND, i32, i32, i32, i32, u32) -> i32 =
            std::mem::transmute(POSITION_ORIGINAL.load(Ordering::Acquire));
        if crate::class_name(hwnd) == "TopLevelWindowForOverflowXamlIsland" {
            let anchor = OVERFLOW.lock().ok().and_then(|state| *state);
            if let Some(mut anchor) = anchor {
                let popup_property = wide(OVERFLOW_POPUP_PROPERTY);
                let popup_tag = overflow_popup_tag();
                let marked = GetPropW(hwnd, popup_property.as_ptr()) == popup_tag;
                let owned = anchor.popup == hwnd as usize;
                let placement = overflow_placement(
                    flags & SWP_HIDEWINDOW != 0,
                    anchor_is_current(&anchor),
                    GetTickCount64().saturating_sub(anchor.tick) < OVERFLOW_CLAIM_MS,
                    anchor.popup == 0,
                    owned,
                    marked,
                    IsWindowVisible(hwnd) != 0,
                );
                let candidate = placement == Placement::Claim;
                if placement == Placement::Release {
                    if marked {
                        RemovePropW(hwnd, popup_property.as_ptr());
                    }
                    // Keep an anchor that still leases another popup.
                    if (owned || anchor.popup == 0)
                        && let Ok(mut state) = OVERFLOW.lock()
                        && state.is_some_and(|value| {
                            value.tick == anchor.tick && value.popup == anchor.popup
                        })
                    {
                        *state = None;
                    }
                } else if candidate || placement == Placement::Follow {
                    let mut current: RECT = std::mem::zeroed();
                    if GetWindowRect(hwnd, &mut current) == 0 {
                        return original(hwnd, after, x, y, cx, cy, flags);
                    }
                    let width = if flags & SWP_NOSIZE != 0 {
                        current.right - current.left
                    } else {
                        cx
                    };
                    let height = if flags & SWP_NOSIZE != 0 {
                        current.bottom - current.top
                    } else {
                        cy
                    };
                    let scale_size = request_to_physical_dpi(
                        anchor.source_dpi,
                        anchor.target_dpi,
                        flags & SWP_NOSIZE == 0 || candidate,
                    );
                    let source_dpi = if scale_size {
                        anchor.source_dpi
                    } else {
                        anchor.target_dpi
                    };
                    if let Some((left, top, width, height)) = popup_position(
                        anchor.bounds,
                        anchor.work,
                        width,
                        height,
                        source_dpi,
                        anchor.target_dpi,
                        scale_size,
                    ) {
                        if candidate && SetPropW(hwnd, popup_property.as_ptr(), popup_tag) == 0 {
                            return original(hwnd, after, x, y, cx, cy, flags);
                        }
                        x = left;
                        y = top;
                        if candidate || flags & SWP_NOSIZE == 0 {
                            cx = width;
                            cy = height;
                            flags &= !SWP_NOSIZE;
                        }
                        flags &= !SWP_NOMOVE;
                        anchor.popup = hwnd as usize;
                        if let Ok(mut state) = OVERFLOW.lock() {
                            *state = Some(anchor);
                        }
                    }
                }
            }
        }
        original(hwnd, after, x, y, cx, cy, flags)
    }
}
fn overflow_popup_tag() -> HANDLE {
    static TAG: u8 = 0;
    (&TAG as *const u8).cast_mut().cast()
}
fn popup_position(
    anchor: RECT,
    work: RECT,
    width: i32,
    height: i32,
    source_dpi: u32,
    target_dpi: u32,
    resize: bool,
) -> Option<(i32, i32, i32, i32)> {
    if width <= 0 || height <= 0 || work.right <= work.left || work.bottom <= work.top {
        return None;
    }
    let (width, height) = if resize {
        scale_popup_size(width, height, source_dpi, target_dpi)?
    } else {
        (width, height)
    };
    let x = (anchor.left + (anchor.right - anchor.left - width) / 2)
        .clamp(work.left, (work.right - width).max(work.left));
    let y = if anchor.top >= work.bottom {
        anchor.top - height - 8
    } else if anchor.bottom <= work.top {
        anchor.bottom + 8
    } else {
        anchor.top - height
    };
    Some((
        x,
        y.clamp(work.top, (work.bottom - height).max(work.top)),
        width,
        height,
    ))
}
fn scale_popup_size(
    width: i32,
    height: i32,
    source_dpi: u32,
    target_dpi: u32,
) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 || source_dpi == 0 || target_dpi == 0 {
        return None;
    }
    let scale = |value: i32| -> Option<i32> {
        let scaled = (i64::from(value) * i64::from(target_dpi) + i64::from(source_dpi / 2))
            / i64::from(source_dpi);
        i32::try_from(scaled).ok().filter(|value| *value > 0)
    };
    Some((scale(width)?, scale(height)?))
}
unsafe extern "system" fn invocation(
    this: *mut c_void,
    result: *mut Point,
    point: *const Point,
) -> *mut Point {
    unsafe {
        let original: unsafe extern "system" fn(
            *mut c_void,
            *mut Point,
            *const Point,
        ) -> *mut Point = std::mem::transmute(POINT_ORIGINAL.load(Ordering::Acquire));
        let returned = original(this, result, point);
        let native = returned.as_ref().map(|p| (p.X, p.Y));
        if let (Some(state), Some(index), Some(point), Some(result)) = (
            runtime(),
            DISPATCH.with(Cell::get),
            point.as_ref(),
            returned.as_mut(),
        ) {
            state.last.set(Some((index, GetTickCount64())));
            if state.hosts[index].secondary
                && let Ok(mapped) = state.point(index, *point)
            {
                *result = mapped;
            }
        }
        trace(
            "invocation",
            serde_json::json!({"route":DISPATCH.with(Cell::get), "native":native, "returned":returned.as_ref().map(|p| (p.X, p.Y))}),
        );
        returned
    }
}
unsafe extern "system" fn icon_bounds(
    this: *mut c_void,
    result: *mut Rect,
    rect: *const Rect,
) -> *mut Rect {
    unsafe {
        let original: unsafe extern "system" fn(*mut c_void, *mut Rect, *const Rect) -> *mut Rect =
            std::mem::transmute(BOUNDS_ORIGINAL.load(Ordering::Acquire));
        let returned = original(this, result, rect);
        let native = returned.as_ref().map(|r| (r.X, r.Y, r.Width, r.Height));
        if let (Some(state), Some(index), Some(rect), Some(result)) = (
            runtime(),
            DISPATCH.with(Cell::get),
            rect.as_ref(),
            returned.as_mut(),
        ) {
            state.last.set(Some((index, GetTickCount64())));
            if state.hosts[index].secondary
                && let (Ok(a), Ok(b)) = (
                    state.point(
                        index,
                        Point {
                            X: rect.X,
                            Y: rect.Y,
                        },
                    ),
                    state.point(
                        index,
                        Point {
                            X: rect.X + rect.Width,
                            Y: rect.Y + rect.Height,
                        },
                    ),
                )
            {
                *result = Rect {
                    X: a.X,
                    Y: a.Y,
                    Width: b.X - a.X,
                    Height: b.Y - a.Y,
                };
            }
        }
        trace(
            "bounds",
            serde_json::json!({"route":DISPATCH.with(Cell::get), "native":native, "returned":returned.as_ref().map(|r| (r.X, r.Y, r.Width, r.Height))}),
        );
        returned
    }
}
// MSVC x64 C++ free functions returning a 16-byte RECT use a hidden first
// result pointer. The original consumes its by-value FrameworkElement temp.
unsafe extern "system" fn screen_rect(
    result: *mut RECT,
    element: *const *mut c_void,
    hwnd: HWND,
) -> *mut RECT {
    unsafe {
        let retained = element
            .as_ref()
            .and_then(|raw| Object::query_borrowed(*raw, &IID_IFrameworkElement).ok());
        let original: unsafe extern "system" fn(*mut RECT, *const *mut c_void, HWND) -> *mut RECT =
            std::mem::transmute(RECT_ORIGINAL.load(Ordering::Acquire));
        let returned = original(result, element, hwnd);
        finish_screen_rect(returned, retained, None)
    }
}
// DragDropManager::ScreenRectForElement uses a hidden second result pointer
// and borrows the FrameworkElement wrapper. Some native callers leave `this`
// unspecified, so it must be forwarded without validation or dereferencing.
unsafe extern "system" fn screen_rect_borrowed(
    opaque_this: *mut c_void,
    result: *mut RECT,
    element: *const *mut c_void,
    hwnd: HWND,
) -> *mut RECT {
    unsafe {
        let retained = element
            .as_ref()
            .and_then(|raw| Object::query_borrowed(*raw, &IID_IFrameworkElement).ok());
        let original: unsafe extern "system" fn(
            *mut c_void,
            *mut RECT,
            *const *mut c_void,
            HWND,
        ) -> *mut RECT = std::mem::transmute(drag::RECT_ORIGINAL.load(Ordering::Acquire));
        let returned = original(opaque_this, result, element, hwnd);
        finish_screen_rect(returned, retained, Some(hwnd))
    }
}
unsafe fn finish_screen_rect(
    returned: *mut RECT,
    retained: Option<Object>,
    drag_window: Option<HWND>,
) -> *mut RECT {
    unsafe {
        let native = returned
            .as_ref()
            .map(|r| (r.left, r.top, r.right, r.bottom));
        if let (Some(state), Some(element), Some(result)) = (runtime(), retained, returned.as_mut())
            && let Ok(corrected) = match drag_window {
                Some(window) => drag::bounds(&state, &element, window),
                None => state.rect(&element),
            }
        {
            *result = corrected;
        }
        trace(
            "query_rect",
            serde_json::json!({"native":native, "returned":returned.as_ref().map(|r| (r.left, r.top, r.right, r.bottom))}),
        );
        returned
    }
}
fn screen_rect_entry(abi: TrayAbi, target: usize) -> Entry {
    let (detour, arguments, original) = match abi {
        TrayAbi::SystemTrayCoordinatesX64V1 => {
            (screen_rect as *const () as usize, 3, &RECT_ORIGINAL)
        }
        TrayAbi::SystemTrayDragDropBorrowedCoordinatesX64V1 => (
            screen_rect_borrowed as *const () as usize,
            4,
            &drag::RECT_ORIGINAL,
        ),
    };
    Entry {
        target,
        detour,
        original,
        arguments,
    }
}
fn shared_target(element: &Object) -> Result<bool, String> {
    let helper = factory(
        "Windows.UI.Xaml.Media.VisualTreeHelper",
        &IID_IVisualTreeHelperStatics,
    )?;
    let mut node = element.clone();
    for _ in 0..32 {
        if let Ok(fe) = node.query(&IID_IFrameworkElement) {
            let name = unsafe { fe.string(fe.table::<IFrameworkElement_Vtbl>().Name, 128)? };
            if ["MainStack", "NonActivatableStack", "ControlCenterButton"].contains(&name.as_str())
            {
                return Ok(true);
            }
        }
        let mut parent = null_mut();
        // WinRT parameters require the declared ABI interface, not merely a
        // different interface on the same COM object. Passing FrameworkElement
        // here terminates XAML with FAST_FAIL_GUARD_ICALL_CHECK_FAILURE (10).
        let dependency = node.query(&IID_IDependencyObject)?;
        unsafe {
            check(
                (helper.table::<IVisualTreeHelperStatics_Vtbl>().GetParent)(
                    helper.raw(),
                    dependency.raw(),
                    &mut parent,
                ),
                "Shared menu parent",
            )?;
        }
        if parent.is_null() {
            return Ok(false);
        }
        node = unsafe { Object::owned(parent)? };
    }
    Err("菜单祖先深度超限，无法确认原生显示安全性".into())
}
pub(crate) fn check_context_target() -> Result<Vec<&'static str>, String> {
    // A normal taskbar context menu enters the same ancestry guard, starting
    // from IFrameworkElement rather than IDependencyObject.
    let root = crate::clock::load(
        r#"<Grid xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>"#,
    )?;
    if shared_target(&root.query(&IID_IFrameworkElement)?)? {
        return Err("普通任务栏菜单目标被误识别为共享托盘菜单".into());
    }
    Ok(vec![
        "native_context_menu_framework_element_ancestry_does_not_crash",
    ])
}
pub(crate) fn check_context_limit(target: &Object) -> Result<(), String> {
    // An unmounted tree has no populated native parent chain. Verify the
    // fixture's real source attachment before asserting the bounded verdict.
    let _root = xaml::root(target)?;
    match shared_target(target) {
        Err(error) if error == "菜单祖先深度超限，无法确认原生显示安全性" => {
            Ok(())
        }
        result => Err(format!(
            "已连接的 35 层原生菜单目标未被判为无法确认：{result:?}"
        )),
    }
}
pub(crate) fn check_context_ancestry(
    target: &Object,
    shared: bool,
) -> Result<&'static str, String> {
    for interface in [
        IID_IFrameworkElement,
        windows_sys::core::IID_IUnknown,
        IID_IDependencyObject,
    ] {
        if shared_target(&target.query(&interface)?)? != shared {
            return Err("菜单祖先分类或接口规范化失败".into());
        }
        // Also exercise the general tree reader with each caller interface.
        xaml::walk(target.query(&interface)?, |_, _| Ok(()))?;
    }
    Ok(if shared {
        "native_shared_menu_ancestor_accepts_framework_dependency_and_identity_interfaces"
    } else {
        "native_ordinary_taskbar_menu_nested_target_is_not_redirected"
    })
}
pub(crate) fn copied_root<'a>(
    root: &Object,
    copies: impl Iterator<Item = &'a Object>,
) -> Result<bool, String> {
    for copy in copies {
        if same_object(root, copy)? {
            return Ok(true);
        }
    }
    Ok(false)
}
fn rejected_show(error: &str) -> i32 {
    trace(
        "menu_suppressed",
        serde_json::json!({"error": error.chars().take(600).collect::<String>()}),
    );
    // No native ShowAt ran. Keep the established no-op HRESULT rather than
    // introducing an unchecked WinRT exception at a shell call site.
    S_OK
}
unsafe fn show_proxy(proxy: &Object, target: *mut c_void, options: Option<*mut c_void>) -> i32 {
    let base = match proxy.query(if options.is_some() {
        &IID_IFlyoutBase5
    } else {
        &IID_IFlyoutBase
    }) {
        Ok(base) => base,
        Err(error) => return rejected_show(&error),
    };
    unsafe {
        match options {
            Some(options) => {
                (base.table::<IFlyoutBase5_Vtbl>().ShowAt)(base.raw(), target, options)
            }
            None => (base.table::<IFlyoutBase_Vtbl>().ShowAt)(base.raw(), target),
        }
    }
}
unsafe fn show(
    original: &AtomicUsize,
    this: *mut c_void,
    target: *mut c_void,
    options: Option<*mut c_void>,
) -> i32 {
    unsafe {
        let call = || {
            if let Some(options) = options {
                let original: unsafe extern "system" fn(
                    *mut c_void,
                    *mut c_void,
                    *mut c_void,
                ) -> i32 = std::mem::transmute(original.load(Ordering::Acquire));
                original(this, target, options)
            } else {
                let original: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
                    std::mem::transmute(original.load(Ordering::Acquire));
                original(this, target)
            }
        };
        // Menu hooks outlive a session. A stopped adapter must not query or
        // redirect system menus, including callbacks from its former proxies.
        let Some(active) = runtime() else {
            return call();
        };
        let Ok(element) = Object::query_borrowed(target, &IID_IFrameworkElement) else {
            return call();
        };
        match shared_target(&element) {
            Ok(false) => return call(),
            Err(error) => return rejected_show(&error),
            Ok(true) => {}
        }
        let prepared = prepare_menus(|| {
            let menu = Object::query_borrowed(this, &IID_IFlyoutBase)?;
            let root = xaml::root(&element)?;
            let copied = copied_root(
                &root,
                active
                    .hosts
                    .iter()
                    .filter(|host| host.secondary)
                    .map(|host| &host.root),
            )?;
            if !active.active.get() {
                return Err("菜单会话已停止".into());
            }
            Ok((menu, root, copied))
        });
        match prepared {
            Ok(None) => call(),
            Ok(Some(proxy)) => show_proxy(&proxy, target, options),
            // Never let a known cross-island menu reach the crashing native call.
            Err(error) => rejected_show(&error),
        }
    }
}
unsafe extern "system" fn menu(this: *mut c_void, target: *mut c_void) -> i32 {
    unsafe { show(&MENU_ORIGINAL, this, target, None) }
}
unsafe extern "system" fn menu_options(
    this: *mut c_void,
    target: *mut c_void,
    options: *mut c_void,
) -> i32 {
    unsafe { show(&MENU_OPTIONS_ORIGINAL, this, target, Some(options)) }
}
unsafe extern "system" fn flyout(this: *mut c_void, target: *mut c_void) -> i32 {
    unsafe { show(&FLYOUT_ORIGINAL, this, target, None) }
}
unsafe extern "system" fn flyout_options(
    this: *mut c_void,
    target: *mut c_void,
    options: *mut c_void,
) -> i32 {
    unsafe { show(&FLYOUT_OPTIONS_ORIGINAL, this, target, Some(options)) }
}
pub(crate) fn install(
    tray: &litetray_adapter_protocol::compatibility::ResolvedTray,
) -> Result<(), String> {
    // Every new session must still match the same disk and loaded image.
    // Only the first installation checks unpatched function prefixes below.
    unsafe {
        crate::compatibility::loaded(&tray.module)?;
    }
    static INSTALLED: OnceLock<Result<String, String>> = OnceLock::new();
    let installed = INSTALLED.get_or_init(|| unsafe {
        let (addresses, drag_addresses) = crate::tray_symbols::resolve(tray)?;
        let user32 = GetModuleHandleW(crate::wide("user32.dll").as_ptr());
        let dispatch_address = GetProcAddress(user32, c"DispatchMessageW".as_ptr().cast()).ok_or("DispatchMessageW 不可用")? as usize;
        let mut entries = vec![
            Entry { target: dispatch_address, detour: dispatch as *const () as usize, original: &DISPATCH_ORIGINAL, arguments: 1 },
            Entry { target: addresses[0], detour: invocation as *const () as usize, original: &POINT_ORIGINAL, arguments: 3 },
            Entry { target: addresses[1], detour: icon_bounds as *const () as usize, original: &BOUNDS_ORIGINAL, arguments: 3 },
            screen_rect_entry(tray.abi, addresses[2]),
            Entry { target: GetProcAddress(user32, c"SetWindowPos".as_ptr().cast()).ok_or("SetWindowPos 不可用")? as usize, detour: position as *const () as usize, original: &POSITION_ORIGINAL, arguments: 7 },
        ];
        if let Some(addresses) = drag_addresses {
            drag::add_entries(&mut entries, addresses)?;
        }
        let transient_count = entries.len();
        for (markup, regular, options, old, old_options) in [
            (r#"<MenuFlyout xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>"#, menu as *const () as usize, menu_options as *const () as usize, &MENU_ORIGINAL, &MENU_OPTIONS_ORIGINAL),
            (r#"<Flyout xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"/>"#, flyout as *const () as usize, flyout_options as *const () as usize, &FLYOUT_ORIGINAL, &FLYOUT_OPTIONS_ORIGINAL),
        ] {
            let object = crate::clock::load(markup)?;
            let base = object.query(&IID_IFlyoutBase)?;
            let base5 = object.query(&IID_IFlyoutBase5)?;
            entries.push(Entry { target: base.table::<IFlyoutBase_Vtbl>().ShowAt as usize, detour: regular, original: old, arguments: 2 });
            entries.push(Entry { target: base5.table::<IFlyoutBase5_Vtbl>().ShowAt as usize, detour: options, original: old_options, arguments: 3 });
        }
            hooks::install(&entries, transient_count)?;
            Ok(tray.module.sha256.clone())
    }).as_ref().map_err(Clone::clone)?;
    if *installed != tray.module.sha256 {
        return Err("托盘钩子已绑定其他兼容资料，拒绝混用布局".into());
    }
    Ok(())
}
#[cfg(test)]
#[path = "tray_interaction_checks.rs"]
mod checks;
#[path = "tray_flyout_options_checks.rs"]
mod flyout_options_checks;
pub(crate) use flyout_options_checks::run as check_proxy_options;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overflow_anchors_to_clicked_monitor_and_clamps_to_its_work_area() {
        let anchor = RECT {
            left: 6000,
            top: 1540,
            right: 6040,
            bottom: 1600,
        };
        let work = RECT {
            left: 3840,
            top: 0,
            right: 6400,
            bottom: 1540,
        };
        assert_eq!(
            popup_position(anchor, work, 300, 240, 144, 144, true),
            Some((5870, 1292, 300, 240))
        );
        let anchor = RECT {
            left: -50,
            top: 1040,
            right: -10,
            bottom: 1080,
        };
        let work = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        assert_eq!(
            popup_position(anchor, work, 300, 240, 120, 120, true),
            Some((-300, 792, 300, 240))
        );
        assert_eq!(popup_position(anchor, work, 0, 240, 120, 144, true), None);
    }

    #[test]
    fn overflow_popup_scales_to_the_clicked_monitors_dpi() {
        let anchor = RECT {
            left: 4700,
            top: 1035,
            right: 4779,
            bottom: 1067,
        };
        let work = RECT {
            left: 3072,
            top: 0,
            right: 4779,
            bottom: 1035,
        };
        assert_eq!(
            popup_position(anchor, work, 350, 643, 120, 144, true),
            Some((4359, 255, 420, 772))
        );
        assert_eq!(
            popup_position(anchor, work, 420, 772, 120, 144, false),
            Some((4359, 255, 420, 772))
        );
        assert_eq!(scale_popup_size(350, 643, 120, 144), Some((420, 772)));
        assert_eq!(scale_popup_size(350, 643, 144, 144), Some((350, 643)));
        assert_eq!(scale_popup_size(350, 643, 0, 144), None);
    }

    #[test]
    fn overflow_presses_are_left_button_or_pointer_down() {
        assert!(is_left_press(WM_LBUTTONDOWN));
        assert!(is_left_press(WM_POINTERDOWN));
        for message in [WM_RBUTTONDOWN, WM_LBUTTONUP, WM_KEYDOWN, WM_MOUSEMOVE] {
            assert!(!is_left_press(message));
        }
    }

    // Arguments: hide, current, fresh, unclaimed, owned, marked, visible.
    #[test]
    fn overflow_claim_ignores_a_marker_left_by_an_earlier_lease() {
        use Placement::*;
        // Usual open: Explorer shows the hidden popup with SWP_SHOWWINDOW.
        assert_eq!(
            overflow_placement(false, true, true, true, false, false, false),
            Claim
        );
        // A display change left the marker behind. The next press still wins.
        assert_eq!(
            overflow_placement(false, true, true, true, false, true, false),
            Claim
        );
        assert_eq!(
            overflow_placement(false, true, true, true, false, true, true),
            Claim
        );
        assert_eq!(
            overflow_placement(false, false, true, true, false, true, false),
            Release
        );
        assert_eq!(
            overflow_placement(false, false, true, true, false, false, false),
            Release
        );
    }

    #[test]
    fn overflow_lease_follows_explorer_only_while_visible() {
        use Placement::*;
        // Content resize while the leased popup stays open.
        assert_eq!(
            overflow_placement(false, true, false, false, true, true, true),
            Follow
        );
        // Explorer re-places only a visible overflow. A hidden leased popup
        // is reopening without a secondary press, e.g. the primary chevron.
        assert_eq!(
            overflow_placement(false, true, false, false, true, true, false),
            Release
        );
        assert_eq!(
            overflow_placement(false, true, true, false, true, true, false),
            Release
        );
        assert_eq!(
            overflow_placement(false, false, false, false, true, true, true),
            Release
        );
        // An owned HWND without the marker may have been recycled.
        assert_eq!(
            overflow_placement(false, true, false, false, true, false, true),
            Release
        );
    }

    #[test]
    fn overflow_hide_and_unrelated_windows_keep_native_placement() {
        use Placement::*;
        assert_eq!(
            overflow_placement(true, true, true, false, true, true, true),
            Release
        );
        assert_eq!(
            overflow_placement(true, true, true, true, false, false, false),
            Native
        );
        assert_eq!(
            overflow_placement(false, true, false, false, false, false, true),
            Native
        );
        assert_eq!(
            overflow_placement(false, true, false, true, false, false, false),
            Native
        );
        assert_eq!(
            overflow_placement(false, true, false, true, false, true, false),
            Release
        );
    }

    #[test]
    fn overflow_lease_is_released_after_its_display_changed() {
        let popup = unsafe {
            CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("LiteTray overflow lease").as_ptr(),
                WS_POPUP,
                0,
                0,
                32,
                32,
                null_mut(),
                null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        assert!(!popup.is_null());
        let property = wide(OVERFLOW_POPUP_PROPERTY);
        unsafe {
            assert_ne!(SetPropW(popup, property.as_ptr(), overflow_popup_tag()), 0);
        }
        // Taskbar 0 is never a live window, so this anchor is not current.
        let stale = PopupAnchor {
            taskbar: 0,
            island: 0,
            source_island: 0,
            process_id: unsafe { GetCurrentProcessId() },
            thread_id: 0,
            monitor: 0,
            taskbar_bounds: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            bounds: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            work: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            source_dpi: 96,
            target_dpi: 96,
            tick: 0,
            popup: popup as usize,
        };
        assert!(!anchor_is_current(&stale));
        *OVERFLOW.lock().unwrap() = Some(stale);
        clear_overflow();
        let remaining = unsafe { GetPropW(popup, property.as_ptr()) };
        unsafe {
            DestroyWindow(popup);
        }
        assert!(OVERFLOW.lock().unwrap().is_none());
        assert!(remaining.is_null(), "stale lease kept its popup marker");
    }

    #[test]
    fn overflow_resizes_only_when_dpi_coordinates_differ() {
        assert!(request_to_physical_dpi(120, 144, true));
        assert!(!request_to_physical_dpi(144, 144, true));
        assert!(!request_to_physical_dpi(120, 144, false));
        assert!(!request_to_physical_dpi(0, 144, true));
    }
}
