//! Windows 10 notification icons. The taskbar owns both the source toolbar and
//! the secondary child. Keep all toolbar queries on that same Explorer thread.
use super::{horizontal_taskbar, trigger_relayout};
use crate::wide;
use litetray_adapter_protocol::classic::MIRROR_CLASS;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ptr::{null, null_mut},
    rc::{Rc, Weak},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::Threading::GetCurrentThreadId,
    UI::{
        Controls::*,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Button {
    source: HWND,
    command: Option<i32>,
    image: i32,
    point: LPARAM,
}

fn find(parent: HWND, class: &str) -> HWND {
    unsafe { FindWindowExW(parent, null_mut(), wide(class).as_ptr(), null()) }
}

fn local(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { GetWindowThreadProcessId(hwnd, null_mut()) == GetCurrentThreadId() }
}

fn buttons() -> Vec<Button> {
    let mut items = Vec::new();
    unsafe {
        let bar = find(null_mut(), "Shell_TrayWnd");
        if !local(bar) {
            return items;
        }
        let area = find(bar, "TrayNotifyWnd");
        if !local(area) {
            return items;
        }
        let arrow = find(area, "Button");
        let mut arrow_rect = RECT::default();
        if local(arrow)
            && IsWindowVisible(arrow) != 0
            && GetClientRect(arrow, &mut arrow_rect) != 0
            && arrow_rect.right > 0
            && arrow_rect.bottom > 0
        {
            items.push(Button {
                source: arrow,
                command: None,
                image: -1,
                point: 0,
            });
        }
        let pager = find(area, "SysPager");
        if !local(pager) {
            return items;
        }
        let source = find(pager, "ToolbarWindow32");
        if !local(source) || IsWindowVisible(source) == 0 {
            return items;
        }
        let count = SendMessageW(source, TB_BUTTONCOUNT, 0, 0).clamp(0, 512) as usize;
        for index in 0..count {
            let mut button = TBBUTTON::default();
            let mut rect = RECT::default();
            if SendMessageW(
                source,
                TB_GETBUTTON,
                index,
                (&mut button as *mut TBBUTTON) as isize,
            ) == 0
                || button.fsState as u32 & TBSTATE_HIDDEN != 0
                || button.fsStyle as u32 & TBSTYLE_SEP != 0
                || SendMessageW(
                    source,
                    TB_GETITEMRECT,
                    index,
                    (&mut rect as *mut RECT) as isize,
                ) == 0
                || rect.right <= rect.left
                || rect.bottom <= rect.top
            {
                continue;
            }
            let x = (rect.left + rect.right) / 2;
            let y = (rect.top + rect.bottom) / 2;
            items.push(Button {
                source,
                command: Some(button.idCommand),
                image: button.iBitmap,
                point: ((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize,
            });
        }
    }
    items
}

fn layout(count: usize, dpi: u32, available: i32) -> (i32, i32) {
    if count == 0 || available <= 0 {
        return (0, 0);
    }
    let cell = ((24 * dpi.max(96) / 96) as i32).min(available / count as i32);
    if cell < (16 * dpi / 96) as i32 {
        return (0, 0);
    }
    (cell, cell * count as i32)
}

pub(super) struct Tray {
    bar: HWND,
    clock: HWND,
    window: Cell<HWND>,
    tip: Cell<HWND>,
    tip_text: Cell<Vec<u16>>,
    menu: Cell<Option<(POINT, i32, std::time::Instant)>>,
    items: Cell<Vec<Button>>,
    cell: Cell<i32>,
    width: Cell<i32>,
    clock_width: Cell<i32>,
    hot: Cell<Option<usize>>,
    pressed: Cell<Option<(Button, u32, usize)>>,
}

impl Tray {
    pub(super) unsafe fn create(
        bar: HWND,
        clock: HWND,
        module: HMODULE,
    ) -> Result<Rc<Self>, String> {
        unsafe {
            let name = wide(MIRROR_CLASS);
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(tray_proc),
                hInstance: module,
                lpszClassName: name.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!(
                    "注册副屏托盘窗口失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE,
                name.as_ptr(),
                name.as_ptr(),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                bar,
                null_mut(),
                module,
                null(),
            );
            if hwnd.is_null() {
                return Err(format!(
                    "创建副屏托盘窗口失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            let tray = Rc::new(Self {
                bar,
                clock,
                window: Cell::new(hwnd),
                tip: Cell::new(CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    wide("tooltips_class32").as_ptr(),
                    null(),
                    WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    null_mut(),
                    module,
                    null(),
                )),
                tip_text: Cell::default(),
                menu: Cell::default(),
                items: Cell::default(),
                cell: Cell::new(0),
                width: Cell::new(0),
                clock_width: Cell::new(0),
                hot: Cell::default(),
                pressed: Cell::default(),
            });
            let ptr = Rc::as_ptr(&tray) as usize;
            TRAYS.with_borrow_mut(|map| {
                map.insert(hwnd as usize, Rc::downgrade(&tray));
            });
            if SetWindowSubclass(clock, Some(clock_proc), ptr, hwnd as usize) == 0 {
                return Err(format!(
                    "连接副屏时钟失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            tray.collect();
            Ok(tray)
        }
    }

    fn collect(&self) -> bool {
        let items = buttons();
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.bar, &mut rect) };
        let (cell, width) = layout(
            items.len(),
            unsafe { GetDpiForWindow(self.bar) },
            rect.right * 45 / 100,
        );
        let old = self.items.take();
        let changed = old != items;
        self.items.set(items);
        if self.cell.replace(cell) != cell || changed {
            self.hot.set(None);
            self.update_tip(None);
            self.pressed.set(None);
        }
        self.width.replace(width) != width
    }

    pub(super) fn reserve(&self, clock_width: i32) -> i32 {
        self.clock_width.set(clock_width);
        clock_width.saturating_add(self.width.get())
    }

    pub(super) fn refresh(&self) {
        if !local(self.clock) || !local(self.window.get()) {
            return;
        }
        if self.collect() {
            trigger_relayout(&[(self.bar, self.bar)]);
        }
        self.position();
        if !self.window.get().is_null() {
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
        }
    }

    fn position(&self) {
        unsafe {
            let hwnd = self.window.get();
            let width = self.width.get();
            let mut rect = RECT::default();
            let list = find(self.bar, "WorkerW");
            let mut tasks = RECT::default();
            if hwnd.is_null() {
                return;
            }
            if width <= 0
                || !horizontal_taskbar(self.bar)
                || IsWindowVisible(self.clock) == 0
                || GetWindowRect(self.clock, &mut rect) == 0
                || rect.right - rect.left != self.clock_width.get()
                || GetWindowRect(list, &mut tasks) == 0
                || tasks.right > rect.left - width
            {
                ShowWindow(hwnd, SW_HIDE);
                return;
            }
            let mut pt = POINT {
                x: rect.left - width,
                y: rect.top,
            };
            let mut current = RECT::default();
            if IsWindowVisible(hwnd) != 0
                && GetWindowRect(hwnd, &mut current) != 0
                && current.left == pt.x
                && current.top == pt.y
                && current.right == rect.left
                && current.bottom == rect.bottom
            {
                return;
            }
            ScreenToClient(self.bar, &mut pt);
            SetWindowPos(
                hwnd,
                HWND_TOP,
                pt.x,
                pt.y,
                width,
                rect.bottom - rect.top,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
    }

    fn hit(&self, l: LPARAM) -> Option<(usize, Button)> {
        let x = l as i16 as i32;
        if x < 0 || x >= self.width.get() || self.cell.get() == 0 {
            return None;
        }
        let index = (x / self.cell.get()) as usize;
        let items = self.items.take();
        let button = items.get(index).copied();
        self.items.set(items);
        button.map(|item| (index, item))
    }

    fn paint(&self, dc: HDC, hwnd: HWND) {
        unsafe {
            let mut bounds = RECT::default();
            GetClientRect(hwnd, &mut bounds);
            let dpi = GetDpiForWindow(hwnd).max(96);
            let size = (16 * dpi / 96) as i32;
            let y = bounds.bottom / 2;
            let cell = self.cell.get();
            let items = self.items.take();
            let snapshot = items.clone();
            self.items.set(items);
            // The composited taskbar provides the background. Clear the previous
            // icon and hover pixels, including alpha, before painting this frame.
            let mut buffer_dc = null_mut();
            let buffer = BeginBufferedPaint(dc, &bounds, BPBF_TOPDOWNDIB, null(), &mut buffer_dc);
            let dc = if buffer != 0 {
                BufferedPaintClear(buffer, null());
                buffer_dc
            } else {
                PatBlt(dc, 0, 0, bounds.right, bounds.bottom, BLACKNESS);
                dc
            };
            let mut origin = POINT { x: -2, y: 2 };
            ClientToScreen(hwnd, &mut origin);
            let screen = GetDC(null_mut());
            let background = GetPixel(screen, origin.x, origin.y);
            ReleaseDC(null_mut(), screen);
            let light =
                (background & 255) + ((background >> 8) & 255) + ((background >> 16) & 255) > 384;
            for (index, item) in snapshot.iter().enumerate() {
                let x = cell * index as i32 + cell / 2;
                if self.hot.get() == Some(index) {
                    let rect = RECT {
                        left: x - cell / 2,
                        right: x - cell / 2 + cell,
                        ..bounds
                    };
                    let brush = CreateSolidBrush(if light { 0xdadada } else { 0x484848 });
                    FillRect(dc, &rect, brush);
                    DeleteObject(brush);
                    if buffer != 0 {
                        BufferedPaintSetAlpha(buffer, &rect, 255);
                    }
                }
                if item.command.is_none() {
                    let span = size / 3;
                    let pen = CreatePen(
                        PS_SOLID,
                        (dpi / 96) as i32,
                        if light { 0 } else { 0xffffff },
                    );
                    let old = SelectObject(dc, pen);
                    MoveToEx(dc, x - span, y + span / 2, null_mut());
                    LineTo(dc, x, y - span / 2);
                    LineTo(dc, x + span + 1, y + span / 2 + 1);
                    SelectObject(dc, old);
                    DeleteObject(pen);
                    if buffer != 0 {
                        for offset in -span..=span {
                            let top = y - span / 2 + offset.abs();
                            let pixel = RECT {
                                left: x + offset,
                                top,
                                right: x + offset + 1,
                                bottom: top + 1,
                            };
                            BufferedPaintSetAlpha(buffer, &pixel, 255);
                        }
                    }
                } else if local(item.source) {
                    let images = SendMessageW(item.source, TB_GETIMAGELIST, 0, 0) as HIMAGELIST;
                    if images == 0 {
                        continue;
                    }
                    let icon = ImageList_GetIcon(images, item.image, ILD_TRANSPARENT);
                    if !icon.is_null() {
                        DrawIconEx(
                            dc,
                            x - size / 2,
                            y - size / 2,
                            icon,
                            size,
                            size,
                            0,
                            null_mut(),
                            DI_NORMAL,
                        );
                        DestroyIcon(icon);
                    }
                }
            }
            if buffer != 0 {
                EndBufferedPaint(buffer, 1);
            }
        }
    }

    fn update_tip(&self, item: Option<Button>) {
        unsafe {
            let tip = self.tip.get();
            if tip.is_null() {
                return;
            }
            SendMessageW(tip, TTM_POP, 0, 0);
            let Some(item) = item.filter(|item| local(item.source)) else {
                return;
            };
            let mut text = vec![0u16; 512];
            if let Some(command) = item.command {
                let mut info = TBBUTTONINFOW {
                    cbSize: size_of::<TBBUTTONINFOW>() as u32,
                    dwMask: TBIF_TEXT,
                    pszText: text.as_mut_ptr(),
                    cchText: text.len() as i32,
                    ..Default::default()
                };
                SendMessageW(
                    item.source,
                    TB_GETBUTTONINFOW,
                    command as usize,
                    (&mut info as *mut TBBUTTONINFOW) as isize,
                );
            } else {
                GetWindowTextW(item.source, text.as_mut_ptr(), text.len() as i32);
            }
            let hwnd = self.window.get();
            let tool = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_IDISHWND,
                hwnd,
                uId: hwnd as usize,
                lpszText: text.as_mut_ptr(),
                ..Default::default()
            };
            let previous = self.tip_text.replace(text);
            let message = if previous.is_empty() {
                TTM_ADDTOOLW
            } else {
                TTM_UPDATETIPTEXTW
            };
            SendMessageW(tip, message, 0, (&tool as *const TTTOOLINFOW) as isize);
        }
    }

    fn place_popup(&self, popup: HWND, anchor: i32) {
        unsafe {
            let mut area = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut rect = RECT::default();
            let mut bar = RECT::default();
            if GetMonitorInfoW(
                MonitorFromWindow(self.bar, MONITOR_DEFAULTTONEAREST),
                &mut area,
            ) == 0
                || GetWindowRect(popup, &mut rect) == 0
                || GetWindowRect(self.window.get(), &mut bar) == 0
            {
                return;
            }
            let work = area.rcWork;
            let x = (anchor - (rect.right - rect.left) / 2)
                .min(work.right - (rect.right - rect.left))
                .max(work.left);
            let y = if bar.top >= (work.top + work.bottom) / 2 {
                bar.top - (rect.bottom - rect.top)
            } else {
                bar.bottom
            };
            SetWindowPos(
                popup,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
            );
        }
    }

    // Explorer anchors some system menus to the source icon. Only follow a
    // newly opened shell menu touching that icon, never a third-party window.
    fn follow_menu(&self) {
        unsafe {
            let Some((source, anchor, deadline)) = self.menu.get() else {
                return;
            };
            if std::time::Instant::now() < deadline {
                let menu = find(null_mut(), "#32768");
                let mut pid = 0;
                GetWindowThreadProcessId(menu, &mut pid);
                let mut rect = RECT::default();
                if pid != windows_sys::Win32::System::Threading::GetCurrentProcessId()
                    || IsWindowVisible(menu) == 0
                    || GetWindowRect(menu, &mut rect) == 0
                {
                    return;
                }
                InflateRect(&mut rect, 16, 16);
                if PtInRect(&rect, source) != 0 {
                    self.place_popup(menu, anchor);
                }
            }
            self.menu.set(None);
            KillTimer(self.window.get(), 1);
        }
    }

    fn click(&self, anchor: i32, item: Button, down: u32, down_keys: usize, msg: u32, keys: usize) {
        if !buttons().contains(&item) {
            return;
        }
        unsafe {
            if item.command.is_some() {
                // Dispatch the pair together, so source capture cannot redirect the
                // physical release to a point outside the primary toolbar.
                if msg == WM_RBUTTONUP && IsWindowVisible(find(null_mut(), "#32768")) == 0 {
                    let mut source = POINT {
                        x: item.point as i16 as i32,
                        y: (item.point >> 16) as i16 as i32,
                    };
                    ClientToScreen(item.source, &mut source);
                    self.menu.set(Some((
                        source,
                        anchor,
                        std::time::Instant::now() + std::time::Duration::from_millis(800),
                    )));
                    SetTimer(self.window.get(), 1, 30, None);
                }
                SendMessageW(item.source, WM_MOUSEMOVE, 0, item.point);
                SendMessageW(item.source, down, down_keys, item.point);
                if buttons().contains(&item) {
                    SendMessageW(item.source, msg, keys, item.point);
                    SendMessageW(item.source, WM_MOUSELEAVE, 0, 0);
                }
            } else if msg == WM_LBUTTONUP {
                let popup = find(null_mut(), "NotifyIconOverflowWindow");
                let open = local(popup) && IsWindowVisible(popup) != 0;
                SendMessageW(item.source, BM_CLICK, 0, 0);
                let popup = find(null_mut(), "NotifyIconOverflowWindow");
                if !open && local(popup) && IsWindowVisible(popup) != 0 {
                    self.place_popup(popup, anchor);
                }
            }
        }
    }
}

// A nested window message can tear down the session. Hold a strong reference
// across dispatch, and never keep the registry borrowed while calling Win32.
thread_local! {
    static TRAYS: RefCell<HashMap<usize,Weak<Tray>>> = RefCell::default();
}
fn lookup(key: usize) -> Option<Rc<Tray>> {
    TRAYS.with_borrow(|map| map.get(&key)?.upgrade())
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let hwnd = self.window.get();
            let tip = self.tip.replace(null_mut());
            if !hwnd.is_null() && !tip.is_null() && GetWindow(tip, GW_OWNER) == hwnd {
                DestroyWindow(tip);
            }
            RemoveWindowSubclass(self.clock, Some(clock_proc), self as *const Self as usize);
            if !hwnd.is_null() {
                TRAYS.with_borrow_mut(|map| map.remove(&(hwnd as usize)));
                DestroyWindow(hwnd);
            }
        }
    }
}

unsafe extern "system" fn clock_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    key: usize,
) -> LRESULT {
    unsafe {
        let Some(tray) = lookup(key).filter(|tray| Rc::as_ptr(tray) as usize == id) else {
            return DefSubclassProc(hwnd, msg, w, l);
        };
        if msg == WM_WINDOWPOSCHANGING && l != 0 && horizontal_taskbar(tray.bar) {
            let pos = &mut *(l as *mut WINDOWPOS);
            let width = tray.width.get();
            let clock = tray.clock_width.get();
            if width > 0 && clock > 0 && pos.flags & SWP_NOSIZE == 0 && pos.cx == clock + width {
                if pos.flags & SWP_NOMOVE == 0 {
                    pos.x += width;
                }
                pos.cx = clock;
            }
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if msg == WM_WINDOWPOSCHANGED {
            tray.position();
        }
        result
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(tray) = lookup(hwnd as usize) else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        if matches!(
            msg,
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
        ) && !tray.tip.get().is_null()
        {
            if msg == WM_MOUSEMOVE && tray.hot.get() != tray.hit(l).map(|p| p.0) {
                tray.update_tip(tray.hit(l).map(|p| p.1));
            }
            let mut event = MSG {
                hwnd,
                message: msg,
                wParam: w,
                lParam: l,
                time: GetMessageTime() as u32,
                ..Default::default()
            };
            GetCursorPos(&mut event.pt);
            SendMessageW(
                tray.tip.get(),
                TTM_RELAYEVENT,
                0,
                (&event as *const MSG) as isize,
            );
        }
        match msg {
            WM_NCDESTROY => {
                TRAYS.with_borrow_mut(|map| map.remove(&(hwnd as usize)));
                tray.window.set(null_mut());
                tray.tip.set(null_mut());
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                if !dc.is_null() {
                    tray.paint(dc, hwnd);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_TIMER if w == 1 => {
                tray.follow_menu();
                0
            }
            WM_MOUSEMOVE => {
                if tray.hot.replace(tray.hit(l).map(|p| p.0)) != tray.hot.get() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                    InvalidateRect(hwnd, null(), 1);
                }
                0
            }
            WM_MOUSELEAVE => {
                SendMessageW(tray.tip.get(), TTM_POP, 0, 0);
                tray.hot.set(None);
                tray.pressed.set(None);
                InvalidateRect(hwnd, null(), 1);
                0
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK
            | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK => {
                if let Some((_, item)) = tray.hit(l) {
                    tray.pressed.set(Some((item, msg, w)));
                }
                0
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                if let Some((_, item)) = tray.hit(l)
                    && let Some((pressed, down, keys)) = tray.pressed.take()
                    && pressed == item
                    && (msg == down + 1 || msg + 1 == down)
                {
                    let mut pt = POINT {
                        x: l as i16 as i32,
                        y: 0,
                    };
                    ClientToScreen(hwnd, &mut pt);
                    tray.click(pt.x, item, down, keys, msg, w);
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_respects_secondary_dpi_and_available_space() {
        assert_eq!(layout(0, 96, 400), (0, 0));
        assert_eq!(layout(3, 120, 400), (30, 90));
        assert_eq!(layout(20, 96, 400), (20, 400));
        assert_eq!(layout(26, 96, 400), (0, 0));
    }
}
