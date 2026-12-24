//! Native settings controls: installed-font pickers, multiline editing and
//! clock previews. Input, selection and accessibility remain native controls.
use super::*;
use std::sync::OnceLock;

pub(super) unsafe fn divider(hwnd: HWND) {
    unsafe {
        SetWindowSubclass(hwnd, Some(divider_proc), 19, 0);
    }
}
unsafe extern "system" fn divider_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = if msg == WM_PRINTCLIENT {
                    w as HDC
                } else {
                    BeginPaint(hwnd, &mut ps)
                };
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                let t = design::Theme::new(PALETTE.with(Cell::get).is_some_and(|p| p.dark));
                design::fill(dc, r, t.border);
                if msg != WM_PRINTCLIENT {
                    EndPaint(hwnd, &ps);
                }
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(divider_proc), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub(super) unsafe fn draw_list(item: &DRAWITEMSTRUCT, dark: bool) {
    unsafe {
        let t = design::Theme::new(dark);
        let selected = item.itemState & ODS_SELECTED != 0;
        design::fill(
            item.hDC,
            item.rcItem,
            if selected { t.tint } else { t.field },
        );
        let count = SendMessageW(item.hwndItem, LB_GETTEXTLEN, item.itemID as usize, 0);
        if (0..=4096).contains(&count) {
            let mut value = vec![0u16; count as usize + 1];
            let len = SendMessageW(
                item.hwndItem,
                LB_GETTEXT,
                item.itemID as usize,
                value.as_mut_ptr() as isize,
            );
            if len >= 0 {
                let mut r = item.rcItem;
                r.left += 10;
                r.right -= 10;
                design::text(
                    item.hDC,
                    &String::from_utf16_lossy(&value[..len as usize]),
                    r,
                    SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT,
                    if selected { t.accent } else { t.text },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
        }
        if item.itemState & ODS_FOCUS != 0 {
            DrawFocusRect(item.hDC, &item.rcItem);
        }
    }
}

pub(super) fn fonts() -> &'static [String] {
    static FONTS: OnceLock<Vec<String>> = OnceLock::new();
    FONTS.get_or_init(|| unsafe {
        #[cfg(test)]
        let _timing = navigation_timing::scope(navigation_timing::Phase::FontEnumeration);
        unsafe extern "system" fn collect(
            font: *const LOGFONTW,
            _: *const TEXTMETRICW,
            _: u32,
            data: LPARAM,
        ) -> i32 {
            unsafe {
                let face = &(*font).lfFaceName;
                let value = String::from_utf16_lossy(
                    &face[..face.iter().position(|c| *c == 0).unwrap_or(face.len())],
                );
                if !value.is_empty() && !value.starts_with('@') {
                    (&mut *(data as *mut Vec<String>)).push(value);
                }
                1
            }
        }
        let mut result: Vec<String> = Vec::new();
        let dc = GetDC(null_mut());
        let mut font: LOGFONTW = std::mem::zeroed();
        font.lfCharSet = DEFAULT_CHARSET;
        EnumFontFamiliesExW(dc, &font, Some(collect), &mut result as *mut _ as isize, 0);
        ReleaseDC(null_mut(), dc);
        result.sort_by_key(|name| name.to_lowercase());
        result.dedup();
        result
    })
}

/// Enumerates the installed fonts off the UI thread, before a picker asks.
pub(super) fn prewarm_fonts() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = thread::Builder::new()
            .name("ChronoTray fonts".into())
            .spawn(|| {
                fonts();
            });
    });
}

