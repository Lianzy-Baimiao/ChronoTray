//! Calendar flyout composition. The miniature follows the unsaved controls.
use super::*;
use config::{CalendarLayout, PanelContent, PanelModule, PanelModule::*};
use panel_layout::Layout;

pub(super) const CHECK: u16 = 240;
pub(super) const UP: u16 = CHECK + 6;
pub(super) const DOWN: u16 = UP + 6;
pub(super) const RESET: u16 = DOWN + 6;
pub(super) const GRIP: u16 = RESET + 1;
pub(super) const LAYOUT: u16 = 566;
pub(super) const MOVE_MODULE: u32 = WM_APP + 120;
const ROWS: u16 = UP - CHECK;
const PREVIEW: u16 = appearance_settings::PREVIEW;
#[derive(Clone, Copy)]
struct Drag {
    source: HWND,
    from: u16,
    to: Option<u16>,
    click_bounds: Option<RECT>,
}
thread_local! {
    static DRAG: Cell<Option<Drag>> = const {Cell::new(None)};
    static ACTIVE: Cell<Option<u16>> = const {Cell::new(None)};
}

pub(super) fn highlighted(id: u16) -> bool {
    ACTIVE.get().is_some_and(|row| id == CHECK + row)
}

fn move_module(content: &mut PanelContent, from: u16, to: u16) {
    if from == to || from >= ROWS || to >= ROWS {
        return;
    }
    let range = from.min(to) as usize..=from.max(to) as usize;
    if from < to {
        content.0[range].rotate_left(1);
    } else {
        content.0[range].rotate_right(1);
    }
}

unsafe fn highlight(parent: HWND, row: Option<u16>) {
    unsafe {
        let before = ACTIVE.replace(row);
        if before == row {
            return;
        }
        for index in [before, row].into_iter().flatten() {
            for base in [GRIP, CHECK, UP, DOWN] {
                let control = GetDlgItem(parent, (base + index) as i32);
                if !control.is_null() {
                    InvalidateRect(control, null(), 0);
                }
            }
        }
        let sample = GetDlgItem(parent, PREVIEW as i32);
        if !sample.is_null() {
            InvalidateRect(sample, null(), 0);
        }
    }
}

// Compare screen coordinates of the native controls. This also follows a
// scrolled page and the window's current per-monitor DPI.
unsafe fn destination(grip: HWND, l: LPARAM) -> Option<u16> {
    unsafe {
        let parent = GetParent(grip);
        let mut pt = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        ClientToScreen(grip, &mut pt);
        let mut start = RECT::default();
        let mut end = RECT::default();
        GetWindowRect(GetDlgItem(parent, GRIP as i32), &mut start);
        GetWindowRect(GetDlgItem(parent, (DOWN + ROWS - 1) as i32), &mut end);
        let step = (end.top - start.top + i32::from(ROWS - 1) / 2) / i32::from(ROWS - 1);
        if step <= 0 || pt.x < start.left - step || pt.x > end.right + step {
            return None;
        }
        let row = (pt.y - (start.top + start.bottom) / 2 + step / 2).div_euclid(step);
        (0..i32::from(ROWS)).contains(&row).then_some(row as u16)
    }
}

