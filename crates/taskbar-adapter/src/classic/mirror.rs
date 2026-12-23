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
const OVERFLOW_CLASS: &str = "LiteTray.ClassicOverflow.1";
const MK_LBUTTON_FLAG: usize = 0x0001;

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
        items.extend(toolbar_buttons(source));
    }
    items
}

fn toolbar_buttons(source: HWND) -> Vec<Button> {
    let mut items = Vec::new();
    if !local(source) {
        return items;
    }
    unsafe {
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

fn primary_tray_toolbar() -> HWND {
    let bar = find(null_mut(), "Shell_TrayWnd");
    if !local(bar) {
        return null_mut();
    }
    let area = find(bar, "TrayNotifyWnd");
    if !local(area) {
        return null_mut();
    }
    let pager = find(area, "SysPager");
    if !local(pager) {
        return null_mut();
    }
    let source = find(pager, "ToolbarWindow32");
    if local(source) { source } else { null_mut() }
}

fn overflow_toolbar() -> (HWND, HWND) {
    let popup = find(null_mut(), "NotifyIconOverflowWindow");
    if !local(popup) {
        return (null_mut(), null_mut());
    }
    let source = find(popup, "ToolbarWindow32");
    if local(source) {
        (popup, source)
    } else {
        (popup, null_mut())
    }
}

fn overflow_buttons() -> Vec<Button> {
    let (_, source) = overflow_toolbar();
    toolbar_buttons(source)
}

fn button_rect(source: HWND, command: i32) -> Option<RECT> {
    if !local(source) {
        return None;
    }
    unsafe {
        let index = SendMessageW(source, TB_COMMANDTOINDEX, command as usize, 0);
        if index < 0 {
            return None;
        }
        let mut rect = RECT::default();
        if SendMessageW(
            source,
            TB_GETITEMRECT,
            index as usize,
            (&mut rect as *mut RECT) as isize,
        ) == 0
            || rect.right <= rect.left
            || rect.bottom <= rect.top
        {
            return None;
        }
        Some(rect)
    }
}

fn find_live_button(id: (HWND, Option<i32>)) -> Option<Button> {
    if id.1.is_some() {
        toolbar_buttons(id.0)
            .into_iter()
            .find(|item| item.identity() == id)
    } else {
        buttons().into_iter().find(|item| item.identity() == id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DragTarget {
    TraySlot { index: usize, after: bool },
    Chevron,
    OverflowSlot { index: usize, after: bool },
}

#[derive(Clone, Copy)]
struct DragState {
    source_hwnd: HWND,
    item: Button,
    start_screen: POINT,
    active: bool,
    target: Option<DragTarget>,
}

fn drag_exceeded(start: POINT, current: POINT, cx_drag: i32, cy_drag: i32) -> bool {
    let dx = cx_drag.max(4);
    let dy = cy_drag.max(4);
    (current.x - start.x).abs() >= dx || (current.y - start.y).abs() >= dy
}

fn pack_lparam(x: i32, y: i32) -> Option<LPARAM> {
    let x = i16::try_from(x).ok()?;
    let y = i16::try_from(y).ok()?;
    Some(((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize)
}

fn drop_point_in_rect(rect: RECT, after: bool) -> POINT {
    let mid_y = (rect.top + rect.bottom) / 2;
    let width = rect.right - rect.left;
    let x = if width <= 4 {
        (rect.left + rect.right) / 2
    } else if after {
        rect.right - 2
    } else {
        rect.left + 2
    };
    POINT { x, y: mid_y }
}

fn tray_drop_target(x: i32, cell: i32, items: &[Button]) -> Option<DragTarget> {
    if items.is_empty() || cell <= 0 {
        return None;
    }
    let max_index = items.len() - 1;
    let index = if x < 0 {
        0
    } else {
        ((x / cell) as usize).min(max_index)
    };
    if items[index].command.is_none() {
        Some(DragTarget::Chevron)
    } else {
        let local_x = x - index as i32 * cell;
        Some(DragTarget::TraySlot {
            index,
            after: local_x >= cell / 2,
        })
    }
}

fn overflow_drop_slot(
    x: i32,
    y: i32,
    count: usize,
    cols: i32,
    cell: i32,
    pad: i32,
) -> Option<(usize, bool)> {
    if count == 0 || cols <= 0 || cell <= 0 {
        return None;
    }
    let col = ((x - pad).max(0) / cell).min(cols - 1);
    let rows = (count as i32 + cols - 1) / cols;
    let row = ((y - pad).max(0) / cell).min(rows - 1);
    let index = (row * cols + col) as usize;
    if index >= count {
        Some((count - 1, true))
    } else {
        let local_x = x - (pad + col * cell);
        Some((index, local_x >= cell / 2))
    }
}

fn overflow_grid(count: usize, dpi: u32) -> (i32, i32, i32, i32, i32, i32) {
    if count == 0 {
        return (0, 0, 0, 0, 0, 0);
    }
    let dpi = dpi.max(96);
    let cols = ((count as f64).sqrt().ceil() as i32).clamp(1, 5);
    let rows = (count as i32 + cols - 1) / cols;
    let cell = (40 * dpi / 96) as i32;
    let pad = (4 * dpi / 96) as i32;
    let width = cols * cell + pad * 2;
    let height = rows * cell + pad * 2;
    (cols, rows, cell, pad, width, height)
}

fn overflow_hit_index(
    x: i32,
    y: i32,
    count: usize,
    cols: i32,
    cell: i32,
    pad: i32,
) -> Option<usize> {
    if count == 0 || cols <= 0 || cell <= 0 || x < pad || y < pad {
        return None;
    }
    let col = (x - pad) / cell;
    let row = (y - pad) / cell;
    if col < 0 || col >= cols || row < 0 {
        return None;
    }
    let index = (row * cols + col) as usize;
    (index < count).then_some(index)
}

fn overflow_position(anchor: i32, width: i32, height: i32, bar: RECT, work: RECT) -> (i32, i32) {
    let max_x = (work.right - width).max(work.left);
    let x = (anchor - width / 2).clamp(work.left, max_x);
    let max_y = (work.bottom - height).max(work.top);
    let raw_y = if bar.top >= (work.top + work.bottom) / 2 {
        bar.top - height
    } else {
        bar.bottom
    };
    let y = raw_y.clamp(work.top, max_y);
    (x, y)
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
    module: HMODULE,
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
    drag: Cell<Option<DragState>>,
    overflow: Cell<HWND>,
    overflow_tip: Cell<HWND>,
    overflow_tip_added: Cell<bool>,
    overflow_items: Cell<Vec<Button>>,
    overflow_cols: Cell<i32>,
    overflow_cell: Cell<i32>,
    overflow_pad: Cell<i32>,
    overflow_anchor: Cell<i32>,
    overflow_hot: Cell<Option<usize>>,
    overflow_pressed: Cell<Option<(Button, u32, usize)>>,
    overflow_closed_at: Cell<Option<std::time::Instant>>,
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
                module,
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
                drag: Cell::default(),
                overflow: Cell::new(null_mut()),
                overflow_tip: Cell::new(null_mut()),
                overflow_tip_added: Cell::new(false),
                overflow_items: Cell::default(),
                overflow_cols: Cell::new(0),
                overflow_cell: Cell::new(0),
                overflow_pad: Cell::new(0),
                overflow_anchor: Cell::new(0),
                overflow_hot: Cell::default(),
                overflow_pressed: Cell::default(),
                overflow_closed_at: Cell::default(),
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
        self.cancel_drag();
        self.close_overflow();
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
            let drag = self.drag.get().filter(|d| d.active);
            for (index, item) in snapshot.iter().enumerate() {
                let x = cell * index as i32 + cell / 2;
                let highlight = if let Some(drag) = drag {
                    drag.item.same_identity(*item)
                        || (item.command.is_none() && drag.target == Some(DragTarget::Chevron))
                } else {
                    self.hot.get() == Some(index)
                };
                if highlight {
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
            if let Some(DragTarget::TraySlot { index, after }) = drag.and_then(|d| d.target)
                && index < snapshot.len()
            {
                let bar_w = (2 * dpi / 96).max(2) as i32;
                let inset = (4 * dpi / 96).max(2) as i32;
                let left = if after {
                    (cell * (index as i32 + 1) - bar_w).max(0)
                } else {
                    cell * index as i32
                };
                let bar_rect = RECT {
                    left,
                    top: bounds.top + inset,
                    right: (left + bar_w).min(bounds.right),
                    bottom: (bounds.bottom - inset).max(bounds.top + inset + 1),
                };
                let brush = CreateSolidBrush(if light { 0x222222 } else { 0x00ff_ffff });
                FillRect(dc, &bar_rect, brush);
                DeleteObject(brush);
                if buffer != 0 {
                    BufferedPaintSetAlpha(buffer, &bar_rect, 255);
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
                if self.toggle_overflow(anchor) {
                    return;
                }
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

    fn close_overflow(&self) {
        self.overflow_hot.set(None);
        self.overflow_pressed.set(None);
        self.overflow_tip_added.set(false);
        self.overflow_items.set(Vec::new());
        self.overflow_cols.set(0);
        self.overflow_cell.set(0);
        self.overflow_pad.set(0);
        unsafe {
            let tip = self.overflow_tip.replace(null_mut());
            let hwnd = self.overflow.replace(null_mut());
            if let Some(drag) = self.drag.get()
                && drag.source_hwnd == hwnd
            {
                self.drag.set(None);
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            if !tip.is_null() && local(tip) {
                DestroyWindow(tip);
            }
            if !hwnd.is_null() {
                let _ = OVERFLOWS.try_with(|map| {
                    if let Ok(mut map) = map.try_borrow_mut() {
                        map.remove(&(hwnd as usize));
                    }
                });
                if local(hwnd) {
                    DestroyWindow(hwnd);
                }
            }
        }
    }

    fn invalidate_surfaces(&self) {
        unsafe {
            let tray_hwnd = self.window.get();
            if !tray_hwnd.is_null() && local(tray_hwnd) {
                InvalidateRect(tray_hwnd, null(), 0);
            }
            let ov_hwnd = self.overflow.get();
            if !ov_hwnd.is_null() && local(ov_hwnd) {
                InvalidateRect(ov_hwnd, null(), 0);
            }
        }
    }

    fn refresh_overflow(&self) {
        let hwnd = self.overflow.get();
        if self.closed.get() || hwnd.is_null() || !local(hwnd) {
            return;
        }
        let items = overflow_buttons();
        if items.is_empty() {
            self.close_overflow();
            return;
        }
        unsafe {
            let dpi = GetDpiForWindow(self.bar).max(96);
            let (cols, _rows, cell, pad, width, height) = overflow_grid(items.len(), dpi);
            self.overflow_items.set(items);
            self.overflow_cols.set(cols);
            self.overflow_cell.set(cell);
            self.overflow_pad.set(pad);
            self.overflow_hot.set(None);
            let mut area = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut bar = RECT::default();
            if GetMonitorInfoW(
                MonitorFromWindow(self.bar, MONITOR_DEFAULTTONEAREST),
                &mut area,
            ) != 0
                && GetWindowRect(self.window.get(), &mut bar) != 0
            {
                let (x, y) =
                    overflow_position(self.overflow_anchor.get(), width, height, bar, area.rcWork);
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
            }
            InvalidateRect(hwnd, null(), 0);
        }
    }

    fn begin_drag(&self, hwnd: HWND, item: Button, l: LPARAM) {
        if item.command.is_none() {
            return;
        }
        unsafe {
            let mut pt = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            ClientToScreen(hwnd, &mut pt);
            self.drag.set(Some(DragState {
                source_hwnd: hwnd,
                item,
                start_screen: pt,
                active: false,
                target: None,
            }));
            SetCapture(hwnd);
        }
    }

    fn resolve_drag_target(&self, screen_pt: POINT) -> Option<DragTarget> {
        unsafe {
            let ov_hwnd = self.overflow.get();
            if !ov_hwnd.is_null() && local(ov_hwnd) && IsWindowVisible(ov_hwnd) != 0 {
                let mut ov_rect = RECT::default();
                if GetWindowRect(ov_hwnd, &mut ov_rect) != 0 && PtInRect(&ov_rect, screen_pt) != 0 {
                    let items = self.overflow_items.take();
                    let count = items.len();
                    self.overflow_items.set(items);
                    let slot = overflow_drop_slot(
                        screen_pt.x - ov_rect.left,
                        screen_pt.y - ov_rect.top,
                        count,
                        self.overflow_cols.get(),
                        self.overflow_cell.get(),
                        self.overflow_pad.get(),
                    );
                    if let Some((index, after)) = slot {
                        return Some(DragTarget::OverflowSlot { index, after });
                    }
                }
            }
            let tray_hwnd = self.window.get();
            if !tray_hwnd.is_null() && local(tray_hwnd) && IsWindowVisible(tray_hwnd) != 0 {
                let mut tray_rect = RECT::default();
                if GetWindowRect(tray_hwnd, &mut tray_rect) != 0 {
                    let mut hit_rect = tray_rect;
                    hit_rect.top -= 4;
                    hit_rect.bottom += 4;
                    if PtInRect(&hit_rect, screen_pt) != 0 {
                        let items = self.items.take();
                        let target =
                            tray_drop_target(screen_pt.x - tray_rect.left, self.cell.get(), &items);
                        self.items.set(items);
                        return target;
                    }
                }
            }
        }
        None
    }

    fn move_drag(&self, hwnd: HWND, l: LPARAM) -> bool {
        let Some(mut drag) = self.drag.get() else {
            return false;
        };
        if drag.source_hwnd != hwnd {
            return false;
        }
        unsafe {
            let mut pt = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            ClientToScreen(hwnd, &mut pt);
            let mut became_active = false;
            if !drag.active {
                if !drag_exceeded(
                    drag.start_screen,
                    pt,
                    GetSystemMetrics(SM_CXDRAG),
                    GetSystemMetrics(SM_CYDRAG),
                ) {
                    return false;
                }
                drag.active = true;
                became_active = true;
                self.pressed.set(None);
                self.overflow_pressed.set(None);
                let tip = self.tip.get();
                if !tip.is_null() && local(tip) {
                    SendMessageW(tip, TTM_POP, 0, 0);
                }
                let ov_tip = self.overflow_tip.get();
                if !ov_tip.is_null() && local(ov_tip) {
                    SendMessageW(ov_tip, TTM_POP, 0, 0);
                }
            }
            let next_target = self.resolve_drag_target(pt);
            if became_active || drag.target != next_target {
                drag.target = next_target;
                self.drag.set(Some(drag));
                let cursor = if next_target.is_some() {
                    IDC_ARROW
                } else {
                    IDC_NO
                };
                SetCursor(LoadCursorW(null_mut(), cursor));
                self.invalidate_surfaces();
            }
            true
        }
    }

    fn finish_drag(&self, hwnd: HWND) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
        }
        if !drag.active {
            return false;
        }
        self.invalidate_surfaces();
        if let Some(target) = drag.target {
            self.commit_drag(drag.item, target);
        }
        true
    }

    fn cancel_drag(&self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.pressed.set(None);
        self.overflow_pressed.set(None);
        unsafe {
            if GetCapture() == drag.source_hwnd {
                ReleaseCapture();
            }
        }
        if drag.active {
            self.invalidate_surfaces();
        }
    }

    /// Replays a synchronous mouse drag sequence against Explorer's real
    /// `CTrayNotify` toolbar so icon order and overflow visibility persist
    /// through the shell's own `_MoveButton` path.
    fn commit_drag(&self, item: Button, target: DragTarget) {
        struct TempShow(HWND);
        impl Drop for TempShow {
            fn drop(&mut self) {
                if !self.0.is_null() && local(self.0) {
                    unsafe {
                        SetWindowPos(
                            self.0,
                            null_mut(),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE
                                | SWP_NOSIZE
                                | SWP_NOACTIVATE
                                | SWP_NOZORDER
                                | SWP_HIDEWINDOW
                                | SWP_NOREDRAW,
                        );
                    }
                }
            }
        }

        unsafe {
            let (overflow_popup, overflow_tb) = overflow_toolbar();
            let tray_tb = primary_tray_toolbar();
            let need_show_overflow = matches!(
                target,
                DragTarget::OverflowSlot { .. } | DragTarget::Chevron
            ) || (!overflow_tb.is_null() && item.source == overflow_tb);

            let _temp_show = if need_show_overflow
                && local(overflow_popup)
                && IsWindowVisible(overflow_popup) == 0
            {
                SetWindowPos(
                    overflow_popup,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOACTIVATE
                        | SWP_NOZORDER
                        | SWP_SHOWWINDOW
                        | SWP_NOREDRAW,
                );
                TempShow(overflow_popup)
            } else {
                TempShow(null_mut())
            };

            let Some(src) = find_live_button(item.identity()) else {
                return;
            };
            if src.command.is_none() || !local(src.source) {
                return;
            }

            let (dest_tb, dest_pt) = match target {
                DragTarget::TraySlot { index, after } => {
                    if !local(tray_tb) {
                        return;
                    }
                    let items = self.items.take();
                    let target_btn = items.get(index).copied();
                    self.items.set(items);
                    let Some(target_btn) = target_btn else {
                        return;
                    };
                    if target_btn.same_identity(src) {
                        return;
                    }
                    let Some(target_cmd) = target_btn.command else {
                        return;
                    };
                    let Some(rect) = button_rect(tray_tb, target_cmd) else {
                        return;
                    };
                    (tray_tb, drop_point_in_rect(rect, after))
                }
                DragTarget::OverflowSlot { index, after } => {
                    if !local(overflow_tb) {
                        return;
                    }
                    let items = self.overflow_items.take();
                    let target_btn = items.get(index).copied();
                    self.overflow_items.set(items);
                    let Some(target_btn) = target_btn else {
                        return;
                    };
                    if target_btn.same_identity(src) {
                        return;
                    }
                    let Some(target_cmd) = target_btn.command else {
                        return;
                    };
                    let Some(rect) = button_rect(overflow_tb, target_cmd) else {
                        return;
                    };
                    (overflow_tb, drop_point_in_rect(rect, after))
                }
                DragTarget::Chevron => {
                    if !local(overflow_tb) || src.source == overflow_tb {
                        return;
                    }
                    let existing = toolbar_buttons(overflow_tb);
                    let pt = if let Some(last_cmd) = existing.last().and_then(|b| b.command)
                        && let Some(rect) = button_rect(overflow_tb, last_cmd)
                    {
                        drop_point_in_rect(rect, true)
                    } else {
                        let mut client = RECT::default();
                        if GetClientRect(overflow_tb, &mut client) == 0
                            || client.right <= client.left
                            || client.bottom <= client.top
                        {
                            return;
                        }
                        POINT {
                            x: (client.left + 4).min(client.right - 1),
                            y: (client.top + 4).min(client.bottom - 1),
                        }
                    };
                    (overflow_tb, pt)
                }
            };

            if need_show_overflow {
                let mut popup_rect = RECT::default();
                if !local(overflow_popup)
                    || GetWindowRect(overflow_popup, &mut popup_rect) == 0
                    || popup_rect.right <= popup_rect.left
                    || popup_rect.bottom <= popup_rect.top
                {
                    return;
                }
            }

            let mut mapped = dest_pt;
            if dest_tb != src.source {
                MapWindowPoints(dest_tb, src.source, &mut mapped, 1);
            }
            let Some(drop_lparam) = pack_lparam(mapped.x, mapped.y) else {
                return;
            };
            let sx = src.point as i16 as i32;
            let sy = (src.point >> 16) as i16 as i32;
            let threshold = GetSystemMetrics(SM_CXDRAG)
                .max(GetSystemMetrics(SM_CYDRAG))
                .max(4)
                + 4;
            let Some(nudge_lparam) = pack_lparam(sx + threshold, sy) else {
                return;
            };

            SendMessageW(src.source, WM_MOUSEMOVE, 0, src.point);
            SendMessageW(src.source, WM_LBUTTONDOWN, MK_LBUTTON_FLAG, src.point);
            SendMessageW(src.source, WM_MOUSEMOVE, MK_LBUTTON_FLAG, nudge_lparam);
            SendMessageW(src.source, WM_MOUSEMOVE, MK_LBUTTON_FLAG, drop_lparam);
            SendMessageW(src.source, WM_LBUTTONUP, 0, drop_lparam);
            if GetCapture() == src.source {
                ReleaseCapture();
                SendMessageW(src.source, WM_CANCELMODE, 0, 0);
            }
            SendMessageW(src.source, WM_MOUSELEAVE, 0, 0);
            drop(_temp_show);

            if self.collect() {
                let _ = trigger_relayout(&[(self.bar, self.bar)]);
            }
            self.position();
            self.invalidate_surfaces();
            self.refresh_overflow();
        }
    }

    /// Windows 10's shared `NotifyIconOverflowWindow` is laid out at the primary
    /// monitor's DPI and does not rescale when moved to a differently-scaled
    /// secondary monitor. Render a DPI-matched overflow grid for mixed-DPI displays.
    fn toggle_overflow(&self, anchor: i32) -> bool {
        if !self.overflow.get().is_null() {
            self.close_overflow();
            return true;
        }
        if let Some(closed_at) = self.overflow_closed_at.take()
            && closed_at.elapsed() < std::time::Duration::from_millis(250)
        {
            return true;
        }
        unsafe {
            let primary = find(null_mut(), "Shell_TrayWnd");
            let primary_dpi = if !primary.is_null() {
                GetDpiForWindow(primary).max(96)
            } else {
                96
            };
            let secondary_dpi = GetDpiForWindow(self.bar).max(96);
            if secondary_dpi == primary_dpi {
                return false;
            }
            let items = overflow_buttons();
            if items.is_empty() {
                return false;
            }
            let tray_hwnd = self.window.get();
            let weak = TRAYS
                .try_with(|map| map.try_borrow().ok()?.get(&(tray_hwnd as usize)).cloned())
                .ok()
                .flatten();
            let Some(weak) = weak else {
                return false;
            };
            let mut area = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut bar = RECT::default();
            if GetMonitorInfoW(
                MonitorFromWindow(self.bar, MONITOR_DEFAULTTONEAREST),
                &mut area,
            ) == 0
                || GetWindowRect(tray_hwnd, &mut bar) == 0
            {
                return false;
            }
            let name = wide(OVERFLOW_CLASS);
            let wc = WNDCLASSW {
                style: CS_DBLCLKS | CS_DROPSHADOW,
                lpfnWndProc: Some(overflow_proc),
                hInstance: self.module,
                lpszClassName: name.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return false;
            }
            let (cols, _rows, cell, pad, width, height) = overflow_grid(items.len(), secondary_dpi);
            let (x, y) = overflow_position(anchor, width, height, bar, area.rcWork);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                name.as_ptr(),
                null(),
                WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                x,
                y,
                width,
                height,
                self.bar,
                null_mut(),
                self.module,
                null(),
            );
            if hwnd.is_null() {
                return false;
            }
            let tip = CreateWindowExW(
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
                self.module,
                null(),
            );
            if !tip.is_null() {
                SendMessageW(
                    tip,
                    TTM_SETMAXTIPWIDTH,
                    0,
                    (400 * secondary_dpi / 96) as isize,
                );
            }
            self.overflow.set(hwnd);
            self.overflow_tip.set(tip);
            self.overflow_tip_added.set(false);
            self.overflow_items.set(items);
            self.overflow_cols.set(cols);
            self.overflow_cell.set(cell);
            self.overflow_pad.set(pad);
            self.overflow_anchor.set(anchor);
            self.overflow_hot.set(None);
            self.overflow_pressed.set(None);
            let _ = OVERFLOWS.try_with(|map| {
                if let Ok(mut map) = map.try_borrow_mut() {
                    map.insert(hwnd as usize, weak);
                }
            });
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            InvalidateRect(hwnd, null(), 1);
            true
        }
    }

    fn overflow_hit(&self, l: LPARAM) -> Option<(usize, Button)> {
        let x = l as i16 as i32;
        let y = (l >> 16) as i16 as i32;
        let items = self.overflow_items.take();
        let index = overflow_hit_index(
            x,
            y,
            items.len(),
            self.overflow_cols.get(),
            self.overflow_cell.get(),
            self.overflow_pad.get(),
        );
        let button = index.and_then(|i| items.get(i).copied());
        self.overflow_items.set(items);
        index.zip(button)
    }

    fn update_overflow_tip(&self, item: Option<Button>) {
        let tip = self.overflow_tip.get();
        let hwnd = self.overflow.get();
        if tip.is_null() || hwnd.is_null() {
            return;
        }
        unsafe {
            let Some(item) = item else {
                SendMessageW(tip, TTM_POP, 0, 0);
                return;
            };
            let mut text = [0u16; 256];
            if let Some(command) = item.command
                && local(item.source)
            {
                let len = SendMessageW(item.source, TB_GETBUTTONTEXTW, command as usize, 0);
                if len > 0 && (len as usize) < text.len() {
                    SendMessageW(
                        item.source,
                        TB_GETBUTTONTEXTW,
                        command as usize,
                        text.as_mut_ptr() as isize,
                    );
                }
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
            if !self.overflow_tip_added.get() {
                if SendMessageW(tip, TTM_ADDTOOLW, 0, (&tool as *const TTTOOLINFOW) as isize) != 0 {
                    self.overflow_tip_added.set(true);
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

    fn paint_overflow(&self, dc: HDC, hwnd: HWND) {
        unsafe {
            let mut bounds = RECT::default();
            if GetClientRect(hwnd, &mut bounds) == 0 || bounds.right <= 0 || bounds.bottom <= 0 {
                return;
            }
            let dpi = GetDpiForWindow(hwnd).max(96);
            let icon_size = (16 * dpi / 96) as i32;
            let cols = self.overflow_cols.get();
            let cell = self.overflow_cell.get();
            let pad = self.overflow_pad.get();
            let light = self.light.get();
            let items = self.overflow_items.take();
            let snapshot = items.clone();
            self.overflow_items.set(items);

            let mem = CreateCompatibleDC(dc);
            let bmp = if !mem.is_null() {
                CreateCompatibleBitmap(dc, bounds.right, bounds.bottom)
            } else {
                null_mut()
            };
            let old_bmp = if !mem.is_null() && !bmp.is_null() {
                SelectObject(mem, bmp)
            } else {
                null_mut()
            };
            let target = if !old_bmp.is_null() { mem } else { dc };

            let bg = CreateSolidBrush(if light { 0xf2f2f2 } else { 0x2b2b2b });
            FillRect(target, &bounds, bg);
            DeleteObject(bg);

            let border = CreateSolidBrush(if light { 0xcccccc } else { 0x454545 });
            FrameRect(target, &bounds, border);
            DeleteObject(border);

            let drag = self.drag.get().filter(|d| d.active);
            if cols > 0 && cell > 0 {
                for (index, item) in snapshot.iter().enumerate() {
                    let col = index as i32 % cols;
                    let row = index as i32 / cols;
                    let left = pad + col * cell;
                    let top = pad + row * cell;
                    let highlight = if let Some(drag) = drag {
                        drag.item.same_identity(*item)
                    } else {
                        self.overflow_hot.get() == Some(index)
                    };
                    if highlight {
                        let rect = RECT {
                            left,
                            top,
                            right: left + cell,
                            bottom: top + cell,
                        };
                        let brush = CreateSolidBrush(if light { 0xdadada } else { 0x3d3d3d });
                        FillRect(target, &rect, brush);
                        DeleteObject(brush);
                    }
                    if local(item.source) {
                        let images = SendMessageW(item.source, TB_GETIMAGELIST, 0, 0) as HIMAGELIST;
                        if images != 0 {
                            let icon = ImageList_GetIcon(images, item.image, ILD_TRANSPARENT);
                            if !icon.is_null() {
                                let dst_x = left + (cell - icon_size) / 2;
                                let dst_y = top + (cell - icon_size) / 2;
                                DrawIconEx(
                                    target,
                                    dst_x,
                                    dst_y,
                                    icon,
                                    icon_size,
                                    icon_size,
                                    0,
                                    null_mut(),
                                    DI_NORMAL,
                                );
                                DestroyIcon(icon);
                            }
                        }
                    }
                }
                if let Some(DragTarget::OverflowSlot { index, after }) = drag.and_then(|d| d.target)
                    && index < snapshot.len()
                {
                    let col = index as i32 % cols;
                    let row = index as i32 / cols;
                    let bar_w = (2 * dpi / 96).max(2) as i32;
                    let inset = (6 * dpi / 96).max(3) as i32;
                    let left = if after {
                        pad + (col + 1) * cell - bar_w
                    } else {
                        pad + col * cell
                    };
                    let top = pad + row * cell + inset;
                    let bar_rect = RECT {
                        left: left.clamp(bounds.left + 1, bounds.right - bar_w - 1),
                        top,
                        right: (left + bar_w).min(bounds.right - 1),
                        bottom: (pad + (row + 1) * cell - inset).max(top + 1),
                    };
                    let brush = CreateSolidBrush(if light { 0x222222 } else { 0x00ff_ffff });
                    FillRect(target, &bar_rect, brush);
                    DeleteObject(brush);
                }
            }

            if !old_bmp.is_null() {
                BitBlt(dc, 0, 0, bounds.right, bounds.bottom, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old_bmp);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
        }
    }
}

// A nested window message can tear down the session. Hold a strong reference
// across dispatch, and never keep the registry borrowed while calling Win32.
thread_local! {
    static TRAYS: RefCell<HashMap<usize, Weak<Tray>>> = RefCell::default();
    static OVERFLOWS: RefCell<HashMap<usize, Weak<Tray>>> = RefCell::default();
}
fn lookup(key: usize) -> Option<Rc<Tray>> {
    TRAYS
        .try_with(|map| map.try_borrow().ok()?.get(&key)?.upgrade())
        .ok()
        .flatten()
}
fn lookup_overflow(key: usize) -> Option<Rc<Tray>> {
    OVERFLOWS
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
            && !tray.drag.get().is_some_and(|d| d.active)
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
            WM_MOUSEACTIVATE if !tray.overflow.get().is_null() => MA_NOACTIVATE as isize,
            WM_SETCURSOR => {
                if let Some(drag) = tray.drag.get()
                    && drag.active
                {
                    let cursor = if drag.target.is_some() {
                        IDC_ARROW
                    } else {
                        IDC_NO
                    };
                    SetCursor(LoadCursorW(null_mut(), cursor));
                    return 1;
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                tray.cancel_drag();
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KEYDOWN if w == VK_ESCAPE as usize => {
                tray.cancel_drag();
                0
            }
            WM_DESTROY => {
                tray.cancel_drag();
                tray.close_overflow();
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
                let ov = tray.overflow.get();
                if !ov.is_null() && local(ov) {
                    InvalidateRect(ov, null(), 0);
                }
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
                if tray.move_drag(hwnd, l) {
                    return 0;
                }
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
                if tray.drag.get().is_none() {
                    tray.pressed.set(None);
                }
                InvalidateRect(hwnd, null(), 1);
                0
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK
            | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK => {
                if let Some((_, item)) = tray.hit(l) {
                    tray.pressed.set(Some((item, msg, w)));
                    if msg == WM_LBUTTONDOWN && item.command.is_some() {
                        tray.begin_drag(hwnd, item, l);
                    }
                }
                0
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                if msg == WM_LBUTTONUP && tray.finish_drag(hwnd) {
                    return 0;
                }
                let pressed = tray.pressed.take();
                if let Some((pressed, down, keys)) = pressed
                    && let Some((_, item)) = tray.hit(l)
                    && pressed.same_identity(item)
                    && (msg == down + 1 || msg + 1 == down)
                {
                    if item.command.is_some() {
                        tray.close_overflow();
                    }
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

unsafe extern "system" fn overflow_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(tray) = lookup_overflow(hwnd as usize) else {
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
        ) && !tray.overflow_tip.get().is_null()
            && !tray.drag.get().is_some_and(|d| d.active)
        {
            if msg == WM_MOUSEMOVE {
                let hit = tray.overflow_hit(l);
                if tray.overflow_hot.get() != hit.map(|p| p.0) {
                    tray.update_overflow_tip(hit.map(|p| p.1));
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
                tray.overflow_tip.get(),
                TTM_RELAYEVENT,
                0,
                (&event as *const MSG) as isize,
            );
        }
        match msg {
            WM_SETCURSOR => {
                if let Some(drag) = tray.drag.get()
                    && drag.active
                {
                    let cursor = if drag.target.is_some() {
                        IDC_ARROW
                    } else {
                        IDC_NO
                    };
                    SetCursor(LoadCursorW(null_mut(), cursor));
                    return 1;
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                tray.cancel_drag();
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_ACTIVATE if (w & 0xffff) == WA_INACTIVE as usize => {
                tray.cancel_drag();
                tray.overflow_closed_at.set(Some(std::time::Instant::now()));
                tray.close_overflow();
                0
            }
            WM_KEYDOWN if w == VK_ESCAPE as usize => {
                if tray.drag.get().is_some() {
                    tray.cancel_drag();
                } else {
                    tray.close_overflow();
                }
                0
            }
            WM_DESTROY => {
                let tip = tray.overflow_tip.replace(null_mut());
                if !tip.is_null() && local(tip) {
                    DestroyWindow(tip);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_NCDESTROY => {
                let _ = OVERFLOWS.try_with(|map| {
                    if let Ok(mut map) = map.try_borrow_mut() {
                        map.remove(&(hwnd as usize));
                    }
                });
                if tray.overflow.get() == hwnd {
                    tray.overflow.set(null_mut());
                    tray.overflow_tip.set(null_mut());
                    tray.overflow_tip_added.set(false);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                if !dc.is_null() {
                    tray.paint_overflow(dc, hwnd);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE => {
                if tray.move_drag(hwnd, l) {
                    return 0;
                }
                let next = tray.overflow_hit(l).map(|p| p.0);
                if tray.overflow_hot.replace(next) != next {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSELEAVE => {
                let tip = tray.overflow_tip.get();
                if !tip.is_null() {
                    SendMessageW(tip, TTM_POP, 0, 0);
                }
                tray.overflow_hot.set(None);
                if tray.drag.get().is_none() {
                    tray.overflow_pressed.set(None);
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK
            | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK => {
                if let Some((_, item)) = tray.overflow_hit(l) {
                    tray.overflow_pressed.set(Some((item, msg, w)));
                    if msg == WM_LBUTTONDOWN && item.command.is_some() {
                        tray.begin_drag(hwnd, item, l);
                    }
                }
                0
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                if msg == WM_LBUTTONUP && tray.finish_drag(hwnd) {
                    return 0;
                }
                let pressed = tray.overflow_pressed.take();
                if let Some((pressed, down, keys)) = pressed
                    && let Some((_, item)) = tray.overflow_hit(l)
                    && pressed.same_identity(item)
                    && (msg == down + 1 || msg + 1 == down)
                {
                    let mut pt = POINT {
                        x: l as i16 as i32,
                        y: (l >> 16) as i16 as i32,
                    };
                    ClientToScreen(hwnd, &mut pt);
                    tray.close_overflow();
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
    fn overflow_grid_and_hit_scale_with_secondary_dpi() {
        assert_eq!(overflow_grid(0, 144), (0, 0, 0, 0, 0, 0));
        // 17 icons at 150% (144 DPI): 5x4 grid, 60px cells, 6px padding -> 312x252.
        assert_eq!(overflow_grid(17, 144), (5, 4, 60, 6, 312, 252));
        // 4 icons at 100% (96 DPI): 2x2 grid, 40px cells, 4px padding -> 88x88.
        assert_eq!(overflow_grid(4, 96), (2, 2, 40, 4, 88, 88));
        // Hit testing respects padding and trailing empty cells.
        assert_eq!(overflow_hit_index(2, 2, 17, 5, 60, 6), None);
        assert_eq!(overflow_hit_index(6, 6, 17, 5, 60, 6), Some(0));
        assert_eq!(overflow_hit_index(66, 6, 17, 5, 60, 6), Some(1));
        assert_eq!(overflow_hit_index(66, 186, 17, 5, 60, 6), Some(16));
        assert_eq!(overflow_hit_index(126, 186, 17, 5, 60, 6), None);
        // Bottom taskbar places overflow right above the bar, clamped to work area.
        let bar = RECT {
            left: 3200,
            top: 3754,
            right: 3550,
            bottom: 3800,
        };
        let work = RECT {
            left: 0,
            top: 1400,
            right: 3840,
            bottom: 3754,
        };
        assert_eq!(overflow_position(3300, 312, 252, bar, work), (3144, 3502));
        assert_eq!(overflow_position(3820, 312, 252, bar, work), (3528, 3502));
    }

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

    #[test]
    fn drag_helpers_compute_thresholds_packing_and_drop_slots() {
        let start = POINT { x: 100, y: 200 };
        assert!(!drag_exceeded(start, POINT { x: 103, y: 203 }, 4, 4));
        assert!(drag_exceeded(start, POINT { x: 104, y: 200 }, 4, 4));
        assert!(drag_exceeded(start, POINT { x: 100, y: 196 }, 4, 4));
        assert!(!drag_exceeded(start, POINT { x: 103, y: 200 }, 0, 0));

        // Signed 16-bit packing preserves negative cross-monitor offsets and rejects overflow.
        let packed = pack_lparam(-2224, 1500).expect("valid i16 pair");
        assert_eq!(packed as i16 as i32, -2224);
        assert_eq!((packed >> 16) as i16 as i32, 1500);
        assert_eq!(pack_lparam(40_000, 0), None);
        assert_eq!(pack_lparam(0, -40_000), None);

        let rect = RECT {
            left: 40,
            top: 0,
            right: 80,
            bottom: 40,
        };
        let before = drop_point_in_rect(rect, false);
        assert_eq!((before.x, before.y), (42, 20));
        let after = drop_point_in_rect(rect, true);
        assert_eq!((after.x, after.y), (78, 20));

        let chevron = Button {
            source: 1 as HWND,
            command: None,
            image: -1,
            point: 0,
        };
        let icon_a = Button {
            source: 2 as HWND,
            command: Some(10),
            image: 0,
            point: 0,
        };
        let icon_b = Button {
            source: 2 as HWND,
            command: Some(11),
            image: 1,
            point: 0,
        };
        let items = [chevron, icon_a, icon_b];
        assert_eq!(tray_drop_target(10, 36, &items), Some(DragTarget::Chevron));
        assert_eq!(
            tray_drop_target(40, 36, &items),
            Some(DragTarget::TraySlot {
                index: 1,
                after: false
            })
        );
        assert_eq!(
            tray_drop_target(60, 36, &items),
            Some(DragTarget::TraySlot {
                index: 1,
                after: true
            })
        );
        assert_eq!(
            tray_drop_target(999, 36, &items),
            Some(DragTarget::TraySlot {
                index: 2,
                after: true
            })
        );

        // 17 icons in 5x4 grid (60px cells, 6px pad): trailing empty cell appends after index 16.
        assert_eq!(overflow_drop_slot(10, 10, 17, 5, 60, 6), Some((0, false)));
        assert_eq!(overflow_drop_slot(50, 10, 17, 5, 60, 6), Some((0, true)));
        assert_eq!(overflow_drop_slot(250, 200, 17, 5, 60, 6), Some((16, true)));
        assert_eq!(overflow_drop_slot(10, 10, 0, 5, 60, 6), None);
    }
}
