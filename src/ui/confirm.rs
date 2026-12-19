//! Native modal keyboard handling with the same surfaces and type as Settings.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Prompt {
    Close,
    Exit,
    Discard,
}

struct Dialog {
    prompt: Prompt,
    theme: design::Theme,
    font: HFONT,
    title: HFONT,
    dpi: i32,
}

pub(super) unsafe fn show(app: &App, prompt: Prompt) -> i32 {
    // Standard dialog template followed by empty menu, class and caption words.
    #[repr(C, align(4))]
    struct Template {
        header: DLGTEMPLATE,
        strings: [u16; 3],
    }
    unsafe {
        let template = Template {
            header: DLGTEMPLATE {
                style: WS_POPUP | WS_CLIPCHILDREN | DS_NOIDLEMSG as u32,
                ..std::mem::zeroed()
            },
            strings: [0; 3],
        };
        let dialog = Dialog {
            prompt,
            theme: design::Theme::new(app.dark()),
            font: app.font,
            title: app.title_font,
            dpi: interface::layout_dpi(app.dpi) as i32,
        };
        // The dialog is synchronous. Its fonts and state live until EndDialog.
        DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            &template.header,
            app.hwnd,
            Some(proc),
            &dialog as *const Dialog as isize,
        ) as i32
    }
}

impl Dialog {
    fn scale(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    fn default_button(&self) -> i32 {
        if self.prompt == Prompt::Discard {
            IDCANCEL
        } else {
            IDYES
        }
    }
    fn heading(&self) -> &'static str {
        tr(if self.prompt == Prompt::Discard {
            "放弃更改？"
        } else {
            "保存更改？"
        })
    }
    unsafe fn init(&self, hwnd: HWND) {
        unsafe {
            let owner = GetWindow(hwnd, GW_OWNER);
            let mut bounds: RECT = std::mem::zeroed();
            GetWindowRect(owner, &mut bounds);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(
                MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
                &mut info,
            );
            let work = info.rcWork;
            if IsIconic(owner) != 0 || IsWindowVisible(owner) == 0 {
                bounds = work;
            }
            let s = |n| self.scale(n);
            let (width, height) = (s(412), s(164));
            let x = ((bounds.left + bounds.right - width) / 2)
                .min(work.right - width)
                .max(work.left);
            let y = ((bounds.top + bounds.bottom - height) / 2)
                .min(work.bottom - height)
                .max(work.top);
            SetWindowPos(
                hwnd,
                null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            interface::apply_corners(hwnd, self.theme.high_contrast);
            SetWindowTextW(hwnd, wide(self.heading()).as_ptr());
            let discard = self.prompt == Prompt::Discard;
            for (id, label, x, width) in [
                (IDNO, "放弃更改", if discard { 146 } else { 20 }, 106),
                (IDCANCEL, "继续编辑", if discard { 262 } else { 158 }, 128),
                (IDYES, "保存", 296, 94),
            ] {
                if discard && id == IDYES {
                    continue;
                }
                let button = CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    wide(tr(label)).as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
                    s(x),
                    s(106),
                    s(width),
                    s(36),
                    hwnd,
                    id as HMENU,
                    GetModuleHandleW(null()),
                    null(),
                );
                if button.is_null() {
                    EndDialog(hwnd, IDCANCEL as isize);
                    return;
                }
                SendMessageW(button, WM_SETFONT, self.font as usize, 0);
                SetWindowSubclass(button, Some(design::hover_proc), 1, 0);
            }
            SetFocus(GetDlgItem(hwnd, self.default_button()));
        }
    }
    unsafe fn paint(&self, hwnd: HWND, dc: HDC) {
        unsafe {
            let s = |n| self.scale(n);
            let t = self.theme;
            let mut bounds = RECT::default();
            GetClientRect(hwnd, &mut bounds);
            design::fill(dc, bounds, t.surface);
            design::card(dc, bounds, t.surface, t.control_border, s(16));
            let title = if interface::code() {
                format!("// {}", self.heading())
            } else {
                self.heading().to_string()
            };
            let flags = DT_SINGLELINE | DT_VCENTER | DT_LEFT;
            design::text(
                dc,
                &title,
                design::rect(s(24), s(19), s(366), s(30)),
                self.title,
                if interface::code() {
                    t.secondary()
                } else {
                    t.text
                },
                flags,
            );
            let message = tr(match self.prompt {
                Prompt::Close => "关闭设置前，要保存本次修改吗？",
                Prompt::Exit => "退出 ChronoTray 前，要保存本次修改吗？",
                Prompt::Discard => "放弃所有页面尚未保存的设置？",
            });
            design::text(
                dc,
                message,
                design::rect(s(24), s(54), s(366), s(24)),
                self.font,
                t.muted,
                flags,
            );
        }
    }
    unsafe fn button(&self, item: &DRAWITEMSTRUCT) {
        unsafe {
            let (_buffer, item) = design::PaintBuffer::item(item);
            let t = self.theme;
            let main = item.CtlID as i32 == self.default_button();
            let hover = !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
            let focused = item.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
            let pressed = item.itemState & ODS_SELECTED != 0;
            let quiet = item.CtlID as i32 == IDNO && !hover && !pressed;
            let (mut bg, mut border, fg) = if main {
                (t.accent, t.accent, t.on_accent)
            } else if quiet {
                (t.surface, t.surface, t.muted)
            } else {
                (t.control, t.control_border, t.text)
            };
            if pressed || hover {
                bg = design::blend(bg, fg, if pressed { 18 } else { 8 });
            }
            if focused {
                border = if main { t.text } else { t.accent };
            }
            design::fill(item.hDC, item.rcItem, t.surface);
            if !quiet || focused {
                design::button_surface(item.hDC, item.rcItem, bg, border, self.scale(12), pressed);
            }
            design::text(
                item.hDC,
                &window_text(item.hwndItem),
                item.rcItem,
                self.font,
                fg,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
        }
        let Some(dialog) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog).as_ref()
        else {
            return 0;
        };
        match msg {
            WM_INITDIALOG => {
                dialog.init(hwnd);
                return 0;
            }
            WM_ERASEBKGND => (),
            WM_PAINT => {
                let mut ps = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                dialog.paint(hwnd, dc);
                EndPaint(hwnd, &ps);
            }
            WM_PRINTCLIENT => dialog.paint(hwnd, w as HDC),
            WM_DRAWITEM if l != 0 => dialog.button(&*(l as *const DRAWITEMSTRUCT)),
            WM_COMMAND if w >> 16 == BN_CLICKED as usize => {
                let mut id = w as i32;
                if id == IDOK {
                    id = GetDlgCtrlID(GetFocus());
                    if !matches!(id, IDYES | IDNO | IDCANCEL) {
                        id = dialog.default_button();
                    }
                }
                if !matches!(id, IDYES | IDNO | IDCANCEL) {
                    return 0;
                }
                EndDialog(hwnd, id as isize);
            }
            WM_CLOSE => {
                EndDialog(hwnd, IDCANCEL as isize);
            }
            _ => return 0,
        }
        1
    }
}