const FONT_LIST: &str = "LiteTray.FontList";
/// Marks a picker holding only its `head` entry and its current choice, and
/// adds the installed names when it is first focused, opened or queried.
/// Selection, keyboard access and UIA stay those of the native combo box.
pub(super) unsafe fn font_list(hwnd: HWND, head: bool) {
    unsafe {
        SetPropW(
            hwnd,
            wide(FONT_LIST).as_ptr(),
            (1 + usize::from(head)) as HANDLE,
        );
        SetWindowSubclass(hwnd, Some(font_list_proc), 31, 0);
    }
}
#[cfg(test)]
pub(super) unsafe fn font_list_pending(hwnd: HWND) -> bool {
    unsafe { !GetPropW(hwnd, wide(FONT_LIST).as_ptr()).is_null() }
}
unsafe fn fill_font_list(hwnd: HWND) {
    unsafe {
        let pending = wide(FONT_LIST);
        let kind = GetPropW(hwnd, pending.as_ptr()) as usize;
        if kind == 0 {
            return;
        }
        // Cleared first: the messages below pass through `font_list_proc`.
        RemovePropW(hwnd, pending.as_ptr());
        let head = (kind == 2).then(|| design::combo_text(hwnd, 0));
        let count = SendMessageW(hwnd, CB_GETCOUNT, 0, 0);
        let value = (count > isize::from(head.is_some()))
            .then(|| design::combo_text(hwnd, count as i32 - 1));
        let selected = design::combo_text(hwnd, SendMessageW(hwnd, CB_GETCURSEL, 0, 0) as i32);
        let installed = fonts();
        // A configured font that is no longer installed stays selectable.
        let names = head
            .iter()
            .chain(value.iter().filter(|value| !installed.contains(*value)))
            .chain(installed)
            .collect::<Vec<_>>();
        SendMessageW(hwnd, WM_SETREDRAW, 0, 0);
        SendMessageW(hwnd, CB_RESETCONTENT, 0, 0);
        let bytes = names
            .iter()
            .map(|name| (name.encode_utf16().count() + 1) * 2)
            .sum::<usize>();
        SendMessageW(hwnd, CB_INITSTORAGE, names.len(), bytes as isize);
        for name in &names {
            SendMessageW(hwnd, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
        }
        SendMessageW(
            hwnd,
            CB_SETCURSEL,
            names
                .iter()
                .position(|name| **name == selected)
                .unwrap_or(0),
            0,
        );
        SendMessageW(hwnd, WM_SETREDRAW, 1, 0);
        InvalidateRect(hwnd, null(), 0);
    }
}
unsafe extern "system" fn font_list_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match msg {
            // Everything that can move the selection, show the list or
            // report its rows, including an accessibility client asking for
            // the control. Painting and reading the current choice do not
            // need the installed names.
            WM_SETFOCUS | WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK | WM_MOUSEWHEEL | WM_GETOBJECT | CB_SHOWDROPDOWN | CB_GETCOUNT
            | CB_FINDSTRING | CB_FINDSTRINGEXACT | CB_SELECTSTRING => fill_font_list(hwnd),
            WM_NCDESTROY => {
                RemovePropW(hwnd, wide(FONT_LIST).as_ptr());
                RemoveWindowSubclass(hwnd, Some(font_list_proc), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub(super) const FIELD_PAD: &str = "LiteTray.FieldPad";
/// A single-line edit draws its text at the top of its client area. Shrink
/// the control to one line in the middle of its box; the parent, which
/// paints the box, extends it again by the recorded padding.
pub(super) unsafe fn center_edit(hwnd: HWND) {
    unsafe {
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & ES_MULTILINE as u32 != 0 {
            return;
        }
        let dc = GetDC(hwnd);
        let old = SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HGDIOBJ);
        let mut metrics: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, old);
        ReleaseDC(hwnd, dc);
        let parent = GetParent(hwnd);
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut r);
        MapWindowPoints(null_mut(), parent, &mut r as *mut RECT as *mut POINT, 2);
        let pad = (r.bottom - r.top - metrics.tmHeight) / 2;
        if pad <= 0 {
            return;
        }
        SetPropW(hwnd, wide(FIELD_PAD).as_ptr(), pad as usize as HANDLE);
        SetWindowPos(
            hwnd,
            null_mut(),
            r.left,
            r.top + pad,
            r.right - r.left,
            r.bottom - r.top - 2 * pad,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
/// The box painted around a field: its window plus `center_edit` padding.
pub(super) unsafe fn field_box(child: HWND, parent: HWND) -> RECT {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(child, &mut r);
        MapWindowPoints(null_mut(), parent, &mut r as *mut RECT as *mut POINT, 2);
        let pad = GetPropW(child, wide(FIELD_PAD).as_ptr()) as i32;
        r.top -= pad;
        r.bottom += pad;
        r
    }
}

pub(super) unsafe fn style_edit(hwnd: HWND, dark: bool, dpi: u32) {
    unsafe {
        SetWindowTheme(
            hwnd,
            wide(if dark {
                "DarkMode_Explorer"
            } else {
                "Explorer"
            })
            .as_ptr(),
            null(),
        );
        SetWindowSubclass(hwnd, Some(edit_proc), 15, dpi as usize);
        format_edit(hwnd, dpi);
        glass_control(hwnd);
    }
}

pub(super) unsafe fn style_static(hwnd: HWND) {
    unsafe {
        SetWindowSubclass(hwnd, Some(static_proc), 25, 0);
    }
}

unsafe extern "system" fn static_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        // DirectWrite uses the same fallback for Chinese in monospace labels
        // as in the tabs, buttons and flyout, even on an opaque window.
        let is_icon = GetWindowLongW(hwnd, GWL_STYLE) as u32 & 0x1f == SS_ICON as u32;
        let paint = matches!(
            msg,
            WM_ERASEBKGND | WM_PAINT | WM_PRINTCLIENT | WM_SETTEXT | STM_SETICON
        );
        let badge = if paint && !is_icon {
            GetPropW(hwnd, wide("LiteTray.Badge").as_ptr()) as usize
        } else {
            0
        };
        let footer = paint && !is_icon && GetDlgCtrlID(hwnd) == STATUS as i32;
        let custom = paint
            && (is_icon || footer || badge != 0 || interface::code() || interface::glass_active(hwnd));
        if msg == WM_ERASEBKGND && custom {
            return 1;
        }
        if custom && matches!(msg, WM_PAINT | WM_PRINTCLIENT) {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = if msg == WM_PRINTCLIENT {
                w as HDC
            } else {
                BeginPaint(hwnd, &mut ps)
            };
            let mut bounds: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut bounds);
            let buffer = design::PaintBuffer::for_window(dc, bounds, hwnd);
            let dc = buffer.as_ref().map_or(dc, |buffer| buffer.dc);
            let dark = PALETTE.with(Cell::get).is_some_and(|palette| palette.dark);
            let theme = design::Theme::new(dark);
            let surface = !GetPropW(hwnd, wide("LiteTray.Surface").as_ptr()).is_null();
            design::fill(dc, bounds, if surface { theme.surface } else { theme.bg });
            if is_icon {
                let icon = SendMessageW(hwnd, STM_GETICON, 0, 0) as HICON;
                design::draw_icon(
                    dc,
                    0,
                    0,
                    icon,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                );
            } else if badge != 0 {
                compatibility::draw_badge(hwnd, dc, bounds, theme, dark, badge);
            } else {
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                let flags = match style & 3 {
                    1 => DT_CENTER,
                    2 => DT_RIGHT,
                    _ => DT_LEFT,
                } | if style & 0x4000 != 0 {
                    DT_SINGLELINE | DT_END_ELLIPSIS
                } else {
                    DT_WORDBREAK
                };
                let color = if !GetPropW(hwnd, wide("LiteTray.Comment").as_ptr()).is_null() {
                    theme.secondary()
                } else if !GetPropW(hwnd, wide("LiteTray.Muted").as_ptr()).is_null() {
                    theme.muted
                } else {
                    theme.text
                };
                let value = window_text(hwnd);
                let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
                if footer && let Some(height) = typography::measure(&value, font, bounds.right) {
                    bounds.top = (bounds.bottom - height).max(0) / 2;
                }
                design::text(dc, &value, bounds, font, color, flags);
            }
            drop(buffer);
            if msg != WM_PRINTCLIENT {
                EndPaint(hwnd, &ps);
            }
            return 0;
        }
        if custom
            && matches!(msg, WM_SETTEXT | STM_SETICON)
            && GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE != 0
        {
            // Prevent the immediate opaque GDI pass. WM_SETREDRAW(TRUE)
            // also makes a hidden control visible, so skip hidden labels.
            DefSubclassProc(hwnd, WM_SETREDRAW, 0, 0);
            let result = DefSubclassProc(hwnd, msg, w, l);
            DefSubclassProc(hwnd, WM_SETREDRAW, 1, 0);
            InvalidateRect(hwnd, null(), 0);
            return result;
        }
        if msg == WM_NCDESTROY {
            RemovePropW(hwnd, wide("LiteTray.Badge").as_ptr());
            RemovePropW(hwnd, wide("LiteTray.Comment").as_ptr());
            RemoveWindowSubclass(hwnd, Some(static_proc), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

const GLASS_CHECKBOX: usize = 1;
const GLASS_EDIT: usize = 2;

thread_local! {
    static GLASS_EDIT_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Native editing, checkbox interaction and UIA remain in the original
/// control. Stage its paint so GDI's zero alpha cannot erase dark glyphs.
pub(super) unsafe fn glass_control(hwnd: HWND) {
    unsafe {
        let mut class = [0u16; 16];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let name = String::from_utf16_lossy(&class[..len.max(0) as usize]);
        let kind = if name.eq_ignore_ascii_case("button")
            && GetWindowLongW(hwnd, GWL_STYLE) as u32 & 0xf == BS_AUTOCHECKBOX as u32
        {
            GLASS_CHECKBOX
        } else if name.eq_ignore_ascii_case("edit") {
            GLASS_EDIT
        } else {
            0
        };
        if name.eq_ignore_ascii_case("listbox") {
            SetWindowSubclass(hwnd, Some(list_mouse), 27, 0);
        }
        SetWindowSubclass(hwnd, Some(glass_control_proc), 26, kind);
    }
}

unsafe extern "system" fn list_mouse(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(list_mouse), id);
        }
        if msg == WM_LBUTTONDOWN {
            // LB_ITEMFROMPOINT can return the nearest row even below the last item.
            let index = SendMessageW(hwnd, LB_ITEMFROMPOINT, 0, l) as u16 as usize;
            let mut row = RECT::default();
            let point = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            if SendMessageW(hwnd, LB_GETITEMRECT, index, &mut row as *mut RECT as isize)
                == LB_ERR as isize
                || PtInRect(&row, point) == 0
            {
                return interface::drag_background(hwnd, l);
            }
            if agenda::toggle_alarm_at(hwnd, index, row, point) {
                return 0;
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
pub(super) unsafe fn disclosure_label(
    item: &DRAWITEMSTRUCT,
    expanded: bool,
    color: u32,
    dpi: i32,
) -> RECT {
    unsafe {
        let mut bounds = item.rcItem;
        let icon = make_font(12 * dpi / 96, 400, "Segoe MDL2 Assets");
        design::text(
            item.hDC,
            if expanded { "\u{e70e}" } else { "\u{e70d}" },
            design::rect(0, 0, 24 * dpi / 96, bounds.bottom),
            icon,
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        DeleteObject(icon);
        bounds.left += 28 * dpi / 96;
        bounds
    }
}

pub(super) unsafe fn draw_switch(
    dc: HDC,
    bounds: RECT,
    theme: design::Theme,
    checked: bool,
    active: bool,
    dpi: i32,
) -> RECT {
    unsafe {
        let s = |n: i32| n * dpi / 96;
        let edge = if checked { theme.accent } else { theme.muted };
        let h = s(18).min(bounds.bottom);
        let width = s(33);
        let track = design::rect(
            bounds.right - width - s(1),
            bounds.top + (bounds.bottom - bounds.top - h) / 2,
            width,
            h,
        );

        let rim = if checked || active {
            edge
        } else {
            theme.control_border
        };
        design::rounded(
            dc,
            track,
            if checked { edge } else { theme.control },
            rim,
            h,
        );
        let inset = s(4);
        let x = if checked { track.right - h } else { track.left };
        let knob = design::rect(x + inset, track.top + inset, h - inset * 2, h - inset * 2);
        let color = if checked {
            theme.on_accent
        } else {
            theme.muted
        };
        design::rounded(dc, knob, color, color, h - inset * 2);

        track
    }
}
unsafe fn paint_check(hwnd: HWND, dc: HDC, bounds: RECT, theme: design::Theme) {
    unsafe {
        let dpi = interface::layout_dpi(GetDpiForWindow(hwnd).max(96)) as i32;
        let s = |n: i32| n * dpi / 96;
        let checked = SendMessageW(hwnd, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
        let enabled = IsWindowEnabled(hwnd) != 0;
        let ink = if enabled { theme.text } else { theme.muted };
        let edge = if checked && enabled {
            theme.accent
        } else {
            theme.muted
        };
        let id = GetDlgCtrlID(hwnd) as u16;
        if (panel_settings::CHECK..panel_settings::UP).contains(&id)
            || matches!(
                id,
                agenda::ENABLED
                    | 204
                    | 220
                    | 502
                    | settings::RELEASE_SETTINGS_CACHE
                    | 308
                    | 400
                    | 602
                    | 603
                    | settings::VOLUME_SCROLL
                    | settings::VOLUME_MUTE
            )
        {
            let active = !GetPropW(hwnd, wide("LiteTray.Hover").as_ptr()).is_null();
            let track = draw_switch(dc, bounds, theme, checked, active, dpi);
            let label = RECT {
                right: track.left - s(8),
                ..bounds
            };
            design::text(
                dc,
                &window_text(hwnd),
                label,
                SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT,
                if panel_settings::highlighted(id) {
                    theme.accent
                } else if checked || active {
                    ink
                } else {
                    theme.muted
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            if GetFocus() == hwnd
                && SendMessageW(hwnd, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS == 0
            {
                DrawFocusRect(dc, &label);
            }
            return;
        }
        let size = s(16).min(bounds.bottom);
        let mark = design::rect(s(1), (bounds.bottom - size) / 2, size, size);
        design::rounded(
            dc,
            mark,
            if checked { edge } else { theme.field },
            edge,
            s(5),
        );
        if checked {
            let icon = make_font(s(11), 600, "Segoe MDL2 Assets");
            design::text(
                dc,
                "\u{e73e}",
                mark,
                icon,
                theme.on_accent,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
            DeleteObject(icon);
        }
        let label = RECT {
            left: s(26),
            ..bounds
        };
        design::text(
            dc,
            &window_text(hwnd),
            label,
            SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT,
            ink,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if GetFocus() == hwnd
            && SendMessageW(hwnd, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS == 0
        {
            DrawFocusRect(dc, &label);
        }
    }
}

unsafe fn glass_edit_direct_paint(hwnd: HWND, msg: u32, w: WPARAM) -> bool {
    unsafe {
        match msg {
            WM_CHAR
            | WM_UNICHAR
            | WM_KEYDOWN
            | WM_KEYUP
            | WM_SYSKEYDOWN
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_CAPTURECHANGED
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_ENABLE
            | WM_SETTEXT
            | WM_PASTE
            | WM_CUT
            | WM_CLEAR
            | WM_UNDO
            | EM_REPLACESEL
            | EM_SETSEL
            | EM_SCROLL
            | EM_LINESCROLL
            | EM_SCROLLCARET
            | WM_HSCROLL
            | WM_VSCROLL
            | WM_MOUSEWHEEL
            | WM_IME_STARTCOMPOSITION
            | WM_IME_COMPOSITION
            | WM_IME_CHAR
            | WM_IME_ENDCOMPOSITION => true,
            WM_MOUSEMOVE => {
                const MK_LBUTTON: usize = 0x0001;
                w & MK_LBUTTON != 0 || GetCapture() == hwnd
            }
            WM_TIMER => GetCapture() == hwnd,
            _ => false,
        }
    }
}

unsafe fn sync_glass_edit_scroll(hwnd: HWND, msg: u32) {
    unsafe {
        if !matches!(
            msg,
            WM_CHAR
                | WM_UNICHAR
                | WM_KEYDOWN
                | WM_PASTE
                | WM_CUT
                | WM_CLEAR
                | WM_UNDO
                | EM_REPLACESEL
                | EM_SETSEL
                | EM_SCROLLCARET
                | WM_IME_COMPOSITION
                | WM_IME_CHAR
                | WM_TIMER
        ) {
            return;
        }
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & ES_MULTILINE as u32 != 0 {
            DefSubclassProc(hwnd, EM_SCROLLCARET, 0, 0);
            return;
        }
        let mut rect = RECT::default();
        SendMessageW(hwnd, EM_GETRECT, 0, &mut rect as *mut RECT as isize);
        let mut start: u32 = 0;
        let mut end: u32 = 0;
        SendMessageW(
            hwnd,
            EM_GETSEL,
            &mut start as *mut u32 as usize,
            &mut end as *mut u32 as isize,
        );
        let len = GetWindowTextLengthW(hwnd).max(0) as u32;
        if len == 0 || start != end {
            return;
        }
        let probe = end.min(len.saturating_sub(1)) as usize;
        let pos = SendMessageW(hwnd, EM_POSFROMCHAR, probe, 0) as u32;
        let x = (pos & 0xffff) as i16 as i32;
        if x < rect.left || x >= rect.right - 8 {
            let nudge = if end > 0 { end - 1 } else { 1.min(len) };
            DefSubclassProc(hwnd, EM_SETSEL, nudge as usize, nudge as isize);
            DefSubclassProc(hwnd, EM_SETSEL, start as usize, end as isize);
        }
    }
}

unsafe extern "system" fn glass_control_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    kind: usize,
) -> LRESULT {
    unsafe {
        let checkbox = kind == GLASS_CHECKBOX;
        let edit = kind == GLASS_EDIT;
        if msg == WM_ERASEBKGND && (checkbox || interface::glass_active(hwnd)) {
            return 1;
        }
        if matches!(msg, WM_PAINT | WM_PRINTCLIENT) && (checkbox || interface::glass_active(hwnd)) {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = if msg == WM_PRINTCLIENT {
                w as HDC
            } else {
                BeginPaint(hwnd, &mut ps)
            };
            let mut bounds: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut bounds);
            let buffer = design::PaintBuffer::for_window(dc, bounds, hwnd);
            let memory = buffer.as_ref().map_or(dc, |buffer| buffer.dc);
            let theme =
                design::Theme::new(PALETTE.with(Cell::get).is_some_and(|palette| palette.dark));
            let field = !GetPropW(hwnd, wide("LiteTray.Field").as_ptr()).is_null();
            design::fill(
                memory,
                bounds,
                if field { theme.field } else { theme.surface },
            );
            let result = if checkbox && !theme.high_contrast {
                paint_check(hwnd, memory, bounds, theme);
                0
            } else {
                DefSubclassProc(hwnd, WM_PRINTCLIENT, memory as usize, PRF_CLIENT as isize)
            };
            drop(buffer);
            if msg != WM_PRINTCLIENT {
                EndPaint(hwnd, &ps);
            }
            return result;
        }
        if edit && interface::glass_active(hwnd) && glass_edit_direct_paint(hwnd, msg, w) {
            // Native EDIT draws directly to GetDC() with GDI zero alpha on
            // keystrokes, focus changes, clicks and drag selection. Suppress
            // that direct GDI pass via WM_SETREDRAW(0) so DWM never observes a
            // zero-alpha horizontal stripe, then repaint once via PaintBuffer.
            let visible = GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            let depth = GLASS_EDIT_DEPTH.with(|d| {
                let next = d.get().saturating_add(1);
                d.set(next);
                next
            });
            if depth == 1 && visible {
                DefSubclassProc(hwnd, WM_SETREDRAW, 0, 0);
            }
            let result = DefSubclassProc(hwnd, msg, w, l);
            GLASS_EDIT_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
            if depth == 1 && visible && IsWindow(hwnd) != 0 {
                DefSubclassProc(hwnd, WM_SETREDRAW, 1, 0);
                sync_glass_edit_scroll(hwnd, msg);
                RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_UPDATENOW);
            }
            return result;
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(glass_control_proc), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub(super) unsafe fn slider(hwnd: HWND) {
    unsafe {
        SetWindowSubclass(hwnd, Some(slider_proc), 27, 0);
    }
}

unsafe extern "system" fn slider_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if matches!(msg, WM_PAINT | WM_PRINTCLIENT) {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = if msg == WM_PRINTCLIENT {
                w as HDC
            } else {
                BeginPaint(hwnd, &mut ps)
            };
            let mut bounds: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut bounds);
            let buffer = design::PaintBuffer::new(dc, bounds);
            let dc = buffer.as_ref().map_or(dc, |buffer| buffer.dc);
            let theme =
                design::Theme::new(PALETTE.with(Cell::get).is_some_and(|palette| palette.dark));
            let scale = interface::layout_dpi(GetDpiForWindow(hwnd).max(96)) as i32;
            let s = |value: i32| (value * scale / 96).max(1);
            design::fill(dc, bounds, theme.surface);
            let mut channel: RECT = std::mem::zeroed();
            let mut thumb: RECT = std::mem::zeroed();
            SendMessageW(hwnd, TBM_GETCHANNELRECT, 0, &mut channel as *mut _ as isize);
            SendMessageW(hwnd, TBM_GETTHUMBRECT, 0, &mut thumb as *mut _ as isize);
            let y = bounds.bottom / 2;
            let channel = design::rect(channel.left, y - s(2), channel.right - channel.left, s(4));
            design::rounded(dc, channel, theme.border, theme.border, s(4));
            let center = (thumb.left + thumb.right) / 2;
            let progress = design::rect(
                channel.left,
                channel.top,
                (center - channel.left).max(0),
                channel.bottom - channel.top,
            );
            let enabled = IsWindowEnabled(hwnd) != 0;
            design::rounded(
                dc,
                progress,
                if enabled { theme.accent } else { theme.muted },
                if enabled { theme.accent } else { theme.muted },
                s(4),
            );
            // A round handle with an accent core, kept inside the control.
            let radius = s(9).min(bounds.bottom / 2);
            let center = center.clamp(radius, (bounds.right - radius).max(radius));
            let handle = design::rect(center - radius, y - radius, 2 * radius, 2 * radius);
            design::rounded(
                dc,
                handle,
                theme.control,
                if GetFocus() == hwnd {
                    theme.accent
                } else {
                    theme.control_border
                },
                2 * radius,
            );
            let core = radius - s(4).min(radius - 1);
            let color = if enabled { theme.accent } else { theme.muted };
            design::rounded(
                dc,
                design::rect(center - core, y - core, 2 * core, 2 * core),
                color,
                color,
                2 * core,
            );
            drop(buffer);
            if msg != WM_PRINTCLIENT {
                EndPaint(hwnd, &ps);
            }
            return 0;
        }
        if msg == WM_ERASEBKGND {
            return 1;
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(slider_proc), id);
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        if matches!(
            msg,
            WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | TBM_SETPOS | WM_MOUSEMOVE | WM_KEYDOWN
        ) {
            InvalidateRect(hwnd, null(), 0);
        }
        result
    }
}
unsafe fn format_edit(hwnd: HWND, dpi: u32) {
    unsafe {
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & ES_MULTILINE as u32 == 0 {
            return;
        }
        if !GetPropW(hwnd, wide("LiteTray.EditLayout").as_ptr()).is_null() {
            return;
        }
        SetPropW(hwnd, wide("LiteTray.EditLayout").as_ptr(), 1usize as HANDLE);
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let dc = GetDC(hwnd);
        let old = SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HGDIOBJ);
        let mut metrics: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, old);
        ReleaseDC(hwnd, dc);
        let margin = (8 * dpi / 96) as i32;
        let lines = SendMessageW(hwnd, EM_GETLINECOUNT, 0, 0) as i32;
        ShowScrollBar(
            hwnd,
            SB_VERT,
            (lines * metrics.tmHeight > r.bottom - margin * 2) as i32,
        );
        GetClientRect(hwnd, &mut r);
        InflateRect(&mut r, -margin, -margin);
        SendMessageW(hwnd, EM_SETRECTNP, 0, &r as *const _ as isize);
        RemovePropW(hwnd, wide("LiteTray.EditLayout").as_ptr());
    }
}
// The system cue and disabled edit rendering use fixed system grays even on
// dark and Liquid Glass surfaces. Keep the native control for editing,
// selection and accessibility, and paint disabled fields and unfocused empty
// cue banners cleanly onto `theme.field`.
unsafe fn paint_custom_edit(hwnd: HWND, target: HDC) -> bool {
    unsafe {
        let disabled = IsWindowEnabled(hwnd) == 0;
        let len = GetWindowTextLengthW(hwnd);
        if !disabled && (GetFocus() == hwnd || len != 0) {
            return false;
        }
        let theme = design::Theme::new(PALETTE.with(Cell::get).is_some_and(|p| p.dark));
        if theme.high_contrast {
            return false;
        }
        let display = if len != 0 {
            let text = window_text(hwnd);
            let mask = SendMessageW(hwnd, EM_GETPASSWORDCHAR, 0, 0) as u32;
            if mask != 0 {
                let ch = char::from_u32(mask).unwrap_or('●');
                ch.to_string().repeat(text.chars().count())
            } else {
                text
            }
        } else {
            let mut cue = [0u16; 256];
            let has_cue = SendMessageW(
                hwnd,
                EM_GETCUEBANNER,
                cue.as_mut_ptr() as usize,
                cue.len() as isize,
            ) != 0
                && cue[0] != 0;
            if has_cue {
                let end = cue.iter().position(|&c| c == 0).unwrap_or(cue.len());
                String::from_utf16_lossy(&cue[..end])
            } else if disabled {
                String::new()
            } else {
                return false;
            }
        };
        let mut ps = PAINTSTRUCT::default();
        let dc = if target.is_null() {
            BeginPaint(hwnd, &mut ps)
        } else {
            target
        };
        let mut bounds = RECT::default();
        GetClientRect(hwnd, &mut bounds);
        let buffer = design::PaintBuffer::for_window(dc, bounds, hwnd);
        let paint_dc = buffer.as_ref().map_or(dc, |b| b.dc);
        design::fill(paint_dc, bounds, theme.field);
        if !display.is_empty() {
            let mut text_rect = bounds;
            SendMessageW(hwnd, EM_GETRECT, 0, &mut text_rect as *mut RECT as isize);
            let multiline = GetWindowLongW(hwnd, GWL_STYLE) as u32 & ES_MULTILINE as u32 != 0;
            let flags = if multiline {
                DT_LEFT | DT_WORDBREAK | DT_NOPREFIX
            } else {
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX
            };
            design::text(
                paint_dc,
                &display,
                text_rect,
                SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT,
                theme.muted,
                flags,
            );
        }
        drop(buffer);
        if target.is_null() {
            EndPaint(hwnd, &ps);
        }
        true
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    dpi: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_ERASEBKGND && IsWindowEnabled(hwnd) == 0 {
            let theme = design::Theme::new(PALETTE.with(Cell::get).is_some_and(|p| p.dark));
            if !theme.high_contrast {
                return 1;
            }
        }
        if matches!(msg, WM_PAINT | WM_PRINTCLIENT) && paint_custom_edit(hwnd, w as HDC) {
            return 0;
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        match msg {
            WM_SETTEXT | WM_SIZE | WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR | EM_REPLACESEL
            | WM_SETFONT => format_edit(hwnd, dpi as u32),
            WM_ENABLE => {
                InvalidateRect(hwnd, null(), 0);
                let parent = GetParent(hwnd);
                if !parent.is_null() {
                    let mut r = field_box(hwnd, parent);
                    let pad = 4 * dpi as i32 / 96;
                    InflateRect(&mut r, pad, pad);
                    InvalidateRect(parent, &r, 0);
                }
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                let parent = GetParent(hwnd);
                if !parent.is_null() {
                    let mut r = field_box(hwnd, parent);
                    let pad = 4 * dpi as i32 / 96;
                    InflateRect(&mut r, pad, pad);
                    InvalidateRect(parent, &r, 0);
                }
            }
            WM_NCDESTROY => {
                RemovePropW(hwnd, wide(FIELD_PAD).as_ptr());
                RemoveWindowSubclass(hwnd, Some(edit_proc), id);
            }
            _ => {}
        }
        result
    }
}

pub(super) unsafe fn heading(hwnd: HWND, dpi: u32) {
    unsafe {
        let font = make_font(interface::text_pixels(16, dpi), 600, &design::font_face());
        SendMessageW(hwnd, WM_SETFONT, font as usize, 0);
        SetWindowSubclass(hwnd, Some(font_proc), 16, font as usize);
    }
}
unsafe extern "system" fn font_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    font: usize,
) -> LRESULT {
    unsafe {
        let result = DefSubclassProc(hwnd, msg, w, l);
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(font_proc), id);
            DeleteObject(font as HGDIOBJ);
        }
        result
    }
}

pub(super) unsafe fn caption_font(hwnd: HWND, dpi: u32) {
    unsafe {
        let font = make_font(interface::text_pixels(12, dpi), 400, &design::font_face());
        SendMessageW(hwnd, WM_SETFONT, font as usize, 0);
        SetWindowSubclass(hwnd, Some(font_proc), 16, font as usize);
    }
}

pub(super) const PREVIEW: u16 = 820;
struct PreviewData {
    clock: config::ClockConfig,
    dark: bool,
    dpi: u32,
    fonts: [HFONT; 3],
    tips: icons::Tips,
}
impl Drop for PreviewData {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts {
                DeleteObject(font);
            }
        }
    }
}
unsafe fn sync_preview_tooltip(hwnd: HWND, data: &mut PreviewData) {
    unsafe {
        let now = Local::now();
        let frame = clock::frame_with_weather(
            &data.clock,
            Some(&clock::weather_format::sample(now)),
            now,
        );
        if let Some(tip) = frame.text.tooltip.as_deref().filter(|s| !s.is_empty()) {
            data.tips.set_label(hwnd, tip);
            data.tips.activate(true);
        } else {
            data.tips.activate(false);
        }
    }
}
unsafe fn preview_data(
    hwnd: HWND,
    config: &config::ClockConfig,
    dark: bool,
    dpi: u32,
) -> PreviewData {
    unsafe {
        let mut data = PreviewData {
            clock: config.clone(),
            dark,
            dpi,
            fonts: [
                make_font(interface::text_pixels(12, dpi), 400, &design::font_face()),
                make_font(
                    (config.top_style.font_size.unwrap_or(config.font_size) * dpi / 96) as i32,
                    400,
                    config
                        .top_style
                        .font_family
                        .as_deref()
                        .unwrap_or(&config.font_family),
                ),
                make_font(
                    (config.bottom_style.font_size.unwrap_or(config.font_size) * dpi / 96) as i32,
                    400,
                    config
                        .bottom_style
                        .font_family
                        .as_deref()
                        .unwrap_or(&config.font_family),
                ),
            ],
            tips: icons::Tips::new(hwnd),
        };
        // Fit both lines by the same ratio so large configured fonts remain
        // legible in the compact sample without clipping their ascenders.
        let dc = GetDC(hwnd);
        let mut heights = [
            (config.top_style.font_size.unwrap_or(config.font_size) * dpi / 96) as i32,
            (config.bottom_style.font_size.unwrap_or(config.font_size) * dpi / 96) as i32,
        ];
        let families = [
            config
                .top_style
                .font_family
                .as_deref()
                .unwrap_or(&config.font_family),
            config
                .bottom_style
                .font_family
                .as_deref()
                .unwrap_or(&config.font_family),
        ];
        let available = (28 * dpi / 96) as i32;
        for _ in 0..3 {
            let mut largest = 0;
            for font in &data.fonts[1..] {
                let old = SelectObject(dc, *font);
                let mut metrics: TEXTMETRICW = std::mem::zeroed();
                GetTextMetricsW(dc, &mut metrics);
                SelectObject(dc, old);
                largest = largest.max(metrics.tmHeight);
            }
            if largest <= available {
                break;
            }
            for index in 0..2 {
                heights[index] = (heights[index] * available / largest).max(1);
                let replacement = make_font(heights[index], 400, families[index]);
                DeleteObject(std::mem::replace(&mut data.fonts[index + 1], replacement));
            }
        }
        ReleaseDC(hwnd, dc);
        sync_preview_tooltip(hwnd, &mut data);
        data
    }
}
pub(super) unsafe fn preview(hwnd: HWND, config: &config::ClockConfig, dark: bool, dpi: u32) {
    unsafe {
        let pointer = Box::into_raw(Box::new(preview_data(hwnd, config, dark, dpi)));
        if SetWindowSubclass(hwnd, Some(preview_proc), 17, pointer as usize) == 0 {
            drop(Box::from_raw(pointer));
        }
    }
}
pub(super) unsafe fn update_preview(hwnd: HWND, config: &config::ClockConfig) {
    unsafe {
        let mut pointer = 0;
        if GetWindowSubclass(hwnd, Some(preview_proc), 17, &mut pointer) == 0 {
            return;
        }
        let data = &mut *(pointer as *mut PreviewData);
        let old = &data.clock;
        if old.font_family != config.font_family
            || old.font_size != config.font_size
            || old.top_style.font_size != config.top_style.font_size
            || old.top_style.font_family != config.top_style.font_family
            || old.bottom_style.font_size != config.bottom_style.font_size
            || old.bottom_style.font_family != config.bottom_style.font_family
        {
            *data = preview_data(hwnd, config, data.dark, data.dpi);
        } else {
            data.clock.clone_from(config);
            sync_preview_tooltip(hwnd, data);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}
pub(super) unsafe fn refresh_preview_tooltip(hwnd: HWND) {
    unsafe {
        let mut pointer = 0;
        if GetWindowSubclass(hwnd, Some(preview_proc), 17, &mut pointer) == 0 {
            return;
        }
        let data = &mut *(pointer as *mut PreviewData);
        sync_preview_tooltip(hwnd, data);
    }
}
#[cfg(test)]
pub(super) unsafe fn preview_clock(hwnd: HWND) -> config::ClockConfig {
    unsafe {
        let mut data = 0;
        assert_ne!(
            GetWindowSubclass(hwnd, Some(preview_proc), 17, &mut data),
            0
        );
        (*(data as *const PreviewData)).clock.clone()
    }
}
#[cfg(test)]
pub(super) unsafe fn preview_line_heights(hwnd: HWND) -> (i32, [i32; 2]) {
    unsafe {
        let mut data = 0;
        assert_ne!(
            GetWindowSubclass(hwnd, Some(preview_proc), 17, &mut data),
            0
        );
        let data = &*(data as *const PreviewData);
        let dc = GetDC(hwnd);
        let heights = [1, 2].map(|line| {
            let old = SelectObject(dc, data.fonts[line]);
            let mut metrics: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(dc, &mut metrics);
            SelectObject(dc, old);
            metrics.tmHeight
        });
        ReleaseDC(hwnd, dc);
        ((28 * data.dpi / 96) as i32, heights)
    }
}
unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(preview_proc), id);
            drop(Box::from_raw(data as *mut PreviewData));
        } else if msg == WM_PAINT || msg == WM_PRINTCLIENT {
            let data = &*(data as *const PreviewData);
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = if msg == WM_PRINTCLIENT {
                w as HDC
            } else {
                BeginPaint(hwnd, &mut ps)
            };
            let t = design::Theme::new(data.dark);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            let buffer = design::PaintBuffer::new(dc, r);
            let dc = buffer.as_ref().map_or(dc, |b| b.dc);
            let s = |n: i32| n * r.bottom / 100;
            design::fill(dc, r, t.surface);
            let backdrop = if t.high_contrast {
                t.bg
            } else {
                design::blend(t.bg, t.accent, 6)
            };
            design::rounded(dc, r, backdrop, backdrop, s(22));
            let label = if interface::code() {
                format!("$ {}", tr("任务栏预览"))
            } else {
                tr("任务栏预览").to_owned()
            };
            let caption = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
            let has_weather = [&data.clock.top_line, &data.clock.bottom_line]
                .iter()
                .any(|line| line.contains("%weather"));
            design::text(
                dc,
                &label,
                design::rect(
                    s(24),
                    if has_weather { s(25) } else { s(38) },
                    s(150),
                    s(24),
                ),
                data.fonts[0],
                t.muted,
                caption,
            );
            if has_weather {
                design::text(
                    dc,
                    tr("示例天气"),
                    design::rect(s(24), s(49), s(150), s(22)),
                    data.fonts[0],
                    t.muted,
                    caption,
                );
            }
            let now = Local::now();
            let frame = clock::frame_with_weather(
                &data.clock,
                Some(&clock::weather_format::sample(now)),
                now,
            );
            let color = |value: &str| {
                if t.high_contrast {
                    return t.text;
                }
                let hex = value.trim_start_matches('#');
                u32::from_str_radix(if hex.len() == 8 { &hex[2..] } else { hex }, 16)
                    .map(|v| rgb(v >> 16 & 255, v >> 8 & 255, v & 255))
                    .unwrap_or(t.text)
            };
            let alignment = |line: &litetray_adapter_protocol::clock::LineStyle| match line
                .alignment
                .unwrap_or(data.clock.alignment)
            {
                litetray_adapter_protocol::clock::Alignment::Left => DT_LEFT,
                litetray_adapter_protocol::clock::Alignment::Center => DT_CENTER,
                _ => DT_RIGHT,
            };
            let mut line_width = 0;
            let mut heights = [0; 2];
            let lines = [&frame.text.top, &frame.text.bottom];
            for (i, line) in lines.iter().enumerate() {
                if line.is_empty() {
                    continue;
                }
                let old = SelectObject(dc, data.fonts[i + 1]);
                let mut measured = RECT::default();
                let mut text = wide(line);
                DrawTextW(
                    dc,
                    text.as_mut_ptr(),
                    -1,
                    &mut measured,
                    DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT,
                );
                SelectObject(dc, old);
                heights[i] = measured.bottom;
                line_width = line_width.max(measured.right);
            }
            let width = if data.clock.width == 0 {
                (line_width + s(18)).max(s(72))
            } else {
                (data.clock.width.min(600) * data.dpi / 96) as i32
            }
            .min((r.right - s(340)).max(s(80)));
            let right = r.right - s(30);
            let left = right - width;
            let bar = design::rect(left - s(130), s(14), width + s(144), s(72));
            design::rounded(dc, bar, t.surface, t.border, s(18));
            let icon = make_font(s(17), 400, "Segoe MDL2 Assets");
            for (i, glyph) in ["\u{e70e}", "\u{e701}", "\u{e767}"].iter().enumerate() {
                design::text(
                    dc,
                    glyph,
                    design::rect(left - s(118) + s(34) * i as i32, s(20), s(30), s(60)),
                    icon,
                    t.muted,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            DeleteObject(icon);
            let mut y = (r.bottom - heights.iter().sum::<i32>()) / 2;
            for (i, (style, ink)) in [
                (&data.clock.top_style, &data.clock.top_color),
                (&data.clock.bottom_style, &data.clock.bottom_color),
            ]
            .iter()
            .enumerate()
            {
                if heights[i] > 0 {
                    design::text(
                        dc,
                        lines[i],
                        design::rect(left, y, width, heights[i]),
                        data.fonts[i + 1],
                        color(ink),
                        alignment(style) | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    y += heights[i];
                }
            }
            drop(buffer);
            if msg != WM_PRINTCLIENT {
                EndPaint(hwnd, &ps);
            }
            return 0;
        } else if msg == WM_ERASEBKGND {
            return 1;
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
