//! UI-thread clock windows for the classic taskbar and the desktop fallback.
pub(super) mod classic;
use super::*;
use chronotray::platform::{classic_clock, volume};
use litetray_adapter_protocol::activation::{Input, Options};
use litetray_adapter_protocol::clock::{Alignment, Frame, Style};
use std::collections::hash_map::Entry;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

const CLASS: &str = "LiteTray.DesktopClock.1";
pub(super) const ACTIVATE: u32 = WM_APP + 40;
pub(super) const PREPARED: u32 = WM_APP + 41;
const CHECK_FOREGROUND: usize = 1;
const RESERVATION_RETRY: Duration = Duration::from_secs(10);

thread_local! {
    static CLASSIC_CLOCKS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

struct ZOrderWatcher {
    explorer_pid: u32,
    hooks: Vec<HWINEVENTHOOK>,
}

impl ZOrderWatcher {
    unsafe fn install(explorer_pid: u32) -> Self {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = Vec::with_capacity(3);
        unsafe {
            for (min, max, pid) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0),
                (EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, 0),
                (
                    EVENT_SYSTEM_CAPTURESTART,
                    EVENT_SYSTEM_CAPTUREEND,
                    explorer_pid,
                ),
            ] {
                if min == EVENT_SYSTEM_CAPTURESTART && pid == 0 {
                    continue;
                }
                let hook =
                    SetWinEventHook(min, max, null_mut(), Some(zorder_event_proc), pid, 0, flags);
                if !hook.is_null() {
                    hooks.push(hook);
                }
            }
        }
        Self {
            explorer_pid,
            hooks,
        }
    }
}

impl Drop for ZOrderWatcher {
    fn drop(&mut self) {
        for hook in self.hooks.drain(..) {
            if !hook.is_null() {
                unsafe {
                    UnhookWinEvent(hook);
                }
            }
        }
    }
}