unsafe extern "system" fn row_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let row = data as u16;
        let parent = GetParent(hwnd);
        let grip = GetDlgCtrlID(hwnd) == i32::from(GRIP + row);
        let dragging = DRAG.get().is_some_and(|drag| drag.source == hwnd);
        match msg {
            WM_SETCURSOR if grip => {
                SetCursor(LoadCursorW(null_mut(), IDC_SIZENS));
                return 1;
            }
            WM_GETDLGCODE if dragging => return DLGC_WANTALLKEYS as isize,
            WM_LBUTTONDOWN if grip => {
                SetFocus(hwnd);
                SetCapture(hwnd);
                if GetCapture() == hwnd {
                    DRAG.set(Some(Drag {
                        source: hwnd,
                        from: row,
                        to: Some(row),
                        click_bounds: None,
                    }));
                    highlight(parent, Some(row));
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            WM_MOUSEMOVE if dragging => {
                let to = destination(hwnd, l);
                DRAG.set(DRAG.get().map(|drag| Drag { to, ..drag }));
                highlight(parent, to);
                return 0;
            }
            WM_LBUTTONUP if dragging => {
                let to = destination(hwnd, l);
                ReleaseCapture();
                if let Some(target) = to.filter(|target| *target != row) {
                    SendMessageW(
                        GetAncestor(parent, GA_ROOT),
                        MOVE_MODULE,
                        row as usize,
                        target as isize,
                    );
                }
                return 0;
            }
            WM_KEYDOWN if dragging && w == VK_ESCAPE as usize => {
                ReleaseCapture();
                return 0;
            }
            WM_CANCELMODE if dragging => {
                ReleaseCapture();
                return 0;
            }
            WM_CAPTURECHANGED if dragging => {
                DRAG.set(None);
                highlight(parent, None);
                InvalidateRect(hwnd, null(), 0);
            }
            WM_MOUSEMOVE | WM_SETFOCUS if DRAG.get().is_none() => {
                highlight(parent, Some(row));
            }
            WM_MOUSELEAVE | WM_KILLFOCUS if ACTIVE.get() == Some(row) && DRAG.get().is_none() => {
                highlight(parent, None)
            }
            WM_NCDESTROY => {
                if dragging {
                    DRAG.set(None);
                }
                if grip {
                    ACTIVE.set(None);
                }
                RemoveWindowSubclass(hwnd, Some(row_proc), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

fn name(module: PanelModule) -> &'static str {
    match module {
        Calendar => "月历",
        Weather => "天气",
        Lunar => "农历信息",
        Agenda => "日程与待办",
        History => "往年今日",
        Almanac => "黄历宜忌",
    }
}

struct Canvas {
    preview: dashboard::Preview,
    frame: Option<(PanelContent, i32, i32, design::PaintBuffer)>,
    content: PanelContent,
    stacked: bool,
    preview_bounds: RECT,
    regions: [Option<RECT>; ROWS as usize],
    editable: bool,
}

fn contains(r: RECT, x: i32, y: i32) -> bool {
    (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
}

unsafe fn canvas_row(hwnd: HWND, x: i32, y: i32) -> Option<u16> {
    let mut row = None;
    unsafe {
        with_canvas(hwnd, |canvas| {
            if canvas.editable {
                row = canvas
                    .regions
                    .iter()
                    .position(|area| area.is_some_and(|r| contains(r, x, y)))
                    .map(|i| i as u16);
            }
        });
    }
    row
}

const CANVAS_ID: usize = 46;
unsafe extern "system" fn canvas_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let parent = GetParent(hwnd);
        let x = l as i16 as i32;
        let y = (l >> 16) as i16 as i32;
        if let Some(mut drag) = DRAG.get().filter(|d| d.source == hwnd) {
            match msg {
                WM_GETDLGCODE => return DLGC_WANTALLKEYS as isize,
                WM_MOUSEMOVE | WM_LBUTTONUP => {
                    if drag.click_bounds.is_some_and(|r| !contains(r, x, y)) {
                        drag.click_bounds = None;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    if drag.click_bounds.is_none() {
                        drag.to = canvas_row(hwnd, x, y);
                        DRAG.set(Some(drag));
                        highlight(parent, drag.to);
                        SetCursor(LoadCursorW(
                            null_mut(),
                            if drag.to.is_some() {
                                IDC_SIZEALL
                            } else {
                                IDC_NO
                            },
                        ));
                    }
                    if msg == WM_LBUTTONUP {
                        ReleaseCapture();
                        if drag.click_bounds.is_some() {
                            SendMessageW(parent, WM_COMMAND, PREVIEW as usize, hwnd as isize);
                        } else if let Some(to) = drag.to.filter(|&to| to != drag.from) {
                            SendMessageW(
                                GetAncestor(parent, GA_ROOT),
                                MOVE_MODULE,
                                drag.from as usize,
                                to as isize,
                            );
                        }
                    }
                    return 0;
                }
                WM_CANCELMODE | WM_KEYDOWN if msg == WM_CANCELMODE || w == VK_ESCAPE as usize => {
                    ReleaseCapture();
                    return 0;
                }
                WM_CAPTURECHANGED | WM_NCDESTROY => {
                    DRAG.set(None);
                    highlight(parent, None);
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {}
            }
        } else if DRAG.get().is_none() {
            match msg {
                WM_LBUTTONDOWN => {
                    let Some(from) = canvas_row(hwnd, x, y) else {
                        let mut preview = false;
                        with_canvas(hwnd, |canvas| {
                            preview = contains(canvas.preview_bounds, x, y);
                        });
                        if preview {
                            return DefSubclassProc(hwnd, msg, w, l);
                        }
                        return interface::drag_background(hwnd, l);
                    };
                    SetFocus(hwnd);
                    SetCapture(hwnd);
                    if GetCapture() == hwnd {
                        let dpi = GetDpiForWindow(hwnd);
                        let dx = GetSystemMetricsForDpi(SM_CXDRAG, dpi).max(1);
                        let dy = GetSystemMetricsForDpi(SM_CYDRAG, dpi).max(1);
                        DRAG.set(Some(Drag {
                            source: hwnd,
                            from,
                            to: Some(from),
                            click_bounds: Some(design::rect(
                                x - dx,
                                y - dy,
                                dx * 2 + 1,
                                dy * 2 + 1,
                            )),
                        }));
                        highlight(parent, Some(from));
                        return 0;
                    }
                }
                WM_MOUSEMOVE => highlight(parent, canvas_row(hwnd, x, y)),
                WM_MOUSELEAVE => highlight(parent, None),
                _ => {}
            }
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(canvas_proc), id);
            drop(Box::from_raw(data as *mut RefCell<Canvas>));
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
unsafe fn with_canvas(hwnd: HWND, f: impl FnOnce(&mut Canvas)) {
    unsafe {
        let mut data = 0;
        if GetWindowSubclass(hwnd, Some(canvas_proc), CANVAS_ID, &mut data) != 0
            && let Some(cell) = (data as *const RefCell<Canvas>).as_ref()
            && let Ok(mut canvas) = cell.try_borrow_mut()
        {
            f(&mut canvas);
        }
    }
}
impl App {
    pub(super) unsafe fn prewarm_canvas(&self) {
        unsafe {
            self.update_canvas();
            let button = self.field(PREVIEW);
            let mut bounds = RECT::default();
            if GetClientRect(button, &mut bounds) == 0 {
                return;
            }
            if let Some(buffer) = design::PaintBuffer::offscreen(bounds.right, bounds.bottom) {
                // The hidden page cannot receive WM_DRAWITEM through the selected
                // page's dispatcher, so prime just this preview while idle.
                draw(
                    &DRAWITEMSTRUCT {
                        CtlType: ODT_BUTTON,
                        CtlID: PREVIEW.into(),
                        hwndItem: button,
                        hDC: buffer.dc,
                        rcItem: bounds,
                        ..std::mem::zeroed()
                    },
                    self.dark(),
                );
            }
        }
    }

    /// Both editors share the same inset as page::finish. Use the actual
    /// viewport so navigation position and font scale also affect the preview.
    pub(super) unsafe fn create_canvas(&mut self, c: &Config, width: i32) -> i32 {
        unsafe {
            let mut viewport = RECT::default();
            GetClientRect(self.page_host, &mut viewport);
            let height =
                (viewport.bottom * 96 / interface::layout_dpi(self.dpi) as i32 - 40).max(566);
            let button = self.control(
                "BUTTON",
                "打开实际预览",
                PREVIEW,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                224,
                80,
                width,
                height,
            );
            let canvas = Box::new(RefCell::new(Canvas {
                preview: dashboard::Preview::new(self),
                frame: None,
                content: c.interface.panel_content,
                stacked: c.interface.calendar_layout == CalendarLayout::Stacked,
                preview_bounds: RECT::default(),
                regions: [None; ROWS as usize],
                editable: self.page == settings::PANEL,
            }));
            let ptr = Box::into_raw(canvas);
            if SetWindowSubclass(button, Some(canvas_proc), CANVAS_ID, ptr as usize) == 0 {
                drop(Box::from_raw(ptr));
            }
            height
        }
    }
    pub(super) unsafe fn update_canvas(&self) {
        unsafe {
            let button = self.field(PREVIEW);
            with_canvas(button, |canvas| {
                let content = self.draft.interface.panel_content;
                let stacked = self.draft.interface.calendar_layout == CalendarLayout::Stacked;
                if canvas.preview.sync(self)
                    || canvas.content != content
                    || canvas.stacked != stacked
                {
                    canvas.content = content;
                    canvas.stacked = stacked;
                    canvas.frame = None;
                    InvalidateRect(button, null(), 0);
                }
            });
        }
    }

    pub(super) unsafe fn panel_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let total = width - 260;
            let half = (total * 39 / 100).clamp(320, 416);
            let left = 224 + total - half;
            let height = self.create_canvas(c, total - half - 28);
            let extra = (height - 566).min(144);
            let modules_end = extra * 2 / 3;
            self.section("弹层模块", left, 86, half - 144);
            self.button("恢复默认", RESET, left + half - 138, 80, 138);
            for (row, item) in c.interface.panel_content.0.iter().enumerate() {
                let y = 132 + row as i32 * (46 * 6 + modules_end) / 6;
                let index = row as u16;
                self.check(
                    name(item.module),
                    item.visible,
                    CHECK + index,
                    left + 36,
                    y + 3,
                    half - 100,
                );
                let grip = self.control(
                    "BUTTON",
                    "拖动排序",
                    GRIP + index,
                    BS_OWNERDRAW as u32,
                    left,
                    y,
                    30,
                    34,
                );
                SetWindowSubclass(grip, Some(row_proc), 45, row);
                SetWindowSubclass(self.field(CHECK + index), Some(design::hover_proc), 2, 0);
                SetWindowSubclass(self.field(CHECK + index), Some(row_proc), 45, row);
                for (base, caption, offset, enabled) in [
                    (UP, "上移", 60, row > 0),
                    (
                        DOWN,
                        "下移",
                        28,
                        row + 1 < c.interface.panel_content.0.len(),
                    ),
                ] {
                    let button = self.button(caption, base + index, left + half - offset, y, 28);
                    SetWindowSubclass(button, Some(row_proc), 45, row);
                    EnableWindow(button, enabled as i32);
                }
            }
            self.divider(left, 414 + modules_end, half);
            let layout_y = 438 + extra * 3 / 4;
            self.label("排列方式", left, layout_y + 6, half - 174, 26);
            self.combo(
                &["左右布局", "上下布局"],
                c.interface.calendar_layout as usize,
                LAYOUT,
                left + half - 166,
                layout_y,
                166,
            );
            self.divider(left, 496 + extra * 5 / 6, half);
            self.section("月份视图", left, 518 + extra * 5 / 6, half);
            self.check(
                "日期格显示农历",
                c.clock.show_lunar,
                204,
                left,
                564 + extra * 11 / 12,
                half,
            );
            self.check(
                "悬停日期显示黄历",
                c.clock.show_almanac,
                220,
                left,
                608 + extra,
                half,
            );
        }
    }

    pub(super) fn collect_panel(&self, c: &mut Config) {
        for (row, item) in c.interface.panel_content.0.iter_mut().enumerate() {
            item.visible = self.checked(CHECK + row as u16);
        }
        c.interface.calendar_layout = if self.selected(LAYOUT) == 1 {
            CalendarLayout::Stacked
        } else {
            CalendarLayout::SideBySide
        };
        c.clock.show_lunar = self.checked(204);
        c.clock.show_almanac = self.checked(220);
    }

    pub(super) unsafe fn drag_module(&mut self, from: u16, to: u16) {
        unsafe {
            if from >= ROWS || to >= ROWS || from == to {
                return;
            }
            if let Err(error) = self.collect_page() {
                self.set_status(error);
                return;
            }
            move_module(&mut self.draft.interface.panel_content, from, to);
            self.refresh_rows();
            SetFocus(self.field(CHECK + to));
        }
    }
    pub(super) unsafe fn edit_panel(&mut self, id: u16) {
        unsafe {
            if let Err(error) = self.collect_page() {
                self.set_status(error);
                return;
            }
            let mut focus = None;
            if id == RESET {
                let defaults = Config::default();
                self.draft.clock.show_lunar = defaults.clock.show_lunar;
                self.draft.clock.show_almanac = defaults.clock.show_almanac;
                for (id, enabled) in [
                    (204, defaults.clock.show_lunar),
                    (220, defaults.clock.show_almanac),
                ] {
                    SendMessageW(self.field(id), BM_SETCHECK, enabled as usize, 0);
                }
                self.draft.interface.panel_content = PanelContent::default();
                self.draft.interface.calendar_layout = CalendarLayout::default();
                SendMessageW(self.field(LAYOUT), CB_SETCURSEL, 0, 0);
            } else if (UP..RESET).contains(&id) {
                let base = if id < DOWN { UP } else { DOWN };
                let row = id - base;
                let target = if base == UP {
                    row.checked_sub(1)
                } else {
                    Some(row + 1)
                };
                let Some(target) = target.filter(|i| *i < DOWN - UP) else {
                    return;
                };
                move_module(&mut self.draft.interface.panel_content, row, target);
                let next = self.field(base + target);
                focus = Some(if IsWindowEnabled(next) != 0 {
                    next
                } else {
                    self.field(CHECK + target)
                });
            }
            self.refresh_rows();
            if let Some(next) = focus {
                SetFocus(next);
            }
        }
    }
    unsafe fn refresh_rows(&self) {
        unsafe {
            for (row, item) in self.draft.interface.panel_content.0.iter().enumerate() {
                let check = self.field(CHECK + row as u16);
                set_text(check, name(item.module));
                SendMessageW(
                    check,
                    BM_SETCHECK,
                    if item.visible {
                        BST_CHECKED as usize
                    } else {
                        0
                    },
                    0,
                );
            }
            self.update_canvas();
            InvalidateRect(self.field(PREVIEW), null(), 0);
        }
    }
}

pub(super) unsafe fn draw(item: &DRAWITEMSTRUCT, dark: bool) -> bool {
    unsafe {
        let id = item.CtlID as u16;
        let grip = (GRIP..GRIP + ROWS).contains(&id);
        if id != PREVIEW && !(UP..RESET).contains(&id) && !grip {
            return false;
        }
        let t = design::Theme::new(dark);
        let dpi = interface::layout_dpi(GetDpiForWindow(item.hwndItem).max(96)) as i32;
        let s = |n: i32| n * dpi / 96;
        let hover = !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
        let focus = item.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
        let active = hover || focus || item.itemState & ODS_SELECTED != 0;
        let dc = item.hDC;
        let r = item.rcItem;
        design::fill(dc, r, t.surface);
        let flags = DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        if grip {
            let row = id - GRIP;
            let target = DRAG.get().is_some_and(|drag| drag.to == Some(row));
            if target {
                design::rounded(dc, r, t.tint, t.tint, s(10));
            }
            let color = if active || target || ACTIVE.get() == Some(row) {
                t.accent
            } else {
                t.muted
            };
            for dot in 0..6 {
                let size = s(3).max(2);
                let bounds = design::rect(
                    (r.left + r.right - size) / 2 + s((dot % 2) * 6 - 3),
                    (r.top + r.bottom - size) / 2 + s((dot / 2 - 1) * 6),
                    size,
                    size,
                );
                design::rounded(dc, bounds, color, color, size);
            }
            return true;
        }
        if id != PREVIEW {
            let row = if id < DOWN { id - UP } else { id - DOWN };
            if item.itemState & ODS_DISABLED == 0
                && (active || ACTIVE.get() == Some(row) || t.high_contrast)
            {
                if active {
                    design::rounded(dc, r, t.tint, if focus { t.accent } else { t.tint }, s(9));
                }
                let font = make_font(s(13), 400, "Segoe MDL2 Assets");
                design::text(
                    dc,
                    if id < DOWN { "\u{e70e}" } else { "\u{e70d}" },
                    r,
                    font,
                    if active { t.accent } else { t.muted },
                    flags,
                );
                DeleteObject(font);
            }
            return true;
        }
        with_canvas(item.hwndItem, |canvas| {
            let mut content = canvas.content;
            // List handles have fixed targets, so reflow the preview as they move.
            // For direct manipulation, keep the targets under the pointer until drop.
            let gesture = DRAG
                .get()
                .filter(|d| canvas.editable && d.click_bounds.is_none());
            let direct = gesture.filter(|d| d.source == item.hwndItem);
            if let Some(drag) = gesture.filter(|d| d.source != item.hwndItem)
                && let Some(to) = drag.to
            {
                move_module(&mut content, drag.from, to);
            }
            let layout = Layout::arrange(content, canvas.stacked);
            let w = r.right - r.left;
            let h = r.bottom - r.top - s(34);
            let scale = ((w - s(14)) as f64 / layout.width as f64)
                .min((h - s(14)) as f64 / layout.height as f64)
                .min(dpi as f64 / 96.);
            let px = |n: i32| (n as f64 * scale).round() as i32;
            let left = r.left + (w - px(layout.width)) / 2;
            let top = r.top + (h - px(layout.height)) / 2;
            let bounds = design::rect(left, top, px(layout.width), px(layout.height));
            let mut border = bounds;
            InflateRect(&mut border, s(5), s(5));
            design::rounded(
                dc,
                border,
                t.surface,
                if active { t.accent } else { t.border },
                s(12),
            );
            let width = bounds.right - bounds.left;
            let height = bounds.bottom - bounds.top;
            if !canvas
                .frame
                .as_ref()
                .is_some_and(|(previous, w, h, _)| (*previous, *w, *h) == (content, width, height))
            {
                canvas.frame = design::PaintBuffer::offscreen(width, height).map(|frame| {
                    canvas
                        .preview
                        .paint(frame.dc, design::rect(0, 0, width, height), layout);
                    (content, width, height, frame)
                });
            }
            if let Some((_, _, _, frame)) = &canvas.frame {
                frame.copy_to(dc, left, top);
            } else {
                canvas.preview.paint(dc, bounds, layout);
            }
            if canvas.editable && gesture.is_none() {
                canvas.regions = content.0.map(|item| {
                    layout.cell(item.module).map(|area| RECT {
                        left: left + px(area.left),
                        top: top + px(area.top),
                        right: left + px(area.right),
                        bottom: top + px(area.bottom),
                    })
                });
            }
            if canvas.editable
                && let Some(row) = ACTIVE.get()
                && let Some(area) = layout.cell(content.0[row as usize].module)
            {
                let mut line = design::rect(
                    left + px(area.left),
                    top + px(area.top),
                    px(area.right - area.left),
                    px(area.bottom - area.top),
                );
                let after = direct.is_some_and(|drag| drag.from < row);
                if direct.is_some() && area.right - area.left == layout.width {
                    if after {
                        line.top = line.bottom - s(3);
                    }
                    line.bottom = line.top + s(3);
                    InflateRect(&mut line, -s(3), 0);
                } else {
                    if after {
                        line.left = line.right - s(3);
                    }
                    line.right = line.left + s(3);
                    InflateRect(&mut line, 0, -s(3));
                }
                design::rounded(dc, line, t.accent, t.accent, s(3));
            }
            let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
            let caption = design::rect(r.left, border.bottom + s(4), w, s(30));
            canvas.preview_bounds = RECT {
                bottom: caption.bottom,
                ..border
            };
            design::text(
                dc,
                if let Some(drag) = gesture {
                    tr(name(canvas.content.0[drag.from as usize].module))
                } else if canvas.editable && canvas.regions.iter().flatten().count() > 1 {
                    tr("拖动模块排序 · 点击预览")
                } else {
                    tr("打开实际预览")
                },
                caption,
                font,
                if active { t.accent } else { t.muted },
                flags,
            );
        });
        true
    }
}
