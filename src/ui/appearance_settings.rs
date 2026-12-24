//! A single draft controls the settings shell and the click flyout. Preview
//! does not write the profile; Save and discard use the normal transaction.
use super::*;
use config::{CornerStyle, InterfaceConfig, InterfaceStyle, Navigation, Palette as Scheme, Skin};

pub(super) const PAGE: usize = 12;
pub(super) const FIRST_STYLE: u16 = 550;
pub(super) const CORNERS: u16 = 553;
pub(super) const FONT: u16 = 554;
pub(super) const SIZE: u16 = 555;
pub(super) const TRANSPARENCY: u16 = 556;
pub(super) const CLARITY: u16 = 557;
pub(super) const PREVIEW: u16 = 558;
pub(super) const RESET: u16 = 559;
const TRANSPARENCY_LABEL: u16 = 560;
const CLARITY_LABEL: u16 = 561;
const EFFECT_STATUS: u16 = 562;
pub(super) const STANDARD: u16 = 563;
pub(super) const CODE: u16 = 564;
pub(super) const PALETTE_CHOICE: u16 = 565;
pub(super) const NAVIGATION: u16 = 567;
pub(super) const FOREGROUND: u16 = 568;
pub(super) const BACKGROUND: u16 = 569;
pub(super) const PREVIEW_TIMER: usize = 87;
// TBM_GETPOS is WM_USER itself; Windows metadata omits zero-offset messages.
pub(super) const TBM_GETPOS: u32 = WM_USER;
const GLASS_CONTROLS_HEIGHT: i32 = 60;

