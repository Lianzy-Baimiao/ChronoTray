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
    System::{
        Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    },
    UI::{
        Controls::*,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const WM_DPICHANGED_AFTERPARENT: u32 = 0x02e3;
const MENU_TIMER: usize = 1;

thread_local! {
    static BUFFERED_PAINT_READY: Cell<bool> = const { Cell::new(false) };
}

fn ensure_buffered_paint() {
    let _ = BUFFERED_PAINT_READY.try_with(|ready| {
        if !ready.get() && unsafe { BufferedPaintInit() } >= 0 {
            ready.set(true);
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Button {
    source: HWND,
    command: Option<i32>,
    image: i32,
    point: LPARAM,
}

impl Button {
    fn identity(self) -> (HWND, Option<i32>) {
        (self.source, self.command)
    }

    fn same_identity(self, other: Self) -> bool {
        self.source == other.source && self.command == other.command
    }
}

fn find(parent: HWND, class: &str) -> HWND {
    unsafe { FindWindowExW(parent, null_mut(), wide(class).as_ptr(), null()) }
}

fn find_own_visible_menu() -> HWND {
    unsafe {
        let self_pid = GetCurrentProcessId();
        let class = wide("#32768");
        let mut cursor = null_mut();
        for _ in 0..64 {
            let menu = FindWindowExW(null_mut(), cursor, class.as_ptr(), null());
            if menu.is_null() {
                break;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(menu, &mut pid);
            if pid == self_pid && IsWindowVisible(menu) != 0 {
                return menu;
            }
            cursor = menu;
        }
        null_mut()
    }
}

fn local(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { GetWindowThreadProcessId(hwnd, null_mut()) == GetCurrentThreadId() }
}

fn is_rtl(hwnd: HWND) -> bool {
    unsafe { (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYOUTRTL) != 0 }
}

fn system_uses_light_theme() -> bool {
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
            wide("SystemUsesLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    status == ERROR_SUCCESS && value != 0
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
                || button.iBitmap < 0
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

fn find_live_button(id: (HWND, Option<i32>)) -> Option<Button> {
    buttons().into_iter().find(|item| item.identity() == id)
}

fn layout(count: usize, dpi: u32, available: i32) -> (i32, i32, usize) {
    let dpi = dpi.max(96);
    let min_cell = (16 * dpi / 96) as i32;
    if count == 0 || available < min_cell {
        return (0, 0, 0);
    }
    let max_visible = (available / min_cell) as usize;
    let visible = count.min(max_visible);
    if visible == 0 {
        return (0, 0, 0);
    }
    let preferred = (24 * dpi / 96) as i32;
    let cell = preferred.min(available / visible as i32);
    (cell, cell * visible as i32, visible)
}

fn adjust_clock_windowpos(
    x: i32,
    cx: i32,
    flags: u32,
    clock: i32,
    width: i32,
    rtl: bool,
) -> Option<(i32, i32)> {
    if width <= 0
        || clock <= 0
        || (flags & (SWP_NOSIZE | SWP_NOMOVE)) != 0
        || cx != clock.saturating_add(width)
    {
        return None;
    }
    let next_x = if rtl { x } else { x.saturating_add(width) };
    Some((next_x, clock))
}

fn topology_changed(old: &[Button], new: &[Button]) -> bool {
    old.len() != new.len()
        || old
            .iter()
            .zip(new.iter())
            .any(|(a, b)| !a.same_identity(*b))
}

fn is_legacy_icon(icon: HICON) -> bool {
    unsafe {
        let mut info = ICONINFO::default();
        if GetIconInfo(icon, &mut info) == 0 {
            return false;
        }
        let legacy = if info.hbmColor.is_null() {
            true
        } else {
            let mut bm = BITMAP::default();
            let ok = GetObjectW(
                info.hbmColor,
                size_of::<BITMAP>() as i32,
                (&mut bm as *mut BITMAP).cast(),
            ) != 0;
            ok && bm.bmBitsPixel < 32
        };
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask);
        }
        legacy
    }
}

struct DibSurface {
    bits: *mut RGBQUAD,
    stride: i32,
    bounds: RECT,
}

unsafe fn fix_legacy_icon_alpha(
    surface: &DibSurface,
    icon: HICON,
    dst_x: i32,
    dst_y: i32,
    size: i32,
) {
    unsafe {
        if surface.bits.is_null() || surface.stride <= 0 || size <= 0 {
            return;
        }
        let mem = CreateCompatibleDC(null_mut());
        if mem.is_null() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut mask_bits: *mut core::ffi::c_void = null_mut();
        let dib = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut mask_bits, null_mut(), 0);
        if !dib.is_null() && !mask_bits.is_null() {
            let old = SelectObject(mem, dib);
            let mask_slice =
                std::slice::from_raw_parts_mut(mask_bits.cast::<u32>(), (size * size) as usize);
            mask_slice.fill(0x00ff_ffff);
            DrawIconEx(mem, 0, 0, icon, size, size, 0, null_mut(), DI_MASK);
            for row in 0..size {
                let y = dst_y + row;
                if y < 0 || y >= surface.bounds.bottom {
                    continue;
                }
                for col in 0..size {
                    let x = dst_x + col;
                    if x < 0 || x >= surface.bounds.right {
                        continue;
                    }
                    // DI_MASK writes 0 (black) on opaque icon pixels, white on transparent pixels.
                    if (mask_slice[(row * size + col) as usize] & 0x00ff_ffff) == 0 {
                        let px = surface.bits.offset((y * surface.stride + x) as isize);
                        (*px).rgbReserved = 255;
                    }
                }
            }
            SelectObject(mem, old);
            DeleteObject(dib);
        }
        DeleteDC(mem);
    }
}

unsafe fn draw_chevron_dib(
    surface: &DibSurface,
    center: POINT,
    span: i32,
    thickness: i32,
    downward: bool,
    light: bool,
) {
    unsafe {
        if surface.bits.is_null() || surface.stride <= 0 || span <= 0 {
            return;
        }
        let shade = if light { 0u8 } else { 255u8 };
        let half = span / 2;
        for offset in -span..=span {
            let x = center.x + offset;
            if x < 0 || x >= surface.bounds.right {
                continue;
            }
            let dy = if downward {
                half - offset.abs()
            } else {
                offset.abs() - half
            };
            let base_y = center.y + dy;
            for t in 0..thickness.max(1) {
                let y = base_y + t;
                if y < 0 || y >= surface.bounds.bottom {
                    continue;
                }
                let px = surface.bits.offset((y * surface.stride + x) as isize);
                (*px).rgbBlue = shade;
                (*px).rgbGreen = shade;
                (*px).rgbRed = shade;
                (*px).rgbReserved = 255;
            }
        }
    }
}

pub(super) struct Tray {
    bar: HWND,
    clock: HWND,
    window: Cell<HWND>,
    tip: Cell<HWND>,
    tip_added: Cell<bool>,
    menu: Cell<Option<(POINT, i32, i32, std::time::Instant)>>,
    items: Cell<Vec<Button>>,
    cell: Cell<i32>,
    width: Cell<i32>,
    clock_width: Cell<i32>,
    dpi: Cell<u32>,
    bar_width: Cell<i32>,
    light: Cell<bool>,
    squeezed: Cell<bool>,
    closed: Cell<bool>,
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
            ensure_buffered_paint();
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
            // Win32 promotes a popup window's owner to the top-level ancestor (`bar`).
            // Passing `bar` explicitly makes owner checks in `close()`/`Drop` exact.
            let tip = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                wide("tooltips_class32").as_ptr(),
                null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                0,
                0,
                0,
                0,
                bar,
                null_mut(),
                module,
                null(),
            );
            let dpi = GetDpiForWindow(bar).max(96);
            if !tip.is_null() {
                SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, (400 * dpi / 96) as isize);
            }
            let mut bar_rect = RECT::default();
            GetClientRect(bar, &mut bar_rect);
            let tray = Rc::new(Self {
                bar,
                clock,
                window: Cell::new(hwnd),
                tip: Cell::new(tip),
                tip_added: Cell::new(false),
                menu: Cell::default(),
                items: Cell::default(),
                cell: Cell::new(0),
                width: Cell::new(0),
                clock_width: Cell::new(0),
                dpi: Cell::new(dpi),
                bar_width: Cell::new(bar_rect.right - bar_rect.left),
                light: Cell::new(system_uses_light_theme()),
                squeezed: Cell::new(false),
                closed: Cell::new(false),
                hot: Cell::default(),
                pressed: Cell::default(),
            });
            let ptr = Rc::as_ptr(&tray) as usize;
            TRAYS.with_borrow_mut(|map| {
                map.insert(hwnd as usize, Rc::downgrade(&tray));
            });
            if SetWindowSubclass(clock, Some(clock_proc), ptr, hwnd as usize) == 0 {
                tray.close();
                return Err(format!(
                    "连接副屏时钟失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            tray.collect();
            Ok(tray)
        }
    }

    pub(super) fn close(&self) {
        if self.closed.replace(true) {
            return;
        }
        unsafe {
            self.width.set(0);
            self.clock_width.set(0);
            self.cell.set(0);
            self.menu.set(None);
            self.hot.set(None);
            self.pressed.set(None);
            self.items.set(Vec::new());
            RemoveWindowSubclass(self.clock, Some(clock_proc), self as *const Self as usize);
            let tip = self.tip.replace(null_mut());
            if !tip.is_null() && local(tip) && GetWindow(tip, GW_OWNER) == self.bar {
                DestroyWindow(tip);
            }
            let hwnd = self.window.replace(null_mut());
            if !hwnd.is_null() {
                let _ = TRAYS.try_with(|map| {
                    if let Ok(mut map) = map.try_borrow_mut() {
                        map.remove(&(hwnd as usize));
                    }
                });
                if local(hwnd) {
                    KillTimer(hwnd, MENU_TIMER);
                    DestroyWindow(hwnd);
                }
            }
        }
    }

    fn available_width(&self) -> (u32, i32, i32) {
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.bar, &mut rect) };
        let bar_w = (rect.right - rect.left).max(0);
        let dpi = unsafe { GetDpiForWindow(self.bar) }.max(96);
        let remaining = (bar_w - self.clock_width.get().max(0)).max(0);
        let available = remaining * 45 / 100;
        (dpi, bar_w, available)
    }

    fn apply_items(&self, mut items: Vec<Button>, dpi: u32, bar_w: i32, available: i32) -> bool {
        let prev_bar = self.bar_width.replace(bar_w);
        let prev_dpi = self.dpi.replace(dpi);
        if prev_dpi != dpi {
            let tip = self.tip.get();
            if !tip.is_null() && local(tip) {
                unsafe {
                    SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, (400 * dpi / 96) as isize);
                }
            }
        }
        if bar_w > prev_bar || prev_dpi != dpi {
            self.squeezed.set(false);
        }
        let (cell, width, visible) = if self.squeezed.get() {
            (0, 0, 0)
        } else {
            layout(items.len(), dpi, available)
        };
        items.truncate(visible);
        let old = self.items.take();
        let topo_changed = topology_changed(&old, &items);
        if items.len() < old.len() {
            self.squeezed.set(false);
        }
        self.items.set(items);
        if self.cell.replace(cell) != cell || topo_changed {
            self.hot.set(None);
            self.update_tip(None);
            self.pressed.set(None);
        }
        self.width.replace(width) != width
    }

    fn collect(&self) -> bool {
        if self.closed.get() {
            return false;
        }
        let items = buttons();
        let (dpi, bar_w, available) = self.available_width();
        self.apply_items(items, dpi, bar_w, available)
    }

    fn sync_layout_if_geometry_changed(&self) {
        if self.closed.get() {
            return;
        }
        let (dpi, bar_w, available) = self.available_width();
        if dpi != self.dpi.get() || bar_w != self.bar_width.get() {
            let items = buttons();
            let _ = self.apply_items(items, dpi, bar_w, available);
        }
    }

    pub(super) fn reserve(&self, clock_width: i32) -> i32 {
        if self.closed.get() {
            return clock_width;
        }
        self.clock_width.set(clock_width);
        self.sync_layout_if_geometry_changed();
        clock_width.saturating_add(self.width.get())
    }

    pub(super) fn refresh(&self) {
        if self.closed.get() || !local(self.clock) || !local(self.window.get()) {
            return;
        }
        if !horizontal_taskbar(self.bar) {
            let hwnd = self.window.get();
            if !hwnd.is_null() {
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            if self.width.replace(0) != 0 {
                self.cell.set(0);
                self.items.set(Vec::new());
                let _ = trigger_relayout(&[(self.bar, self.bar)]);
            }
            return;
        }
        self.light.set(system_uses_light_theme());
        if self.collect() {
            let _ = trigger_relayout(&[(self.bar, self.bar)]);
        }
        if self.closed.get() {
            return;
        }
        self.position();
        let hwnd = self.window.get();
        if !self.closed.get() && !hwnd.is_null() && local(hwnd) {
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
    }

    fn position(&self) {
        unsafe {
            let hwnd = self.window.get();
            if self.closed.get() || hwnd.is_null() {
                return;
            }
            let width = self.width.get();
            let mut rect = RECT::default();
            let list = find(self.bar, "WorkerW");
            let mut tasks = RECT::default();
            let rtl = is_rtl(self.bar);
            if width <= 0
                || !horizontal_taskbar(self.bar)
                || IsWindowVisible(self.clock) == 0
                || GetWindowRect(self.clock, &mut rect) == 0
                || rect.right - rect.left != self.clock_width.get()
                || GetWindowRect(list, &mut tasks) == 0
            {
                ShowWindow(hwnd, SW_HIDE);
                return;
            }
            let x = if rtl { rect.right } else { rect.left - width };
            let squeezed = if rtl {
                tasks.left < rect.right + width
            } else {
                tasks.right > rect.left - width
            };
            if squeezed {
                ShowWindow(hwnd, SW_HIDE);
                if !self.squeezed.replace(true) && self.width.replace(0) != 0 {
                    self.cell.set(0);
                    let _ = trigger_relayout(&[(self.bar, self.bar)]);
                }
                return;
            }
            let mut pt = POINT { x, y: rect.top };
            let mut current = RECT::default();
            if IsWindowVisible(hwnd) != 0
                && GetWindowRect(hwnd, &mut current) != 0
                && current.left == pt.x
                && current.top == pt.y
                && current.right == pt.x + width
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
        let cell = self.cell.get();
        if x < 0 || x >= self.width.get() || cell <= 0 {
            return None;
        }
        let index = (x / cell) as usize;
        let items = self.items.take();
        let button = items.get(index).copied();
        self.items.set(items);
        button.map(|item| (index, item))
    }

    fn is_top_taskbar(&self) -> bool {
        unsafe {
            let mut area = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut bar = RECT::default();
            if GetMonitorInfoW(
                MonitorFromWindow(self.bar, MONITOR_DEFAULTTONEAREST),
                &mut area,
            ) == 0
                || GetWindowRect(self.bar, &mut bar) == 0
            {
                return false;
            }
            bar.top < (area.rcMonitor.top + area.rcMonitor.bottom) / 2
        }
    }

    fn paint(&self, dc: HDC, hwnd: HWND) {
        unsafe {
            let mut bounds = RECT::default();
            if GetClientRect(hwnd, &mut bounds) == 0 || bounds.right <= 0 || bounds.bottom <= 0 {
                return;
            }
            let dpi = GetDpiForWindow(hwnd).max(96);
            let size = (16 * dpi / 96) as i32;
            let y = bounds.bottom / 2;
            let cell = self.cell.get();
            let light = self.light.get();
            let downward = self.is_top_taskbar();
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
                let brush = CreateSolidBrush(if light { 0xeeeeee } else { 0x1e1e1e });
                FillRect(dc, &bounds, brush);
                DeleteObject(brush);
                dc
            };
            if cell <= 0 {
                if buffer != 0 {
                    EndBufferedPaint(buffer, 1);
                }
                return;
            }
            let mut bits: *mut RGBQUAD = null_mut();
            let mut stride = 0i32;
            let surface = (buffer != 0
                && GetBufferedPaintBits(buffer, &mut bits, &mut stride) >= 0)
                .then_some(DibSurface {
                    bits,
                    stride,
                    bounds,
                });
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
                    let span = (size / 3).max(3);
                    let thickness = (dpi / 96).max(1) as i32;
                    if let Some(surface) = surface.as_ref() {
                        draw_chevron_dib(surface, POINT { x, y }, span, thickness, downward, light);
                    } else {
                        let pen =
                            CreatePen(PS_SOLID, thickness, if light { 0 } else { 0x00ff_ffff });
                        let old = SelectObject(dc, pen);
                        let half = span / 2;
                        let (edge_y, tip_y) = if downward {
                            (y - half, y + half)
                        } else {
                            (y + half, y - half)
                        };
                        MoveToEx(dc, x - span, edge_y, null_mut());
                        LineTo(dc, x, tip_y);
                        LineTo(dc, x + span + 1, edge_y);
                        SelectObject(dc, old);
                        DeleteObject(pen);
                    }
                } else if local(item.source) {
                    let images = SendMessageW(item.source, TB_GETIMAGELIST, 0, 0) as HIMAGELIST;
                    if images == 0 {
                        continue;
                    }
                    let icon = ImageList_GetIcon(images, item.image, ILD_TRANSPARENT);
                    if !icon.is_null() {
                        let dst_x = x - size / 2;
                        let dst_y = y - size / 2;
                        DrawIconEx(dc, dst_x, dst_y, icon, size, size, 0, null_mut(), DI_NORMAL);
                        if let Some(surface) = surface.as_ref()
                            && is_legacy_icon(icon)
                        {
                            fix_legacy_icon_alpha(surface, icon, dst_x, dst_y, size);
                        }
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
            let hwnd = self.window.get();
            if tip.is_null() || hwnd.is_null() || !local(tip) {
                return;
            }
            SendMessageW(tip, TTM_POP, 0, 0);
            let Some(item) = item.filter(|item| local(item.source)) else {
                return;
            };
            // Keep the text buffer on the stack/local until SendMessageW returns so
            // nested messages cannot invalidate lpszText.
            let mut text = vec![0u16; 512];
            if let Some(command) = item.command {
                let mut info = TBBUTTONINFOW {
                    cbSize: size_of::<TBBUTTONINFOW>() as u32,
                    dwMask: TBIF_TEXT,
                    pszText: text.as_mut_ptr(),
                    cchText: (text.len() - 1) as i32,
                    ..Default::default()
                };
                SendMessageW(
                    item.source,
                    TB_GETBUTTONINFOW,
                    command as usize,
                    (&mut info as *mut TBBUTTONINFOW) as isize,
                );
            } else {
                GetWindowTextW(item.source, text.as_mut_ptr(), (text.len() - 1) as i32);
            }
            if let Some(last) = text.last_mut() {
                *last = 0;
            }
            let tool = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_IDISHWND,
                hwnd,
                uId: hwnd as usize,
                lpszText: text.as_mut_ptr(),
                ..Default::default()
            };
            if !self.tip_added.get() {
                if SendMessageW(tip, TTM_ADDTOOLW, 0, (&tool as *const TTTOOLINFOW) as isize) != 0 {
                    self.tip_added.set(true);
                }
            } else {
                SendMessageW(tip, TTM_ACTIVATE, 0, 0);
                SendMessageW(
                    tip,
                    TTM_UPDATETIPTEXTW,
                    0,
                    (&tool as *const TTTOOLINFOW) as isize,
                );
                SendMessageW(tip, TTM_ACTIVATE, 1, 0);
            }
        }
    }

    fn place_popup(&self, popup: HWND, anchor: i32, synchronous: bool) {
        unsafe {
            let mut area = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut bar = RECT::default();
            if GetMonitorInfoW(
                MonitorFromWindow(self.bar, MONITOR_DEFAULTTONEAREST),
                &mut area,
            ) == 0
                || GetWindowRect(self.window.get(), &mut bar) == 0
            {
                return;
            }
            let work = area.rcWork;
            let flags = SWP_NOSIZE
                | SWP_NOACTIVATE
                | SWP_NOZORDER
                | if synchronous { 0 } else { SWP_ASYNCWINDOWPOS };
            // Cross-DPI moves can trigger WM_DPICHANGED and resize the popup.
            // Re-read the rect once when moving synchronously so placement stays exact.
            let passes = if synchronous { 2 } else { 1 };
            let mut last_size = None;
            for _ in 0..passes {
                let mut rect = RECT::default();
                if GetWindowRect(popup, &mut rect) == 0 {
                    return;
                }
                let pw = rect.right - rect.left;
                let ph = rect.bottom - rect.top;
                if last_size == Some((pw, ph)) {
                    break;
                }
                last_size = Some((pw, ph));
                let max_x = (work.right - pw).max(work.left);
                let x = (anchor - pw / 2).clamp(work.left, max_x);
                let max_y = (work.bottom - ph).max(work.top);
                let raw_y = if bar.top >= (work.top + work.bottom) / 2 {
                    bar.top - ph
                } else {
                    bar.bottom
                };
                let y = raw_y.clamp(work.top, max_y);
                SetWindowPos(popup, null_mut(), x, y, 0, 0, flags);
            }
        }
    }

    // Explorer anchors some system menus to the source icon. Only follow a
    // newly opened shell menu touching that icon, never a third-party window.
    fn follow_menu(&self) {
        unsafe {
            let Some((source, pad, anchor, deadline)) = self.menu.get() else {
                return;
            };
            if std::time::Instant::now() < deadline {
                let menu = find_own_visible_menu();
                let mut rect = RECT::default();
                if menu.is_null() || GetWindowRect(menu, &mut rect) == 0 {
                    return;
                }
                InflateRect(&mut rect, pad, pad);
                if PtInRect(&rect, source) != 0 {
                    self.place_popup(menu, anchor, true);
                }
            }
            self.menu.set(None);
            let hwnd = self.window.get();
            if !hwnd.is_null() {
                KillTimer(hwnd, MENU_TIMER);
            }
        }
    }

    fn click(&self, anchor: i32, item: Button, down: u32, down_keys: usize, msg: u32, keys: usize) {
        let Some(live) = find_live_button(item.identity()) else {
            return;
        };
        unsafe {
            if live.command.is_some() {
                // Dispatch the pair together, so source capture cannot redirect the
                // physical release to a point outside the primary toolbar.
                if msg == WM_RBUTTONUP {
                    let mut source = POINT {
                        x: live.point as i16 as i32,
                        y: (live.point >> 16) as i16 as i32,
                    };
                    ClientToScreen(live.source, &mut source);
                    let primary = find(null_mut(), "Shell_TrayWnd");
                    let mut primary_rect = RECT::default();
                    let primary_height =
                        if !primary.is_null() && GetWindowRect(primary, &mut primary_rect) != 0 {
                            (primary_rect.bottom - primary_rect.top).max(0)
                        } else {
                            0
                        };
                    let primary_dpi = if !primary.is_null() {
                        GetDpiForWindow(primary).max(96)
                    } else {
                        96
                    };
                    let pad = primary_height.max((48 * primary_dpi / 96) as i32);
                    self.menu.set(Some((
                        source,
                        pad,
                        anchor,
                        std::time::Instant::now() + std::time::Duration::from_millis(800),
                    )));
                    SetTimer(self.window.get(), MENU_TIMER, 30, None);
                }
                SendMessageW(live.source, WM_MOUSEMOVE, 0, live.point);
                SendMessageW(live.source, down, down_keys, live.point);
                if let Some(after) = find_live_button(live.identity()) {
                    SendMessageW(after.source, msg, keys, after.point);
                    SendMessageW(after.source, WM_MOUSELEAVE, 0, 0);
                } else {
                    if GetCapture() == live.source {
                        ReleaseCapture();
                    }
                    SendMessageW(live.source, WM_CANCELMODE, 0, 0);
                    SendMessageW(live.source, WM_MOUSELEAVE, 0, 0);
                }
            } else if msg == WM_LBUTTONUP {
                let popup = find(null_mut(), "NotifyIconOverflowWindow");
                let open = local(popup) && IsWindowVisible(popup) != 0;
                SendMessageW(live.source, BM_CLICK, 0, 0);
                let popup = find(null_mut(), "NotifyIconOverflowWindow");
                if !open && local(popup) && IsWindowVisible(popup) != 0 {
                    self.place_popup(popup, anchor, true);
                }
            }
        }
    }
}

// A nested window message can tear down the session. Hold a strong reference
// across dispatch, and never keep the registry borrowed while calling Win32.
thread_local! {
    static TRAYS: RefCell<HashMap<usize, Weak<Tray>>> = RefCell::default();
}
fn lookup(key: usize) -> Option<Rc<Tray>> {
    TRAYS
        .try_with(|map| map.try_borrow().ok()?.get(&key)?.upgrade())
        .ok()
        .flatten()
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.close();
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
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(clock_proc), id);
            return DefSubclassProc(hwnd, msg, w, l);
        }
        let Some(tray) = lookup(key).filter(|tray| Rc::as_ptr(tray) as usize == id) else {
            return DefSubclassProc(hwnd, msg, w, l);
        };
        if !tray.closed.get()
            && msg == WM_WINDOWPOSCHANGING
            && l != 0
            && horizontal_taskbar(tray.bar)
        {
            let pos = &mut *(l as *mut WINDOWPOS);
            if let Some((x, cx)) = adjust_clock_windowpos(
                pos.x,
                pos.cx,
                pos.flags,
                tray.clock_width.get(),
                tray.width.get(),
                is_rtl(tray.bar),
            ) {
                pos.x = x;
                pos.cx = cx;
            }
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if !tray.closed.get() && msg == WM_WINDOWPOSCHANGED {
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
            WM_MOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_RBUTTONDOWN
                | WM_RBUTTONUP
                | WM_MBUTTONDOWN
                | WM_MBUTTONUP
        ) && !tray.tip.get().is_null()
        {
            if msg == WM_MOUSEMOVE {
                let hit = tray.hit(l);
                if tray.hot.get() != hit.map(|p| p.0) {
                    tray.update_tip(hit.map(|p| p.1));
                }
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
            WM_DESTROY => {
                let tip = tray.tip.replace(null_mut());
                if !tip.is_null() && local(tip) && GetWindow(tip, GW_OWNER) == tray.bar {
                    DestroyWindow(tip);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_NCDESTROY => {
                let _ = TRAYS.try_with(|map| {
                    if let Ok(mut map) = map.try_borrow_mut() {
                        map.remove(&(hwnd as usize));
                    }
                });
                tray.window.set(null_mut());
                tray.tip.set(null_mut());
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                tray.light.set(system_uses_light_theme());
                InvalidateRect(hwnd, null(), 0);
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_DPICHANGED_AFTERPARENT => {
                tray.sync_layout_if_geometry_changed();
                InvalidateRect(hwnd, null(), 0);
                0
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
            WM_TIMER if w == MENU_TIMER => {
                tray.follow_menu();
                0
            }
            WM_MOUSEMOVE => {
                let next = tray.hit(l).map(|p| p.0);
                if tray.hot.replace(next) != next {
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
                let tip = tray.tip.get();
                if !tip.is_null() {
                    SendMessageW(tip, TTM_POP, 0, 0);
                }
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
                let pressed = tray.pressed.take();
                if let Some((pressed, down, keys)) = pressed
                    && let Some((_, item)) = tray.hit(l)
                    && pressed.same_identity(item)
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
        assert_eq!(layout(0, 96, 400), (0, 0, 0));
        assert_eq!(layout(3, 120, 400), (30, 90, 3));
        assert_eq!(layout(20, 96, 400), (20, 400, 20));
        // When too many icons cannot all fit at minimum cell width, truncate trailing
        // items rather than collapsing the entire secondary tray to zero.
        assert_eq!(layout(26, 96, 400), (16, 400, 25));
        // Zero DPI falls back to 96 DPI instead of bypassing the minimum cell floor.
        assert_eq!(layout(5, 0, 10), (0, 0, 0));
        assert_eq!(layout(2, 0, 48), (24, 48, 2));
    }

    #[test]
    fn clock_windowpos_handles_swp_nomove_and_rtl() {
        // LTR shifts clock right by mirror width.
        assert_eq!(
            adjust_clock_windowpos(1000, 220, 0, 120, 100, false),
            Some((1100, 120))
        );
        // RTL leaves clock at x (mirror sits to its right).
        assert_eq!(
            adjust_clock_windowpos(0, 220, 0, 120, 100, true),
            Some((0, 120))
        );
        // SWP_NOMOVE or SWP_NOSIZE skips adjustment so the clock cannot drift.
        assert_eq!(
            adjust_clock_windowpos(1000, 220, SWP_NOMOVE, 120, 100, false),
            None
        );
        assert_eq!(
            adjust_clock_windowpos(1000, 220, SWP_NOSIZE, 120, 100, false),
            None
        );
    }

    #[test]
    fn topology_ignores_icon_animation_frame_changes() {
        let a = Button {
            source: 1 as HWND,
            command: Some(7),
            image: 1,
            point: 100,
        };
        let mut b = a;
        b.image = 2;
        assert!(!topology_changed(&[a], &[b]));
        let mut c = a;
        c.command = Some(8);
        assert!(topology_changed(&[a], &[c]));
    }
}