unsafe extern "system" fn zorder_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_OBJECT_REORDER {
        if id_child != 0 || !matches!(id_object, OBJID_WINDOW | OBJID_CLIENT) {
            return;
        }
        let desktop = unsafe { GetDesktopWindow() };
        if !hwnd.is_null() && hwnd != desktop {
            let is_bar = CLASSIC_CLOCKS
                .try_with(|list| {
                    list.try_borrow().ok().is_some_and(|v| {
                        v.iter().any(|&clock| unsafe {
                            let ptr = GetWindowLongPtrW(clock, GWLP_USERDATA)
                                as *const RefCell<ClockState>;
                            !ptr.is_null()
                                && (*ptr)
                                    .try_borrow()
                                    .ok()
                                    .is_some_and(|s| s.slot.is_some_and(|slot| slot.owns_bar(hwnd)))
                        })
                    })
                })
                .unwrap_or(false);
            if !is_bar {
                return;
            }
        }
    }
    let hwnds = CLASSIC_CLOCKS
        .try_with(|list| list.try_borrow().ok().map(|v| v.clone()))
        .ok()
        .flatten();
    let Some(hwnds) = hwnds else {
        return;
    };
    for clock_hwnd in hwnds {
        unsafe {
            if IsWindow(clock_hwnd) == 0 {
                continue;
            }
            let ptr = GetWindowLongPtrW(clock_hwnd, GWLP_USERDATA) as *const RefCell<ClockState>;
            if ptr.is_null() {
                continue;
            }
            let target = (*ptr).try_borrow().ok().and_then(|state| {
                state
                    .frame
                    .is_some()
                    .then_some(state.slot.map(|slot| (slot, state.display)))
                    .flatten()
            });
            if let Some((slot, display)) = target {
                slot.follow(clock_hwnd, display);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct DesktopClocks {
    windows: HashMap<String, ClockWindow>,
    classic: bool,
    pub(super) build: u32,
    requested: usize,
    pub(super) tray_displays: usize,
    pub(super) tray_vertical_displays: usize,
    pub(super) tray_native: usize,
    pub(super) tray_external_managed: usize,
    pub(super) tray_active: usize,
    reservation: Option<classic_clock::Reservation>,
    reservation_error: Option<String>,
    safety_paused: bool,
    manual_retry: bool,
    pending_prepare: Option<(
        bool,
        mpsc::Receiver<Result<classic_clock::PreparedConnect, String>>,
    )>,
    next_reservation_retry: Option<Instant>,
    zorder_watcher: Option<ZOrderWatcher>,
}

impl DesktopClocks {
    pub(super) fn new(classic: bool, build: u32) -> Self {
        Self {
            classic,
            build,
            ..Default::default()
        }
    }

    pub(super) fn partial(&self) -> bool {
        self.windows.len() < self.requested
    }

    pub(super) fn width_reserved(&self) -> bool {
        self.reservation
            .as_ref()
            .is_some_and(classic_clock::Reservation::alive)
    }

    pub(super) fn safety_paused(&self) -> bool {
        self.safety_paused
    }

    pub(super) fn reservation_error(&self) -> Option<&str> {
        self.reservation_error.as_deref()
    }

    pub(super) fn heartbeat_handle(&self) -> Option<classic_clock::HeartbeatHandle> {
        self.reservation
            .as_ref()
            .map(classic_clock::Reservation::heartbeat_handle)
    }

    pub(super) fn reset_retry(&mut self, retry_safety: bool) {
        self.next_reservation_retry = None;
        self.reservation_error = None;
        self.pending_prepare = None;
        if retry_safety {
            self.safety_paused = false;
            self.manual_retry = true;
        }
    }

    pub(super) fn force_repaint(&self) {
        for window in self.windows.values() {
            unsafe {
                let mut state = window.state.borrow_mut();
                if let Some(slot) = state.slot
                    && let Some(surface) = slot.sample_surface(state.display)
                {
                    state.surface = Some(surface);
                }
                drop(state);
                if IsWindowVisible(window.hwnd) != 0 {
                    InvalidateRect(window.hwnd, null(), 0);
                }
            }
        }
    }

    pub(super) fn classic_status(&self, enabled: bool) -> &'static str {
        if !enabled {
            "启用后在系统时钟位置显示，支持自动与自定义宽度。"
        } else if self.is_empty() {
            "未找到时钟，请检查显示范围和系统时钟开关。"
        } else if self.partial() {
            "部分屏幕未找到系统时钟，请检查任务栏设置。"
        } else if self.safety_paused {
            "经典任务栏宽度预留已暂停保护，点击重新应用可重试。"
        } else if self.width_reserved() {
            "经典任务栏时钟运行中，已支持自动与自定义宽度。"
        } else {
            "经典任务栏时钟运行中，悬停可查看完整内容。"
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.zorder_watcher = None;
        self.reservation.take();
        self.pending_prepare = None;
        self.next_reservation_retry = None;
        self.windows.clear();
        self.requested = 0;
        self.tray_displays = 0;
        self.tray_vertical_displays = 0;
        self.tray_native = 0;
        self.tray_external_managed = 0;
        self.tray_active = 0;
    }

    fn sync_zorder_watcher(&mut self) {
        let hwnds: Vec<HWND> = if self.classic {
            self.windows.values().map(|w| w.hwnd).collect()
        } else {
            Vec::new()
        };
        let _ = CLASSIC_CLOCKS.try_with(|list| {
            if let Ok(mut list) = list.try_borrow_mut() {
                *list = hwnds.clone();
            }
        });
        if hwnds.is_empty() {
            self.zorder_watcher = None;
            return;
        }
        let mut explorer_pid = 0;
        unsafe {
            let shell = GetShellWindow();
            if !shell.is_null() {
                GetWindowThreadProcessId(shell, &mut explorer_pid);
            }
        }
        if self
            .zorder_watcher
            .as_ref()
            .is_none_or(|watcher| watcher.explorer_pid != explorer_pid)
        {
            self.zorder_watcher = Some(unsafe { ZOrderWatcher::install(explorer_pid) });
        }
    }

    pub(super) fn anchor_with_edge(
        &self,
        sender: HWND,
    ) -> Option<(popup::Rect, Option<popup::Edge>)> {
        let window = self.windows.values().find(|window| window.hwnd == sender)?;
        let rect = window_bounds(window.hwnd)?;
        let edge = {
            let state = window.state.borrow();
            state.slot.and_then(|slot| slot.edge(state.display))
        };
        Some((rect, edge))
    }

    #[cfg(test)]
    pub(super) fn anchor(&self, sender: HWND) -> Option<popup::Rect> {
        self.anchor_with_edge(sender).map(|(rect, _)| rect)
    }

    pub(super) unsafe fn sync(
        &mut self,
        owner: HWND,
        config: &config::Config,
        monitors: &monitors::Snapshot,
        frame: &Frame,
        now: chrono::DateTime<Local>,
        dark: bool,
    ) -> Result<(), String> {
        frame.validate()?;
        let selected = monitors::resolve(&config.tray, monitors);
        let mirror = self.classic && config.tray.enabled && config.tray.show_icons;
        let show_clock = !self.classic || config.tray.clock_enabled;
        self.tray_displays = 0;
        self.tray_vertical_displays = 0;
        self.tray_native = 0;
        self.tray_external_managed = 0;
        self.tray_active = 0;
        self.requested = if show_clock {
            selected.devices.len() + selected.pending.len()
        } else {
            0
        };
        let bars = if self.classic {
            diagnostics::discover_taskbars().inspect_err(|_| {
                self.reservation.take();
                self.pending_prepare = None;
                self.windows.clear();
            })?
        } else {
            Vec::new()
        };
        let options = Options {
            calendar: !self.classic || config.clock.click_action == ClickAction::CalendarWeather,
            volume_scroll: config.clock.volume_scroll,
            volume_mute: config.clock.volume_mute,
        };
        self.windows.retain(|device, _| {
            show_clock
                && selected
                    .devices
                    .iter()
                    .any(|id| monitors::same_id(device, id))
        });
        let reserved_now = self.width_reserved();
        let mut classic_entries = Vec::new();
        let mut compact = None;
        for device in selected.devices {
            let Some(display) = monitors
                .displays
                .iter()
                .find(|m| monitors::same_id(&m.device, &device))
            else {
                continue;
            };
            let key = device.to_ascii_lowercase();
            let slot = bars
                .iter()
                .find(|bar| {
                    bar.display_device
                        .as_ref()
                        .is_some_and(|id| monitors::same_id(id, &device))
                })
                .and_then(classic::Slot::find);
            let horizontal = slot.is_some_and(classic::Slot::is_horizontal);
            if mirror
                && !display.primary
                && let Some(slot) = slot
            {
                if !horizontal {
                    self.tray_vertical_displays += 1;
                } else if slot.has_native_tray() {
                    self.tray_native += 1;
                } else if slot.uses_tray_notify() {
                    self.tray_external_managed += 1;
                } else {
                    self.tray_displays += 1;
                }
            }
            if self.classic && slot.is_none() {
                self.windows.remove(&key);
                continue;
            }
            if !show_clock {
                if let Some(slot) = slot.filter(|s| s.wants_mirror(mirror) && horizontal) {
                    classic_entries.push((slot, 0, null_mut(), display.rect));
                }
                continue;
            }
            let window = match self.windows.entry(key) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    entry.insert(unsafe { ClockWindow::create(owner, display)? })
                }
            };
            // Render the compact template only when we do not currently hold a live
            // width reservation (or on vertical taskbars), avoiding periodic 10s flicker.
            let display_frame = if self.classic && (!horizontal || !reserved_now) {
                compact.get_or_insert_with(|| classic::compact_frame(frame, &config.clock, now))
            } else {
                frame
            };
            let desired =
                unsafe { window.update(display_frame, frame, dark, display, options, slot)? };
            if let Some(slot) = slot.filter(|_| horizontal && desired > 0) {
                classic_entries.push((slot, desired, window.hwnd, display.rect));
            }
        }
        self.sync_classic_reservation(owner, &classic_entries, frame.style.width > 0, mirror);
        self.sync_zorder_watcher();
        if mirror && self.width_reserved() {
            self.tray_active = classic_entries
                .iter()
                .filter(|(slot, ..)| slot.has_mirror())
                .count();
        }
        Ok(())
    }

    fn sync_classic_reservation(
        &mut self,
        owner: HWND,
        entries: &[(classic::Slot, u32, HWND, [i32; 4])],
        fixed_width: bool,
        mirror: bool,
    ) {
        if entries.is_empty() {
            self.reservation.take();
            self.pending_prepare = None;
            return;
        }
        let clock_targets: Vec<(u64, bool)> = entries
            .iter()
            .map(|(s, _, _, _)| (s.clock_handle(), s.wants_mirror(mirror)))
            .collect();
        if let Some(reservation) = self.reservation.as_mut() {
            if reservation.matches_clocks(&clock_targets) {
                let widths: Vec<(u64, u32)> = entries
                    .iter()
                    .map(|(s, w, _, _)| {
                        let handle = s.clock_handle();
                        let current = reservation.current_width(handle).unwrap_or(0);
                        (
                            handle,
                            classic::stabilize_auto_width(current, *w, fixed_width),
                        )
                    })
                    .collect();
                match reservation.update_widths(&widths) {
                    Ok(true) => {
                        for &(slot, _, hwnd, screen) in entries {
                            if !hwnd.is_null() {
                                slot.follow(hwnd, screen);
                            }
                        }
                        return;
                    }
                    Ok(false) => return,
                    Err(error) => {
                        chronotray::event_log::record("classic width update", &error);
                        self.reservation_error = Some(error);
                        self.reservation.take();
                        self.next_reservation_retry = Some(Instant::now() + RESERVATION_RETRY);
                        return;
                    }
                }
            }
            self.reservation.take();
        }
        if let Some((pending_mirror, receiver)) = self.pending_prepare.take() {
            match receiver.try_recv() {
                Ok(Ok(prepared)) => {
                    if pending_mirror == mirror && prepared.mirror_icons == mirror {
                        let targets = entries
                            .iter()
                            .map(|(slot, width, _, _)| slot.target(*width, mirror))
                            .collect();
                        match classic_clock::Reservation::connect(targets, prepared) {
                            Ok(reservation) => {
                                self.reservation = Some(reservation);
                                self.reservation_error = None;
                                self.safety_paused = false;
                                self.next_reservation_retry = None;
                                for &(slot, _, hwnd, screen) in entries {
                                    if !hwnd.is_null() {
                                        slot.follow(hwnd, screen);
                                    }
                                }
                                return;
                            }
                            Err(error) => {
                                chronotray::event_log::record("classic width reservation", &error);
                                self.reservation_error = Some(error);
                                self.next_reservation_retry =
                                    Some(Instant::now() + RESERVATION_RETRY);
                                return;
                            }
                        }
                    }
                    // Configuration changed while preparing; drop unused permit and re-prepare.
                }
                Ok(Err(error)) => {
                    chronotray::event_log::record("classic width preflight", &error);
                    if error.contains("已跨重启暂停")
                        || error.contains("已暂停")
                        || error.contains("需显式重试")
                    {
                        self.safety_paused = true;
                    } else {
                        self.next_reservation_retry = Some(Instant::now() + RESERVATION_RETRY);
                    }
                    self.reservation_error = Some(error);
                    return;
                }
                Err(TryRecvError::Empty) => {
                    if pending_mirror == mirror {
                        self.pending_prepare = Some((pending_mirror, receiver));
                        return;
                    }
                    // Mirror preference changed while worker was in flight; let worker
                    // exit cleanly and start a fresh preparation below.
                }
                Err(TryRecvError::Disconnected) => {
                    self.next_reservation_retry = Some(Instant::now() + RESERVATION_RETRY);
                    return;
                }
            }
        }
        if self.safety_paused
            || self
                .next_reservation_retry
                .is_some_and(|until| Instant::now() < until)
        {
            return;
        }
        let build = self.build;
        let retry = std::mem::take(&mut self.manual_retry);
        let owner_addr = owner as usize;
        let (tx, rx) = mpsc::channel();
        self.pending_prepare = Some((mirror, rx));
        std::thread::spawn(move || {
            let result = classic_clock::prepare_connect(build, mirror, retry);
            if tx.send(result).is_ok() && owner_addr != 0 {
                unsafe {
                    PostMessageW(owner_addr as HWND, PREPARED, 0, 0);
                }
            }
        });
    }
}

struct ClockWindow {
    hwnd: HWND,
    // The window procedure borrows this stable allocation. Drop destroys the
    // window synchronously, before releasing its data or selected fonts.
    state: Box<RefCell<ClockState>>,
}

impl Drop for ClockWindow {
    fn drop(&mut self) {
        let hwnd = self.hwnd;
        let _ = CLASSIC_CLOCKS.try_with(|list| {
            if let Ok(mut list) = list.try_borrow_mut() {
                list.retain(|&item| item != hwnd);
            }
        });
        self.state.get_mut().tips.take();
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

impl ClockWindow {
    unsafe fn create(owner: HWND, display: &monitors::Display) -> Result<Self, String> {
        unsafe {
            let class = wide(CLASS);
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(clock_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_HAND),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("注册独立时钟窗口失败（{}）", GetLastError()));
            }
            // The tool remains visible when settings are minimized. Normal
            // maximized windows stay below it and it has no taskbar button.
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class.as_ptr(),
                null(),
                WS_POPUP,
                display.work[0],
                display.work[1],
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(format!("创建独立时钟窗口失败（{}）", GetLastError()));
            }
            let state = Box::new(RefCell::new(ClockState {
                owner,
                slot: None,
                tips: None,
                display: display.rect,
                options: Options::default(),
                frame: None,
                fonts: None,
                dark: false,
                surface: None,
                hovered: false,
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&raw const *state) as isize);
            let window = Self { hwnd, state };
            // Visibility must track app switches even when the clock format
            // updates only once a minute. DestroyWindow removes this timer.
            if SetTimer(hwnd, CHECK_FOREGROUND, 250, None) == 0 {
                return Err("无法启动独立时钟全屏检测".into());
            }
            Ok(window)
        }
    }

    unsafe fn update(
        &self,
        frame: &Frame,
        desired_frame: &Frame,
        dark: bool,
        display: &monitors::Display,
        options: Options,
        slot: Option<classic::Slot>,
    ) -> Result<u32, String> {
        unsafe {
            let work = display.work;
            let monitor = MonitorFromPoint(
                POINT {
                    x: work[0],
                    y: work[1],
                },
                MONITOR_DEFAULTTONEAREST,
            );
            let (mut dpi, mut dpi_y) = (96, 96);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) < 0 {
                dpi = GetDpiForWindow(self.hwnd).max(96);
            }
            let sampled_surface = slot.and_then(|s| s.sample_surface(display.rect));
            let mut state = self.state.borrow_mut();
            state.display = display.rect;
            state.slot = slot;
            state.options = options;
            let metrics_changed = state
                .frame
                .as_ref()
                .is_none_or(|old| old.style != frame.style)
                || state.fonts.as_ref().is_none_or(|fonts| fonts.dpi != dpi);
            let text_changed = state
                .frame
                .as_ref()
                .is_none_or(|old| old.text != frame.text);
            if metrics_changed {
                state.fonts = Some(ClockFonts::new(&frame.style, dpi));
            }
            let mut desired_measured = None;
            if metrics_changed || text_changed || !std::ptr::eq(frame, desired_frame) {
                let dc = GetDC(self.hwnd);
                if dc.is_null() {
                    return Err("无法测量独立时钟".into());
                }
                if metrics_changed || text_changed {
                    state.fonts.as_mut().unwrap().measure(dc, frame);
                }
                if !std::ptr::eq(frame, desired_frame) {
                    desired_measured = Some(
                        state
                            .fonts
                            .as_ref()
                            .unwrap()
                            .measure_width(dc, desired_frame),
                    );
                }
                ReleaseDC(self.hwnd, dc);
            }
            let surface_changed = sampled_surface.is_some() && state.surface != sampled_surface;
            if surface_changed {
                state.surface = sampled_surface;
            }
            let repaint = metrics_changed || text_changed || state.dark != dark || surface_changed;
            if repaint {
                state.frame = Some(frame.clone());
                state.dark = dark;
            }
            let desired = if let Some(slot) = slot {
                let measured =
                    desired_measured.unwrap_or_else(|| state.fonts.as_ref().map_or(0, |f| f.width));
                let bar_width = display.rect[2] - display.rect[0];
                classic::desired_width(
                    measured,
                    desired_frame.style.width,
                    dpi,
                    bar_width,
                    slot.is_horizontal(),
                )
            } else {
                0
            };
            drop(state);
            // Setting a title and moving a window synchronously dispatch
            // messages. The paint state must be ready before either call.
            if text_changed {
                let title = [frame.text.top.as_str(), frame.text.bottom.as_str()]
                    .into_iter()
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\r\n");
                SetWindowTextW(self.hwnd, wide(&title).as_ptr());
                if slot.is_some() {
                    let label = frame
                        .text
                        .tooltip
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&title);
                    let previous = self.state.borrow_mut().tips.take();
                    let mut tips = previous.unwrap_or_else(|| icons::Tips::new(self.hwnd));
                    tips.set_label(self.hwnd, label);
                    self.state.borrow_mut().tips = Some(tips);
                }
            }
            if repaint {
                InvalidateRect(self.hwnd, null(), 0);
                if surface_changed && slot.is_some() {
                    UpdateWindow(self.hwnd);
                }
            }
            if let Some(slot) = slot {
                slot.follow(self.hwnd, display.rect);
                return Ok(desired);
            }
            let rect = {
                let state = self.state.borrow();
                let fonts = state.fonts.as_ref().unwrap();
                let height = fonts.heights.iter().sum::<i32>() + pixels(8, dpi);
                corner_rect(work, fonts.width, height, dpi)?
            };
            if window_bounds(self.hwnd) != Some(rect) {
                if SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ) == 0
                {
                    return Err(format!("定位独立时钟失败（{}）", GetLastError()));
                }
                InvalidateRect(self.hwnd, null(), 0);
            }
            update_visibility(self.hwnd, display.rect, GetForegroundWindow());
            Ok(0)
        }
    }
}