pub(super) unsafe fn draw_style_card(item: &DRAWITEMSTRUCT, dark: bool) -> bool {
    unsafe {
        let style = (item.CtlID as usize)
            .checked_sub(FIRST_STYLE as usize)
            .and_then(|index| InterfaceStyle::ALL.get(index).copied());
        let id = item.CtlID as u16;
        if style.is_none() && !matches!(id, STANDARD | CODE | FOREGROUND | BACKGROUND) {
            return false;
        };
        let t = design::Theme::new(dark);
        let device_dpi = GetDpiForWindow(item.hwndItem).max(96);
        let dpi = interface::layout_dpi(device_dpi) as i32;
        let s = |n: i32| n * dpi / 96;
        let selected = !GetPropW(item.hwndItem, wide("LiteTray.Selected").as_ptr()).is_null();
        let hover = !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
        let pressed = item.itemState & ODS_SELECTED != 0;
        let focus = item.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
        let r = item.rcItem;
        design::fill(item.hDC, r, t.surface);
        let face = if pressed || hover || selected {
            t.tint
        } else {
            t.field
        };
        let outline = if selected || focus {
            t.accent
        } else {
            t.control_border
        };
        design::rounded(item.hDC, r, face, outline, s(12));

        let label = window_text(item.hwndItem);
        let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
        let mut bounds = r;
        if matches!(id, FOREGROUND | BACKGROUND) {
            let (fg, bg) = color_pair(&interface::current(), dark);
            let swatch = design::rect(s(8), (r.bottom - s(14)) / 2, s(14), s(14));
            design::rounded(
                item.hDC,
                swatch,
                if id == FOREGROUND { fg } else { bg },
                t.control_border,
                s(6),
            );
            bounds.left += s(22);
        } else if let Some(material) = style {
            bounds.top = r.bottom - s(32);
            let sample = design::rect(s(12), s(9), r.right - s(24), bounds.top - s(9));
            draw_material_sample(item.hDC, sample, material, t, dpi);
        } else {
            let glyph = if id == CODE { "\u{e943}" } else { "\u{e787}" };
            let icon = make_font(s(17), 400, "Segoe MDL2 Assets");
            design::text(
                item.hDC,
                glyph,
                design::rect(s(12), 0, s(26), r.bottom),
                icon,
                if id == CODE { t.secondary() } else { t.accent },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            DeleteObject(icon);
            bounds.left += s(28);
        }
        design::text(
            item.hDC,
            &label,
            bounds,
            font,
            if selected { t.accent } else { t.text },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        true
    }
}

unsafe fn draw_material_sample(
    dc: HDC,
    area: RECT,
    material: InterfaceStyle,
    theme: design::Theme,
    dpi: i32,
) {
    unsafe {
        let s = |n: i32| n * dpi / 96;
        let width = (area.right - area.left).min(s(100));
        let height = (area.bottom - area.top).min(s(54));
        let x = (area.left + area.right - width) / 2;
        let y = (area.top + area.bottom - height) / 2;
        let window = design::rect(x, y, width, height);
        let mut inset = window;
        InflateRect(&mut inset, -s(6), -s(6));
        let accent = theme.accent;
        let edge = theme.control_border;
        match material {
            InterfaceStyle::RefinedNative => {
                design::rounded(dc, window, theme.surface, edge, s(8));
                design::rounded(dc, inset, theme.control, edge, s(6));
            }
            InterfaceStyle::SoftSkeuomorphic => {
                design::rounded(dc, window, theme.control, edge, s(10));
                let mut shadow = inset;
                OffsetRect(&mut shadow, s(1), s(2));
                let shade = design::blend(theme.surface, 0, 32);
                design::rounded(dc, shadow, shade, shade, s(8));
                design::rounded(
                    dc,
                    inset,
                    theme.surface,
                    design::blend(theme.control, theme.text, 26),
                    s(8),
                );
            }
            InterfaceStyle::LiquidGlass => {
                let tint = design::blend(theme.surface, accent, 46);
                let cool = design::blend(theme.surface, theme.secondary(), 44);
                design::rounded(dc, window, tint, tint, s(10));
                let right = design::rect(x + width / 2, y, width - width / 2, height);
                design::rounded(dc, right, cool, cool, s(10));
                let pane = design::blend(tint, theme.surface, 50);
                design::rounded(
                    dc,
                    inset,
                    pane,
                    design::blend(theme.surface, theme.text, 48),
                    s(8),
                );
            }
        }
        let mid = y + height / 2;
        let dot = design::rect(inset.left + s(6), mid - s(4), s(8), s(8));
        design::rounded(dc, dot, accent, accent, s(8));
        let line = design::rect(dot.right + s(5), mid - s(1), width / 3, s(2));
        design::fill(dc, line, theme.muted);
    }
}

fn color_pair(config: &InterfaceConfig, dark: bool) -> (u32, u32) {
    if let Some(colors) = config.custom_colors(dark) {
        colors.colorrefs()
    } else {
        let theme = design::Theme::new(dark);
        (theme.text, theme.bg)
    }
}

fn appearance_choice(appearance: Appearance) -> usize {
    match appearance {
        Appearance::System => 0,
        Appearance::Light => 1,
        Appearance::Dark => 2,
    }
}

impl App {
    pub(super) unsafe fn interface_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let total = width - 260;
            let inspector = (total * 48 / 100).clamp(382, 482);
            let left = 224 + total - inspector;
            let label = 106;
            let field = inspector - label - 6;
            let input = left + label + 6;
            let height = self.create_canvas(c, total - inspector - 28);
            let enabled = c.interface.style == InterfaceStyle::LiquidGlass;
            // Keep every row and the material hit targets stationary. Only the
            // glass-specific row below the cards changes visibility.
            let available = height.min(740) - GLASS_CONTROLS_HEIGHT;
            let gap = ((available - 480) / 12).clamp(0, 15);
            let skin_y = 122 + gap;
            let palette_y = skin_y + 54 + gap;
            let mode_y = palette_y + 40 + gap;
            let divider_y = mode_y + 46 + gap;
            let navigation_y = divider_y + 12 + gap;
            let step = 40 + gap;
            let corner_y = navigation_y + step;
            let font_y = corner_y + step;
            let size_y = font_y + step;
            let material_divider = size_y + 46 + gap;
            let heading_y = material_divider + 10 + gap;
            let sample_y = heading_y + 32 + gap;
            self.section("界面风格", left, 86, inspector - 150);
            self.button("恢复界面默认", RESET, left + inspector - 146, 80, 146);
            let half = (inspector - 10) / 2;
            for (id, name, x, skin) in [
                (STANDARD, "普通风格", left, Skin::Standard),
                (CODE, "代码风格", left + half + 10, Skin::Code),
            ] {
                let button = self.control(
                    "BUTTON",
                    name,
                    id,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    x,
                    skin_y,
                    half,
                    42,
                );
                if skin == c.interface.skin {
                    SetPropW(button, wide("LiteTray.Selected").as_ptr(), 1usize as HANDLE);
                }
            }
            self.label("配色", left, palette_y + 6, label, 24);
            self.combo(
                &Scheme::ALL.map(Scheme::label),
                c.interface.palette as usize,
                PALETTE_CHOICE,
                input,
                palette_y,
                field - 142,
            );
            SendMessageW(
                self.field(PALETTE_CHOICE),
                CB_SETMINVISIBLE,
                Scheme::ALL.len(),
                0,
            );
            self.button("前景", FOREGROUND, input + field - 136, palette_y, 65);
            self.button("背景", BACKGROUND, input + field - 65, palette_y, 65);
            self.label("颜色模式", left, mode_y + 6, label, 24);
            self.combo(
                &["跟随 Windows", "浅色", "深色"],
                appearance_choice(c.appearance),
                501,
                input,
                mode_y,
                field,
            );
            self.divider(left, divider_y, inspector);
            self.label("设置导航", left, navigation_y + 6, label, 24);
            self.combo(
                &["左侧导航", "顶部导航"],
                c.interface.navigation as usize,
                NAVIGATION,
                input,
                navigation_y,
                field,
            );
            self.label("边角形状", left, corner_y + 6, label, 24);
            self.combo(
                &["圆角", "直角"],
                usize::from(c.interface.corners == CornerStyle::Square),
                CORNERS,
                input,
                corner_y,
                field,
            );
            self.label("界面字体", left, font_y + 6, label, 24);
            self.font_combo(
                Some(if c.interface.skin == Skin::Code {
                    "等宽字体 · Consolas"
                } else {
                    "跟随系统字体"
                }),
                c.interface.font_family.as_deref(),
                FONT,
                input,
                font_y,
                field,
            );
            SendMessageW(
                self.field(FONT),
                CB_SETDROPPEDWIDTH,
                self.scale(320) as usize,
                0,
            );
            SendMessageW(self.field(FONT), CB_SETMINVISIBLE, 10, 0);
            self.label("界面字号", left, size_y + 6, label, 24);
            let sizes = (InterfaceConfig::MIN_FONT_SIZE..=InterfaceConfig::MAX_FONT_SIZE)
                .map(|size| size.to_string())
                .collect::<Vec<_>>();
            self.combo(
                &sizes.iter().map(String::as_str).collect::<Vec<_>>(),
                (c.interface.font_size - InterfaceConfig::MIN_FONT_SIZE) as usize,
                SIZE,
                input,
                size_y,
                field,
            );
            self.divider(left, material_divider, inspector);
            self.section("窗口材质", left, heading_y, 128);
            let third = (inspector - 12) / 3;
            for (index, style) in InterfaceStyle::ALL.into_iter().enumerate() {
                let hwnd = self.control(
                    "BUTTON",
                    style.label(),
                    FIRST_STYLE + index as u16,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    left + index as i32 * (third + 6),
                    sample_y,
                    third,
                    80 + available - sample_y,
                );
                if c.interface.style == style {
                    SetPropW(hwnd, wide("LiteTray.Selected").as_ptr(), 1usize as HANDLE);
                }
            }
            for (index, (id, label_id, value, label)) in [
                (
                    TRANSPARENCY,
                    TRANSPARENCY_LABEL,
                    c.interface.transparency,
                    "透明程度",
                ),
                (
                    CLARITY,
                    CLARITY_LABEL,
                    c.interface.card_clarity,
                    "控件清晰度",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let x = left + index as i32 * (half + 10);
                let y = 80 + available;
                // A native trackbar takes its accessible name from the
                // preceding label. Keep each label next to its own control
                // in creation order as well as in the visual layout.
                self.control("STATIC", "", label_id, SS_LEFT as u32, x, y + 6, half, 24);
                let slider = self.control(
                    "msctls_trackbar32",
                    label,
                    id,
                    WS_TABSTOP | TBS_NOTICKS,
                    x,
                    y + 30,
                    half,
                    28,
                );
                SendMessageW(slider, TBM_SETRANGE, 0, 100 << 16);
                SendMessageW(slider, TBM_SETPAGESIZE, 0, 10);
                SendMessageW(slider, TBM_SETPOS, 1, value as isize);
                widgets::slider(slider);
            }
            self.control(
                "STATIC",
                "",
                EFFECT_STATUS,
                SS_RIGHT as u32,
                left + 136,
                heading_y + 5,
                inspector - 136,
                20,
            );
            SetPropW(
                self.field(EFFECT_STATUS),
                wide("LiteTray.Muted").as_ptr(),
                1usize as HANDLE,
            );
            widgets::caption_font(self.field(EFFECT_STATUS), self.dpi);
            if !enabled {
                for id in [
                    TRANSPARENCY,
                    CLARITY,
                    TRANSPARENCY_LABEL,
                    CLARITY_LABEL,
                    EFFECT_STATUS,
                ] {
                    ShowWindow(self.field(id), SW_HIDE);
                }
            }
            self.update_interface_controls();
        }
    }

    pub(super) fn collect_interface(&self) -> Result<InterfaceConfig, String> {
        let family = self.text(FONT);
        let config = InterfaceConfig {
            style: self.draft.interface.style,
            panel_content: self.draft.interface.panel_content,
            skin: self.draft.interface.skin,
            palette: Scheme::ALL[self.selected(PALETTE_CHOICE)],
            custom_light: self.draft.interface.custom_light,
            custom_dark: self.draft.interface.custom_dark,
            calendar_layout: self.draft.interface.calendar_layout,
            navigation: if self.selected(NAVIGATION) == 1 {
                Navigation::Top
            } else {
                Navigation::Sidebar
            },
            corners: if self.selected(CORNERS) == 1 {
                CornerStyle::Square
            } else {
                CornerStyle::Rounded
            },
            transparency: unsafe {
                SendMessageW(self.field(TRANSPARENCY), TBM_GETPOS, 0, 0).clamp(0, 100) as u32
            },
            card_clarity: unsafe {
                SendMessageW(self.field(CLARITY), TBM_GETPOS, 0, 0).clamp(0, 100) as u32
            },
            font_family: (self.selected(FONT) != 0).then_some(family),
            font_size: self.text(SIZE).parse().map_err(|_| "界面字号必须是整数")?,
        };
        config.validate()?;
        Ok(config)
    }

    /// Moves every control of the page to the draft. A value changed in the
    /// draft alone is otherwise read back from its control, and so undone,
    /// the next time the page is collected.
    pub(super) unsafe fn show_interface_draft(&self) {
        unsafe {
            if self.page != PAGE {
                return;
            }
            let interface = &self.draft.interface;
            let selected = wide("LiteTray.Selected");
            for (index, style) in InterfaceStyle::ALL.into_iter().enumerate() {
                let card = self.field(FIRST_STYLE + index as u16);
                if interface.style == style {
                    SetPropW(card, selected.as_ptr(), 1usize as HANDLE);
                } else {
                    RemovePropW(card, selected.as_ptr());
                }
                InvalidateRect(card, null(), 0);
            }
            let font = self.field(FONT);
            let family = match &interface.font_family {
                None => 0,
                Some(family) => {
                    let name = wide(family);
                    // Looking a name up completes a font list that is still
                    // waiting for its first use.
                    let found =
                        SendMessageW(font, CB_FINDSTRINGEXACT, usize::MAX, name.as_ptr() as isize);
                    if found >= 0 {
                        found
                    } else {
                        SendMessageW(font, CB_ADDSTRING, 0, name.as_ptr() as isize)
                    }
                }
            };
            for (id, choice) in [
                (501, appearance_choice(self.draft.appearance)),
                (PALETTE_CHOICE, interface.palette as usize),
                (NAVIGATION, interface.navigation as usize),
                (
                    CORNERS,
                    usize::from(interface.corners == CornerStyle::Square),
                ),
                (FONT, family.max(0) as usize),
                (
                    SIZE,
                    interface
                        .font_size
                        .saturating_sub(InterfaceConfig::MIN_FONT_SIZE)
                        as usize,
                ),
            ] {
                SendMessageW(self.field(id), CB_SETCURSEL, choice, 0);
            }
            for (id, value) in [
                (TRANSPARENCY, interface.transparency),
                (CLARITY, interface.card_clarity),
            ] {
                SendMessageW(self.field(id), TBM_SETPOS, 1, value as isize);
            }
            self.update_interface_controls();
        }
    }

    pub(super) unsafe fn update_interface_controls(&self) {
        unsafe {
            if self.page != PAGE {
                return;
            }
            let glass = self.draft.interface.style == InterfaceStyle::LiquidGlass;
            for id in [TRANSPARENCY, CLARITY] {
                EnableWindow(self.field(id), i32::from(glass));
            }
            set_text(
                self.field(TRANSPARENCY_LABEL),
                &format!(
                    "{} · {}%",
                    tr("透明程度"),
                    self.draft.interface.transparency
                ),
            );
            set_text(
                self.field(CLARITY_LABEL),
                &format!(
                    "{} · {}%",
                    tr("控件清晰度"),
                    self.draft.interface.card_clarity
                ),
            );
            set_text(
                self.field(EFFECT_STATUS),
                if glass && !interface::glass_active(self.hwnd) {
                    "系统透明效果不可用"
                } else {
                    ""
                },
            );
        }
    }

    pub(super) unsafe fn choose_interface_color(&mut self, id: u16) {
        unsafe {
            if let Err(error) = self.collect_page() {
                self.set_status(error);
                return;
            }
            let dark = self.dark();
            let (mut fg, mut bg) = color_pair(&self.draft.interface, dark);
            let channel = if id == FOREGROUND { &mut fg } else { &mut bg };
            if let Some(color) = self.choose_color(*channel) {
                *channel = color;
                let pair = Some(config::CustomColors::from_colorrefs(fg, bg));
                if dark {
                    self.draft.interface.custom_dark = pair;
                } else {
                    self.draft.interface.custom_light = pair;
                }
                SendMessageW(
                    self.field(PALETTE_CHOICE),
                    CB_SETCURSEL,
                    Scheme::Custom as usize,
                    0,
                );
                self.interface_input_changed(false);
            }
            self.receive();
        }
    }

    pub(super) unsafe fn interface_input_changed(&mut self, slider: bool) {
        unsafe {
            match self.collect_page() {
                Ok(()) => {
                    self.update_interface_controls();
                    if slider {
                        // Coalesce thumb tracking without rebuilding controls
                        // while the native slider owns mouse capture.
                        SetTimer(self.hwnd, PREVIEW_TIMER, 50, None);
                    } else {
                        PostMessageW(self.hwnd, WM_APPLY_INTERFACE, 0, 0);
                    }
                }
                Err(error) => self.set_status(error),
            }
        }
    }

    pub(super) unsafe fn apply_interface_preview(&mut self) {
        unsafe {
            KillTimer(self.hwnd, PREVIEW_TIMER);
            let previous = interface::current();
            let rebuild = previous.skin != self.draft.interface.skin
                || previous.palette != self.draft.interface.palette
                || previous.custom_light != self.draft.interface.custom_light
                || previous.custom_dark != self.draft.interface.custom_dark
                || previous.calendar_layout != self.draft.interface.calendar_layout
                || previous.panel_content != self.draft.interface.panel_content
                || previous.navigation != self.draft.interface.navigation
                || previous.style != self.draft.interface.style
                || previous.corners != self.draft.interface.corners
                || previous.font_family != self.draft.interface.font_family
                || previous.font_size != self.draft.interface.font_size
                || PALETTE
                    .with(Cell::get)
                    .is_some_and(|palette| palette.dark != self.dark());
            if rebuild {
                let old_dpi = interface::layout_dpi(self.dpi);
                let scroll = page::position(self.page_host);
                // Every control is destroyed and created again. Keep the old
                // frame on screen until the new one is complete, then show
                // it in one paint; otherwise each stage of the rebuild flashes.
                let cover = interface::FrameCover::show(self.hwnd);
                SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0);
                let defer = interface::DeferBackdrop::begin();
                self.recreate_resources();
                if previous.font_size != self.draft.interface.font_size {
                    self.resize_for_interface(old_dpi);
                }
                self.render();
                drop(defer);
                if !interface::commit_backdrop(self.hwnd) {
                    self.recreate_resources();
                    self.render();
                }
                if scroll > 0 {
                    page::scroll_to(self.page_host, scroll);
                }
                SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
                RedrawWindow(
                    self.hwnd,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
                );
                drop(cover);
                PostMessageW(self.hwnd, WM_PREPARE_PANELS, 0, 0);
            } else {
                interface::configure(&self.draft.interface);
                interface::apply_window(self.hwnd, self.build, self.dark(), false);
                for &panel in &self.panel_cache {
                    interface::apply_window(panel, self.build, self.dark(), true);
                }
                RedrawWindow(
                    self.hwnd,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ALLCHILDREN,
                );
            }
            self.update_interface_controls();
            let theme = design::Theme::new(self.dark());
            let adjusted = !theme.high_contrast
                && self
                    .draft
                    .interface
                    .custom_colors(self.dark())
                    .is_some_and(|colors| colors.colorrefs().0 != theme.text);
            self.set_status(if adjusted {
                format!(
                    "{} · {}",
                    tr("已自动调整文字对比度"),
                    tr("预览中 · 保存后生效")
                )
            } else {
                tr("预览中 · 保存后生效").to_owned()
            });
        }
    }

    pub(super) unsafe fn resize_for_interface(&self, old_dpi: u32) {
        unsafe {
            let mut bounds: RECT = std::mem::zeroed();
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetWindowRect(self.hwnd, &mut bounds) == 0
                || GetMonitorInfoW(
                    MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut info,
                ) == 0
            {
                return;
            }
            let dpi = interface::layout_dpi(self.dpi) as i32;
            let width = ((bounds.right - bounds.left) * dpi / old_dpi.max(1) as i32)
                .max(self.scale(1060))
                .min(info.rcWork.right - info.rcWork.left);
            let height = ((bounds.bottom - bounds.top) * dpi / old_dpi.max(1) as i32)
                .max(self.scale(820))
                .min(info.rcWork.bottom - info.rcWork.top);
            let left = bounds
                .left
                .clamp(info.rcWork.left, info.rcWork.right - width);
            let top = bounds
                .top
                .clamp(info.rcWork.top, info.rcWork.bottom - height);
            SetWindowPos(
                self.hwnd,
                null_mut(),
                left,
                top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub(super) unsafe fn discard_settings_draft(&mut self) {
        unsafe {
            KillTimer(self.hwnd, PREVIEW_TIMER);
            let previous = interface::current();
            let old_dpi = interface::layout_dpi(self.dpi);
            self.draft = self.saved.clone();
            self.cloud.discard();
            self.time_sync.discard();
            for page in self.settings_cache.drain(..) {
                DestroyWindow(page.window);
            }
            if previous != self.draft.interface
                || PALETTE
                    .with(Cell::get)
                    .is_some_and(|palette| palette.dark != self.dark())
            {
                self.recreate_resources();
                if previous.font_size != self.draft.interface.font_size {
                    self.resize_for_interface(old_dpi);
                }
                PostMessageW(self.hwnd, WM_PREPARE_PANELS, 0, 0);
            }
            self.render();
        }
    }
}