fn pixels(dip: i32, dpi: u32) -> i32 {
    (dip * dpi as i32 + 48) / 96
}

fn corner_rect(
    [left, top, right, bottom]: [i32; 4],
    width: i32,
    height: i32,
    dpi: u32,
) -> Result<popup::Rect, String> {
    let area = popup::Rect {
        left,
        top,
        right,
        bottom,
    };
    area.validate()?;
    let margin = pixels(4, dpi)
        .min((right - left) / 4)
        .min((bottom - top) / 4);
    let w = width.clamp(1, right - left - margin);
    let h = height.clamp(1, bottom - top - margin);
    Ok(popup::Rect {
        left: right - margin - w,
        top: bottom - margin - h,
        right: right - margin,
        bottom: bottom - margin,
    })
}

struct ClockState {
    owner: HWND,
    slot: Option<classic::Slot>,
    tips: Option<icons::Tips>,
    display: [i32; 4],
    options: Options,
    frame: Option<Frame>,
    fonts: Option<ClockFonts>,
    dark: bool,
    surface: Option<u32>,
    hovered: bool,
}

fn window_bounds(hwnd: HWND) -> Option<popup::Rect> {
    let mut r = RECT::default();
    unsafe {
        (GetWindowRect(hwnd, &mut r) != 0).then_some(popup::Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    }
}

fn volume_input(msg: u32, w: WPARAM, options: Options) -> Option<Input> {
    let input = match msg {
        WM_MOUSEWHEEL => Input::VolumeWheel(i32::from((w >> 16) as i16)),
        WM_MBUTTONUP => Input::VolumeMute,
        _ => return None,
    };
    options.allows(input).then_some(input)
}

unsafe fn update_visibility(hwnd: HWND, screen: [i32; 4], foreground: HWND) {
    unsafe {
        let visible = !fullscreen_covers(foreground, screen);
        if (IsWindowVisible(hwnd) != 0) != visible {
            ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

unsafe fn is_desktop_class(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut name = [0u16; 32];
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) } as usize;
    ["Progman", "WorkerW", "SHELLDLL_DefView"]
        .iter()
        .any(|class| name[..len].iter().copied().eq(class.encode_utf16()))
}

unsafe fn is_desktop_window(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.is_null() {
            return false;
        }
        let shell = GetShellWindow();
        let desktop = GetDesktopWindow();
        let root = GetAncestor(hwnd, GA_ROOT);
        let root_owner = GetAncestor(hwnd, GA_ROOTOWNER);
        hwnd == shell
            || hwnd == desktop
            || (!shell.is_null() && (root == shell || root_owner == shell))
            || is_desktop_class(hwnd)
            || is_desktop_class(root)
            || is_desktop_class(root_owner)
    }
}

unsafe fn fullscreen_covers(foreground: HWND, [left, top, right, bottom]: [i32; 4]) -> bool {
    unsafe {
        if foreground.is_null()
            || is_desktop_window(foreground)
            || IsIconic(foreground) != 0
            || IsWindowVisible(foreground) == 0
        {
            return false;
        }
        // Client bounds exclude the invisible resizing frame of a maximized
        // app. A maximized, framed window on an auto-hide taskbar still keeps
        // its caption; a borderless full-screen window covers the whole screen.
        let style = GetWindowLongW(foreground, GWL_STYLE) as u32;
        if IsZoomed(foreground) != 0 && style & WS_CAPTION == WS_CAPTION {
            return false;
        }
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(foreground, &mut client) == 0
            || ClientToScreen(foreground, &mut origin) == 0
        {
            return false;
        }
        origin.x <= left
            && origin.y <= top
            && origin.x.saturating_add(client.right) >= right
            && origin.y.saturating_add(client.bottom) >= bottom
    }
}

struct ClockFonts {
    dpi: u32,
    handles: [HFONT; 2],
    width: i32,
    heights: [i32; 2],
}

impl Drop for ClockFonts {
    fn drop(&mut self) {
        for font in self.handles {
            unsafe {
                DeleteObject(font);
            }
        }
    }
}

impl ClockFonts {
    unsafe fn new(style: &Style, dpi: u32) -> Self {
        let handles = [&style.top_style, &style.bottom_style].map(|line| {
            let size = line.font_size.unwrap_or(style.font_size) as i32;
            unsafe {
                make_font(
                    pixels(size, dpi),
                    400,
                    line.font_family.as_deref().unwrap_or(&style.font_family),
                )
            }
        });
        Self {
            dpi,
            handles,
            width: 0,
            heights: [0; 2],
        }
    }

    unsafe fn measure(&mut self, dc: HDC, frame: &Frame) {
        unsafe {
            let mut widest = 0;
            let mut heights = [0; 2];
            for (index, line) in [&frame.text.top, &frame.text.bottom]
                .into_iter()
                .enumerate()
            {
                if !line.is_empty() {
                    let old = SelectObject(dc, self.handles[index]);
                    let utf16 = wide(line);
                    let mut size = SIZE::default();
                    GetTextExtentPoint32W(dc, utf16.as_ptr(), (utf16.len() - 1) as i32, &mut size);
                    SelectObject(dc, old);
                    widest = widest.max(size.cx);
                    heights[index] =
                        size.cy + pixels(i32::from(!frame.style.compact_two_lines) * 2, self.dpi);
                }
            }
            self.width = if frame.style.width == 0 {
                (widest + pixels(20, self.dpi)).max(pixels(40, self.dpi))
            } else {
                pixels(frame.style.width as i32, self.dpi)
            };
            self.heights = heights;
        }
    }

    unsafe fn measure_width(&self, dc: HDC, frame: &Frame) -> i32 {
        unsafe {
            if frame.style.width != 0 {
                return pixels(frame.style.width as i32, self.dpi);
            }
            let mut widest = 0;
            for (index, line) in [&frame.text.top, &frame.text.bottom]
                .into_iter()
                .enumerate()
            {
                if !line.is_empty() {
                    let old = SelectObject(dc, self.handles[index]);
                    let utf16 = wide(line);
                    let mut size = SIZE::default();
                    GetTextExtentPoint32W(dc, utf16.as_ptr(), (utf16.len() - 1) as i32, &mut size);
                    SelectObject(dc, old);
                    widest = widest.max(size.cx);
                }
            }
            (widest + pixels(20, self.dpi)).max(pixels(40, self.dpi))
        }
    }
}

impl ClockState {
    unsafe fn paint(&self, hwnd: HWND, dc: HDC) {
        unsafe {
            let (Some(frame), Some(fonts)) = (&self.frame, &self.fonts) else {
                return;
            };
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect);
            let buffer = design::PaintBuffer::new(dc, rect);
            let dc = buffer.as_ref().map_or(dc, |b| b.dc);
            let mut theme = design::Theme::new(self.dark);
            let classic = self.slot.is_some();
            if classic && !theme.high_contrast {
                let base_surface = self.surface.unwrap_or_else(|| {
                    if self.dark {
                        rgb(32, 32, 32)
                    } else {
                        rgb(243, 243, 243)
                    }
                });
                theme.surface = if self.hovered {
                    classic::hover_surface(base_surface)
                } else {
                    base_surface
                };
                theme.text = if self.surface.is_some() {
                    classic::contrasting_text(base_surface)
                } else if self.dark {
                    rgb(255, 255, 255)
                } else {
                    rgb(0, 0, 0)
                };
            }
            design::fill(dc, rect, theme.surface);
            let padding = pixels(if classic { 4 } else { 8 }, fonts.dpi);
            let heights = if classic {
                classic::row_heights(
                    fonts.heights,
                    rect.bottom,
                    fonts.dpi,
                    frame.style.compact_two_lines,
                )
            } else {
                fonts.heights
            };
            let mut y = (rect.bottom - heights.iter().sum::<i32>()) / 2;
            for (index, (line, style, color)) in [
                (
                    &frame.text.top,
                    &frame.style.top_style,
                    &frame.style.top_color,
                ),
                (
                    &frame.text.bottom,
                    &frame.style.bottom_style,
                    &frame.style.bottom_color,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if heights[index] == 0 {
                    continue;
                }
                let bounds = RECT {
                    left: padding,
                    top: y,
                    right: rect.right - padding,
                    bottom: y + heights[index],
                };
                let align = match style.alignment.unwrap_or(frame.style.alignment) {
                    Alignment::Left => DT_LEFT,
                    Alignment::Center => DT_CENTER,
                    Alignment::Native if classic => DT_CENTER,
                    _ => DT_RIGHT,
                };
                let width = bounds.right - bounds.left;
                let line = classic::display_text(line, classic && width < pixels(58, fonts.dpi));
                let font = fonts.handles[index];
                let mut fitted = null_mut();
                if classic {
                    let previous = SelectObject(dc, font);
                    let mut size = SIZE::default();
                    let text = wide(line);
                    GetTextExtentPoint32W(dc, text.as_ptr(), (text.len() - 1) as i32, &mut size);
                    SelectObject(dc, previous);
                    let requested = pixels(
                        style.font_size.unwrap_or(frame.style.font_size) as i32,
                        fonts.dpi,
                    );
                    let size = requested
                        .min(requested * width / size.cx.max(1))
                        .min(requested * heights[index] / size.cy.max(1))
                        .max(pixels(8, fonts.dpi));
                    if size < requested {
                        fitted = make_font(
                            size,
                            400,
                            style
                                .font_family
                                .as_deref()
                                .unwrap_or(&frame.style.font_family),
                        );
                    }
                }
                design::text(
                    dc,
                    line,
                    bounds,
                    if fitted.is_null() { font } else { fitted },
                    text_color(color.as_deref(), theme),
                    align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                if !fitted.is_null() {
                    DeleteObject(fitted);
                }
                y = bounds.bottom;
            }
            if GetFocus() == hwnd {
                InflateRect(&mut rect, -1, -1);
                DrawFocusRect(dc, &rect);
            }
        }
    }
}

fn text_color(color: Option<&str>, theme: design::Theme) -> u32 {
    let Some(hex) = color.and_then(|value| value.strip_prefix('#')) else {
        return theme.text;
    };
    if theme.high_contrast {
        return theme.text;
    }
    let Ok(value) = u32::from_str_radix(hex, 16) else {
        return theme.text;
    };
    let rgb = rgb((value >> 16) & 255, (value >> 8) & 255, value & 255);
    if hex.len() == 8 {
        design::blend(theme.surface, rgb, ((value >> 24) * 100 + 127) / 255)
    } else {
        rgb
    }
}

unsafe extern "system" fn clock_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if matches!(msg, WM_MOUSEMOVE | WM_MOUSELEAVE)
            && let Some(cell) =
                (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<ClockState>).as_ref()
            && let Ok(mut state) = cell.try_borrow_mut()
            && state.slot.is_some()
        {
            let hovered = msg == WM_MOUSEMOVE;
            if !hovered && let Some(tips) = state.tips.as_ref() {
                tips.activate(true);
            }
            if state.hovered != hovered {
                if hovered {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut track) == 0 {
                        return 0;
                    }
                }
                state.hovered = hovered;
                drop(state);
                InvalidateRect(hwnd, null(), 0);
                UpdateWindow(hwnd);
            }
            return 0;
        }
        if msg == WM_TIMER
            && w == CHECK_FOREGROUND
            && let Some(cell) =
                (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<ClockState>).as_ref()
            && let Ok(mut state) = cell.try_borrow_mut()
            && let Some(color) = state
                .slot
                .and_then(|slot| slot.sample_surface(state.display))
            && state.surface != Some(color)
        {
            state.surface = Some(color);
            drop(state);
            InvalidateRect(hwnd, null(), 0);
            UpdateWindow(hwnd);
        }
        let state = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<ClockState>)
            .as_ref()
            .and_then(|state| state.try_borrow().ok());
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
            && let Some(tips) = state.as_ref().and_then(|s| s.tips.as_ref())
        {
            tips.activate(false);
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
        }
        match msg {
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
                if state.as_ref().is_some_and(|s| {
                    s.slot.is_some()
                        && (!s.options.calendar || matches!(msg, WM_RBUTTONDOWN | WM_RBUTTONUP))
                }) =>
            {
                if let Some(state) = state
                    && let Some(slot) = state.slot
                {
                    slot.forward(hwnd, state.display, msg, w, l);
                }
                0
            }
            WM_MOUSEWHEEL | WM_MBUTTONUP => {
                if let Some(state) = state
                    && let Some(input) = volume_input(msg, w, state.options)
                    && let Some(anchor) = window_bounds(hwnd)
                    && volume::dispatch(input, state.owner as usize, anchor)
                {
                    return 0;
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_LBUTTONUP | BM_CLICK | WM_KEYDOWN
                if msg != WM_KEYDOWN
                    || (matches!(w as u16, VK_RETURN | VK_SPACE) && l & (1 << 30) == 0) =>
            {
                if let Some(state) = state {
                    PostMessageW(state.owner, ACTIVATE, hwnd as WPARAM, 0);
                }
                0
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_TIMER if w == CHECK_FOREGROUND => {
                if let Some(state) = state.filter(|state| state.frame.is_some()) {
                    if let Some(slot) = state.slot {
                        slot.follow(hwnd, state.display);
                    } else {
                        update_visibility(hwnd, state.display, GetForegroundWindow());
                    }
                }
                0
            }
            WM_PAINT | WM_PRINTCLIENT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut paint)
                } else {
                    w as HDC
                };
                if let Some(state) = state {
                    state.paint(hwnd, dc);
                }
                if msg == WM_PAINT {
                    EndPaint(hwnd, &paint);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_SETFOCUS | WM_KILLFOCUS | WM_THEMECHANGED | WM_SETTINGCHANGE => {
                InvalidateRect(hwnd, null(), 0);
                DefWindowProcW(hwnd, msg, w, l)
            }
            // The clock switch owns lifetime for all selected monitors.
            WM_CLOSE => 0,
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, msg, w, l)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_and_mute_follow_independent_saved_options() {
        for scroll in [false, true] {
            for mute in [false, true] {
                let options = Options {
                    volume_scroll: scroll,
                    volume_mute: mute,
                    ..Options::default()
                };
                for delta in [i16::MIN, -120, -30, 0, 30, 120, i16::MAX] {
                    // Modifier flags belong to the low word.
                    let w = (usize::from(delta as u16) << 16) | 8;
                    assert_eq!(
                        volume_input(WM_MOUSEWHEEL, w, options),
                        (scroll && delta != 0).then_some(Input::VolumeWheel(i32::from(delta))),
                    );
                }
                assert_eq!(
                    volume_input(WM_MBUTTONUP, 0, options),
                    mute.then_some(Input::VolumeMute)
                );
                for msg in [WM_MBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_KEYDOWN] {
                    assert_eq!(volume_input(msg, 0, options), None);
                }
            }
        }
    }

    #[test]
    fn placement_stays_inside_negative_and_small_work_areas() {
        for dpi in [96, 120, 144, 192] {
            for work in [[-1920, -1080, 0, -48], [-2, -1, -1, 0], [24, 40, 60, 88]] {
                let r = corner_rect(work, pixels(600, dpi), pixels(80, dpi), dpi).unwrap();
                assert!(r.left >= work[0] && r.top >= work[1]);
                assert!(r.right <= work[2] && r.bottom <= work[3]);
                r.validate().unwrap();
            }
        }
        assert!(corner_rect([10, 0, 0, 80], 12, 12, 96).is_err());
    }

    #[test]
    fn clock_windows_follow_display_selection_update_text_route_input_and_close() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let owner = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                null(),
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
            assert!(!owner.is_null());
            let display = |device: &str, primary, work| monitors::Display {
                device: device.to_owned(),
                primary,
                rect: work,
                work,
                targets: vec![],
            };
            let mut snapshot = monitors::Snapshot {
                displays: vec![
                    display("primary", true, [0, 0, 900, 600]),
                    display("second", false, [-900, -100, 0, 500]),
                ],
                warnings: vec![],
            };
            let mut frame = clock::frame(&Default::default(), "", Local::now());
            frame.text.top = "12:34:56".into();
            frame.text.bottom = "Calendar".into();
            frame.style.width = 160;
            let mut clocks = DesktopClocks::default();
            let mut config = config::Config::default();
            let foreground = GetForegroundWindow();
            clocks
                .sync(owner, &config, &snapshot, &frame, Local::now(), false)
                .unwrap();
            assert_eq!(clocks.windows.len(), 2);
            let primary = clocks.windows["primary"].hwnd;
            let second = clocks.windows["second"].hwnd;
            assert_ne!(IsWindowVisible(primary), 0);
            assert_eq!(GetForegroundWindow(), foreground);
            let style = GetWindowLongW(primary, GWL_EXSTYLE) as u32;
            assert_ne!(style & WS_EX_TOPMOST, 0);
            assert_ne!(style & WS_EX_TOOLWINDOW, 0);
            assert_ne!(style & WS_EX_NOACTIVATE, 0);
            assert_eq!(style & WS_EX_APPWINDOW, 0);
            assert_eq!(window_text(primary), "12:34:56\r\nCalendar");
            // Compare actual WM_PRINTCLIENT glyphs against blank lines of the
            // same height and width. A title-only or all-black window fails.
            let capture = || {
                let path = std::env::temp_dir()
                    .join(format!("litetray-clock-pixels-{}.bmp", std::process::id()));
                super::super::visual_checks::write_window(primary, &path);
                let bmp = std::fs::read(&path).unwrap();
                std::fs::remove_file(path).unwrap();
                bmp
            };
            let capture_text = capture();
            let mut blank = frame.clone();
            blank.text.top = " ".into();
            blank.text.bottom = " ".into();
            clocks
                .sync(owner, &config, &snapshot, &blank, Local::now(), false)
                .unwrap();
            let capture_blank = capture();
            assert_eq!(capture_text.len(), capture_blank.len());
            let width = i32::from_le_bytes(capture_text[18..22].try_into().unwrap()) as usize;
            let height = -i32::from_le_bytes(capture_text[22..26].try_into().unwrap()) as usize;
            let mut changed = [0, 0];
            let (pixels, _) = capture_text[54..].as_chunks::<4>();
            let (blank_pixels, _) = capture_blank[54..].as_chunks::<4>();
            for (index, (pixel, blank_pixel)) in pixels.iter().zip(blank_pixels).enumerate() {
                if pixel[..3] != blank_pixel[..3] {
                    changed[usize::from(index / width >= height / 2)] += 1;
                }
            }
            assert!(
                changed.iter().all(|&count| count >= 12),
                "clock glyph pixels per line: {changed:?}"
            );
            clocks
                .sync(owner, &config, &snapshot, &frame, Local::now(), false)
                .unwrap();
            assert!(clocks.anchor(second).unwrap().right <= 0);
            assert!(clocks.anchor(owner).is_none());
            let mut activation = MSG::default();
            for (message, key) in [
                (WM_LBUTTONUP, 0),
                (WM_KEYDOWN, VK_RETURN),
                (WM_KEYDOWN, VK_SPACE),
            ] {
                SendMessageW(second, message, usize::from(key), 0);
                assert_ne!(
                    PeekMessageW(&mut activation, owner, ACTIVATE, ACTIVATE, PM_REMOVE),
                    0
                );
                assert_eq!(activation.wParam, second as usize);
            }
            SendMessageW(second, WM_KEYDOWN, VK_RETURN.into(), 1 << 30);
            assert_eq!(
                PeekMessageW(&mut activation, owner, ACTIVATE, ACTIVATE, PM_REMOVE),
                0
            );
            let before = clocks.anchor(primary).unwrap();
            snapshot.displays.swap(0, 1);
            config.tray.scope = MonitorScope::Primary;
            frame.text.top = "12:34:57".into();
            frame.text.bottom.clear();
            frame.style.width = 220;
            clocks
                .sync(owner, &config, &snapshot, &frame, Local::now(), true)
                .unwrap();
            assert_eq!(clocks.windows.len(), 1);
            assert_eq!(clocks.windows["primary"].hwnd, primary);
            assert_eq!(IsWindow(second), 0);
            assert!(clocks.anchor(second).is_none());
            let after = clocks.anchor(primary).unwrap();
            assert_eq!(before.right, after.right);
            assert!(after.left < before.left && after.top > before.top);
            assert_eq!(window_text(primary), "12:34:57");
            assert_eq!(GetForegroundWindow(), foreground);
            clocks.clear();
            assert!(clocks.is_empty());
            assert_eq!(IsWindow(primary), 0);
            assert!(clocks.anchor(primary).is_none());
            DestroyWindow(owner);
        });
    }

    #[test]
    fn maximized_apps_keep_the_clock_and_fullscreen_only_hides_the_covered_screen() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let screen = [0, 0, 900, 600];
            let other = [-900, 0, 0, 600];
            let foreground = GetForegroundWindow();
            let window = |style, height| {
                CreateWindowExW(
                    0,
                    wide("STATIC").as_ptr(),
                    null(),
                    style,
                    0,
                    0,
                    900,
                    height,
                    null_mut(),
                    null_mut(),
                    GetModuleHandleW(null()),
                    null(),
                )
            };
            let app = window(WS_OVERLAPPEDWINDOW, 600);
            let fullscreen = window(WS_POPUP, 600);
            let maximized = window(WS_POPUP, 552);
            for hwnd in [app, fullscreen, maximized] {
                assert!(!hwnd.is_null());
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let clock = ClockWindow::create(
                app,
                &monitors::Display {
                    device: "primary".into(),
                    primary: true,
                    rect: screen,
                    work: [0, 0, 900, 552],
                    targets: vec![],
                },
            )
            .unwrap();
            // A framed window or a borderless maximized window has client
            // content smaller than the screen. Neither suppresses the clock.
            for office in [app, maximized] {
                assert!(!fullscreen_covers(office, screen));
                update_visibility(clock.hwnd, screen, office);
                assert_ne!(IsWindowVisible(clock.hwnd), 0);
            }
            assert!(fullscreen_covers(fullscreen, screen));
            update_visibility(clock.hwnd, screen, fullscreen);
            assert_eq!(IsWindowVisible(clock.hwnd), 0);
            assert!(!fullscreen_covers(fullscreen, other));
            update_visibility(clock.hwnd, other, fullscreen);
            assert_ne!(IsWindowVisible(clock.hwnd), 0);
            assert_eq!(GetForegroundWindow(), foreground);
            drop(clock);
            for hwnd in [maximized, fullscreen, app] {
                DestroyWindow(hwnd);
            }
        });
    }
}
