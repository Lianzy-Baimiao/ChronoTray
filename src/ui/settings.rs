//! Settings composition. The persistent window shell owns navigation; each
//! page is prepared while hidden, then swapped into the content viewport.
use super::*;
const SS_ENDELLIPSIS: u32 = 0x4000;
const SS_NOTIFY: u32 = 0x0100;

pub(super) const RAIL: i32 = 100;
pub(super) const FOOTER: i32 = 50;
pub(super) fn page_left() -> i32 {
    if interface::top_navigation() {
        24
    } else {
        RAIL + 16
    }
}
pub(super) fn page_top() -> i32 {
    if interface::top_navigation() { 126 } else { 92 }
}

// Keep each destination's native id for tab activation, deep links and drafts.
pub(super) const GROUP: u16 = 120;
pub(super) unsafe fn draw_action(
    item: &DRAWITEMSTRUCT,
    t: design::Theme,
    hover: bool,
    focus: bool,
) -> bool {
    let glyph = match item.CtlID as u16 {
        503 => "\u{e838}",
        504 => "\u{e9d9}",
        EXIT => "\u{e7e8}",
        _ => return false,
    };
    unsafe {
        let dpi = interface::layout_dpi(GetDpiForWindow(item.hwndItem).max(96)) as i32;
        let s = |n: i32| n * dpi / 96;
        let r = item.rcItem;
        let dc = item.hDC;
        if focus || hover || item.itemState & ODS_SELECTED != 0 {
            design::rounded(
                dc,
                r,
                t.selection,
                if focus { t.accent } else { t.selection },
                s(10),
            );
        }
        let icon = make_font(s(17), 400, "Segoe MDL2 Assets");
        let flags = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
        design::text(
            dc,
            glyph,
            design::rect(0, 0, s(38), r.bottom),
            icon,
            if hover { t.accent } else { t.muted },
            flags,
        );
        if item.CtlID != u32::from(EXIT) {
            design::text(
                dc,
                "\u{e76c}",
                design::rect(r.right - s(38), 0, s(38), r.bottom),
                icon,
                t.muted,
                flags,
            );
        }
        DeleteObject(icon);
        let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
        design::text(
            dc,
            &window_text(item.hwndItem),
            RECT {
                left: s(48),
                right: r.right - s(44),
                ..r
            },
            font,
            t.text,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    true
}
pub(super) unsafe fn draw_preset(
    item: &DRAWITEMSTRUCT,
    t: design::Theme,
    selected: bool,
    hover: bool,
    focus: bool,
) -> bool {
    let Some(index) = (item.CtlID as u16).checked_sub(PRESET).map(usize::from) else {
        return false;
    };
    let Some(&(name, top, bottom)) = PRESETS.get(index) else {
        return false;
    };
    unsafe {
        let r = item.rcItem;
        let scale = |n: i32| n * r.bottom / 96;
        let active = hover || selected || item.itemState & ODS_SELECTED != 0;
        let fill = if active { t.tint } else { t.field };
        let edge = if focus || selected {
            t.accent
        } else if hover {
            t.control_border
        } else {
            t.border
        };
        design::rounded(item.hDC, r, fill, edge, scale(18));
        let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
        let display = make_font(scale(19), 600, &design::font_face());
        let caption = make_font(scale(12), 400, &design::font_face());
        let now = Local::now();
        let sample = config::ClockConfig {
            top_line: top.into(),
            bottom_line: bottom.into(),
            show_seconds: false,
            date_format: preset_date(index).into(),
            ..Default::default()
        };
        let lines =
            clock::frame_with_weather(&sample, Some(&clock::weather_format::sample(now)), now).text;
        let flags = DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        let bounds =
            |top, height| design::rect(scale(6), scale(top), r.right - scale(12), scale(height));
        design::text(item.hDC, &lines.top, bounds(9, 26), display, t.text, flags);
        design::text(item.hDC, &lines.bottom, bounds(35, 22), font, t.text, flags);
        design::text(
            item.hDC,
            tr(name),
            bounds(64, 22),
            caption,
            if selected { t.accent } else { t.muted },
            flags,
        );
        DeleteObject(display);
        DeleteObject(caption);
        if focus {
            let mut ring = r;
            InflateRect(&mut ring, -scale(4), -scale(4));
            DrawFocusRect(item.hDC, &ring);
        }
    }
    true
}
pub(super) const DISCARD: u16 = 21;
pub(super) const PANEL: usize = 13;
pub(super) const TOP_TOKEN: u16 = 236;
pub(super) const BOTTOM_TOKEN: u16 = 237;
pub(super) const TOOLTIP_TOKEN: u16 = 814;
pub(super) const TOOLTIP_SAMPLE: u16 = 815;
pub(super) const LINE_FIELDS: &[(&str, &str)] = &[
    ("时间", "%time%"),
    ("日期", "%date%"),
    ("星期", "%weekday%"),
    ("星期简写", "%weekday_short%"),
    ("周数", "%week%"),
    ("天气", "%weather%"),
    ("当前温度", "%weather_temp%"),
    ("农历", "%lunar%"),
    ("农历智能", "%lunar_smart%"),
    ("农历简写", "%lunar_short%"),
    ("农历完整", "%lunar_full%"),
    ("农历年", "%lunar_year%"),
    ("农历月", "%lunar_month%"),
    ("农历日", "%lunar_day%"),
    ("生肖", "%lunar_zodiac%"),
    ("节气", "%solar_term%"),
    ("节日", "%festival%"),
    ("干支纪日", "%lunar_cycles%"),
    ("年份", "%year%"),
    ("两位年份", "%year2%"),
    ("月份", "%month2%"),
    ("日期中的日", "%day2%"),
    ("小时", "%hour%"),
    ("12 小时", "%hour12%"),
    ("分钟", "%minute%"),
    ("秒钟", "%second%"),
    ("上午或下午", "%ampm%"),
];
pub(super) const TOOLTIP_FIELDS: &[(&str, &str)] = &[
    ("时间", "%time%"),
    ("日期", "%date%"),
    ("星期", "%weekday%"),
    ("星期简写", "%weekday_short%"),
    ("周数", "%week%"),
    ("天气", "%weather%"),
    ("当前温度", "%weather_temp%"),
    ("体感温度", "%weather_feels%"),
    ("相对湿度", "%weather_humidity%"),
    ("风向", "%weather_wind_dir%"),
    ("风速", "%weather_wind%"),
    ("今日最低温", "%weather_low%"),
    ("今日最高温", "%weather_high%"),
    ("降水概率", "%weather_rain%"),
    ("城市", "%weather_city%"),
    ("3日天气", "%weather_3day%"),
    ("近期天气", "%weather_recent%"),
    ("农历", "%lunar%"),
    ("农历智能", "%lunar_smart%"),
    ("农历简写", "%lunar_short%"),
    ("农历完整", "%lunar_full%"),
    ("农历年", "%lunar_year%"),
    ("农历月", "%lunar_month%"),
    ("农历日", "%lunar_day%"),
    ("生肖", "%lunar_zodiac%"),
    ("节气", "%solar_term%"),
    ("节日", "%festival%"),
    ("干支纪日", "%lunar_cycles%"),
    ("黄历宜", "%almanac_suitable%"),
    ("黄历忌", "%almanac_avoid%"),
    ("年份", "%year%"),
    ("两位年份", "%year2%"),
    ("月份", "%month2%"),
    ("日期中的日", "%day2%"),
    ("小时", "%hour%"),
    ("12 小时", "%hour12%"),
    ("分钟", "%minute%"),
    ("秒钟", "%second%"),
    ("上午或下午", "%ampm%"),
    ("分隔符", "%divider%"),
    ("换行", "%newline%"),
];

fn clip_field_sample(text: &str, max_units: usize) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for ch in text.chars() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if units + w > max_units {
            return format!("{}…", out.trim_end());
        }
        out.push(ch);
        units += w;
    }
    out
}

fn field_dropdown_items(fields: &[(&str, &str)], c: &Config) -> Vec<String> {
    let now = Local::now();
    let weather = clock::weather_format::sample(now);
    let mut items = Vec::with_capacity(fields.len() + 1);
    items.push(tr("插入字段").to_string());
    for (label, token) in fields {
        let sample = match *token {
            "%newline%" => "↵".to_string(),
            "%divider%" => clock::DIVIDER.to_string(),
            _ => {
                let value = clock::format_with_weather(token, &c.clock, Some(&weather), now);
                if value.is_empty() {
                    match *token {
                        "%solar_term%" => format!("{} 冬至", tr("如")),
                        "%festival%" => format!("{} 春节", tr("如")),
                        _ => value,
                    }
                } else {
                    let single_line = value.replace('\n', " / ");
                    clip_field_sample(&single_line, 20)
                }
            }
        };
        if sample.is_empty() {
            items.push(tr(label).to_string());
        } else {
            items.push(format!("{} · {sample}", tr(label)));
        }
    }
    items
}

pub(super) fn preset_date(index: usize) -> &'static str {
    if index == 3 { "yyyymmdd" } else { "yyyy/MM/dd" }
}

// Keep related options within reading distance on a maximized window.
pub(super) fn content_column(width: i32, limit: i32) -> (i32, i32) {
    let available = width - 260;
    let w = available.min(limit);
    (224 + (available - w) / 2, w)
}
pub(super) const CREDENTIALS: u16 = 421;
const HOST_LABEL: u16 = 422;
pub(super) const FORMAT_HELP: u16 = 233;
pub(super) const TEMPLATE_HINT: u16 = 234;
const CLOCK_LAYOUT: u16 = 239;
const ABOUT_TITLE: u16 = 238;
struct Area {
    title: &'static str,
    icon: icons::Icon,
    pages: &'static [usize],
}
const AREAS: [Area; 6] = [
    Area {
        title: "界面",
        icon: icons::Icon::Layout,
        pages: &[PANEL, appearance_settings::PAGE],
    },
    Area {
        title: "时钟",
        icon: icons::Icon::Clock,
        pages: &[1, 7, 2, time_sync_settings::PAGE],
    },
    Area {
        title: "提醒",
        icon: icons::Icon::List,
        pages: &[8, 6, 9],
    },
    Area {
        title: "天气",
        icon: icons::Icon::Weather,
        pages: &[3, 10],
    },
    Area {
        title: "偏好",
        icon: icons::Icon::Settings,
        pages: &[4, cloud_settings::PAGE, 11],
    },
    Area {
        title: "关于",
        icon: icons::Icon::About,
        pages: &[5],
    },
];
impl Area {
    fn id(&self) -> u16 {
        GROUP + self.pages[0] as u16
    }
}
fn area(page: usize) -> &'static Area {
    AREAS
        .iter()
        .find(|area| area.pages.contains(&page))
        .expect("settings page has a navigation area")
}
pub(super) fn main_id(page: usize) -> u16 {
    area(page).id()
}
pub(super) fn main_icon(id: u16) -> Option<icons::Icon> {
    AREAS.iter().find(|a| a.id() == id).map(|a| a.icon)
}
pub(super) fn is_tab(id: u16) -> bool {
    (NAV + 1..NAV + PAGES.len() as u16).contains(&id)
}
// Keep the full accessible name on the button, including in narrow windows.
pub(super) fn tab_label(id: u16) -> &'static str {
    let page = (id - NAV) as usize;
    tr(match page {
        1 => "时钟内容",
        2 => "交互与多屏",
        3 => "天气来源",
        7 => "时钟样式",
        10 => "天气格式",
        appearance_settings::PAGE => "外观",
        _ => PAGES[page],
    })
}
impl App {
    pub(super) unsafe fn create_navigation(&mut self, width: i32) {
        unsafe {
            let top = interface::top_navigation();
            for (index, a) in AREAS.iter().enumerate() {
                let index = index as i32;
                let (x, y, w, h) = if top {
                    (index * 114, 0, 108, 38)
                } else {
                    (8, index * 86, RAIL - 16, 74)
                };
                let button = self.control(
                    "BUTTON",
                    if a.pages[0] == 8 && i18n::english() {
                        "Reminders"
                    } else {
                        a.title
                    },
                    a.id(),
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    x,
                    y,
                    w,
                    h,
                );
                if !top {
                    widgets::caption_font(button, self.dpi);
                }
            }
            if !top {
                page::finish(self.sidebar);
            }
            let tab_y = page_top() - 46;
            let left = page_left();
            for a in &AREAS {
                if a.pages.len() == 1 {
                    continue;
                }
                let right = width + 28;
                let cell = ((right - left) / a.pages.len() as i32).min(158);
                for (index, &page) in a.pages.iter().enumerate() {
                    let tab = self.button(
                        PAGES[page],
                        NAV + page as u16,
                        left + index as i32 * cell,
                        tab_y,
                        cell - 4,
                    );
                    ShowWindow(tab, SW_HIDE);
                }
            }
            self.button("启用任务栏时钟", HOME_CLOCK_ACTION, width - 212, tab_y, 216);
            let title = self.control(
                "STATIC",
                "关于与更新",
                ABOUT_TITLE,
                SS_LEFT as u32,
                left + 20,
                tab_y + 5,
                330,
                28,
            );
            SendMessageW(title, WM_SETFONT, self.title_font as usize, 0);
            ShowWindow(title, SW_HIDE);
        }
    }
    pub(super) unsafe fn select_navigation(&self) {
        unsafe {
            let group = area(self.page);
            let mut changes = Vec::new();
            for a in &AREAS {
                if a.pages.len() == 1 {
                    continue;
                }
                for &page in a.pages {
                    let tab = self.field(NAV + page as u16);
                    let show = group.pages.contains(&page);
                    if !tab.is_null()
                        && (GetWindowLongW(tab, GWL_STYLE) as u32 & WS_VISIBLE != 0) != show
                    {
                        changes.push((tab, show));
                    }
                }
            }
            let about = self.field(ABOUT_TITLE);
            let show_about = self.page == 5;
            if !about.is_null()
                && (GetWindowLongW(about, GWL_STYLE) as u32 & WS_VISIBLE != 0) != show_about
            {
                changes.push((about, show_about));
            }
            if changes.is_empty() {
                return;
            }
            let mut hdwp = BeginDeferWindowPos(changes.len() as i32);
            for &(hwnd, show) in &changes {
                if hdwp.is_null() {
                    break;
                }
                let flags = SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | if show {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    };
                hdwp = DeferWindowPos(hdwp, hwnd, null_mut(), 0, 0, 0, 0, flags);
            }
            if hdwp.is_null() || EndDeferWindowPos(hdwp) == 0 {
                for &(hwnd, show) in &changes {
                    ShowWindow(hwnd, if show { SW_SHOWNA } else { SW_HIDE });
                }
            }
        }
    }
}

/// Pages kept alive while hidden, and built during idle time before their
/// first visit, most expensive first. They are the form pages whose controls
/// show nothing but draft values, and the organizer views,
/// which own their state and catch up with the store when shown.
pub(super) const KEPT_PAGES: [usize; 9] = [PANEL, appearance_settings::PAGE, 7, 8, 6, 9, 1, 10, 4];

/// Identifies one built page: its layout, its palette and the draft values
/// its own controls show. Another page's edits leave the key unchanged.
#[derive(PartialEq, Eq)]
pub(super) struct PageKey {
    pub page: usize,
    layout: (i32, i32, u32),
    dark: bool,
    bound: Vec<u8>,
}
impl PageKey {
    pub fn new(page: usize, layout: (i32, i32, u32), dark: bool, config: &Config) -> Option<Self> {
        Some(Self {
            page,
            layout,
            dark,
            bound: bound_values(page, config)?,
        })
    }
    /// The key of the same built page once its controls were collected into
    /// `config`: a page's own edits must not discard its controls.
    pub fn collected(self, config: &Config) -> Option<Self> {
        Some(Self {
            bound: bound_values(self.page, config)?,
            ..self
        })
    }
}
fn bound_values(page: usize, config: &Config) -> Option<Vec<u8>> {
    // No rest pattern: a new clock setting must be assigned to the page that
    // shows it before this compiles.
    let config::ClockConfig {
        top_line,
        bottom_line,
        date_format,
        time_format,
        weather_format,
        show_seconds,
        show_lunar,
        show_almanac,
        font_family,
        font_size,
        width,
        click_action: _,
        volume_scroll: _,
        volume_mute: _,
        compact_two_lines,
        top_color,
        bottom_color,
        alignment,
        tooltip_line,
        top_style,
        bottom_style,
    } = &config.clock;
    match page {
        1 => serde_json::to_vec(&(
            top_line,
            bottom_line,
            date_format,
            time_format,
            show_seconds,
            width,
            compact_two_lines,
        )),
        7 => serde_json::to_vec(&(
            font_family,
            font_size,
            top_color,
            bottom_color,
            alignment,
            tooltip_line,
            top_style,
            bottom_style,
        )),
        10 => serde_json::to_vec(weather_format),
        PANEL => serde_json::to_vec(&(
            config.interface.panel_content,
            config.interface.calendar_layout,
            show_lunar,
            show_almanac,
        )),
        4 => serde_json::to_vec(&(
            config.language,
            config.start_with_windows,
            config.release_settings_cache_on_close,
            &config.proxy,
        )),
        appearance_settings::PAGE => serde_json::to_vec(&(&config.interface, config.appearance)),
        6 | 8 | 9 => Ok(Vec::new()),
        _ => return None,
    }
    .ok()
}
pub(super) struct CachedPage {
    pub key: PageKey,
    pub window: HWND,
    pub children: Vec<HWND>,
    pub fields: HashMap<u16, HWND>,
}

pub(super) const PRESET: u16 = 830;
pub(super) const WEATHER_FORMAT: u16 = 221;
pub(super) const WEATHER_PRESET: u16 = 222;
pub(super) const WEATHER_FIELD: u16 = 223;
pub(super) const WEATHER_PRECISION: u16 = 224;
const WEATHER_SAMPLE: u16 = 225;
pub(super) const OPEN_WEATHER_FORMAT: u16 = 226;
pub(super) const VOLUME_SCROLL: u16 = 227;
pub(super) const VOLUME_MUTE: u16 = 228;
pub(super) const COMPACT_LAYOUT: u16 = 229;
pub(super) const HOME_CLOCK_ACTION: u16 = 230;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HomeClockAction {
    Enable,
    RetryRestore,
    Wait,
    Hidden,
}
pub(super) fn home_clock_action(
    enabled: bool,
    status: Option<chronotray::taskbar_service::Status>,
) -> HomeClockAction {
    use chronotray::taskbar_service::Status;
    if status == Some(Status::RestoreBlocked) {
        HomeClockAction::RetryRestore
    } else if enabled {
        HomeClockAction::Hidden
    } else if matches!(
        status,
        Some(Status::Preparing | Status::Busy | Status::Restoring)
    ) {
        HomeClockAction::Wait
    } else {
        HomeClockAction::Enable
    }
}
pub(super) const LANGUAGE: u16 = 505;
pub(super) const RELEASE_SETTINGS_CACHE: u16 = 506;
pub(super) const PRESETS: [(&str, &str, &str); 4] = [
    ("Windows 简洁", "%time%", "%date%"),
    ("日期与星期", "%time%", "%month2%/%day2% %weekday_short%"),
    ("时间与天气", "%time%  %weekday_short%", "%weather%"),
    ("紧凑年月日", "%time%", "%date%"),
];
impl App {
    pub(super) unsafe fn update_home_clock_controls(&self) {
        unsafe {
            let button = self.field(HOME_CLOCK_ACTION);
            let action = if self.page == PANEL {
                let status = self
                    .taskbar
                    .as_ref()
                    .map(|service| service.snapshot().status);
                home_clock_action(self.clock_enabled(), status)
            } else {
                HomeClockAction::Hidden
            };
            let show = action != HomeClockAction::Hidden;
            if show {
                set_text(
                    button,
                    if action == HomeClockAction::RetryRestore {
                        "重试恢复"
                    } else {
                        "启用任务栏时钟"
                    },
                );
                EnableWindow(button, i32::from(action != HomeClockAction::Wait));
            }
            if (GetWindowLongW(button, GWL_STYLE) as u32 & WS_VISIBLE != 0) != show {
                ShowWindow(button, if show { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }

    pub(super) unsafe fn enable_home_clock(&mut self) {
        unsafe {
            // The home action changes only the saved enable preference. Draft
            // edits from another page must not become live as a side effect.
            let mut config = self.saved.clone();
            config.tray.clock_enabled = true;
            if let Err(error) = config::save(&config::data_dir().join("config.json"), &config) {
                self.set_status(error);
                return;
            }
            self.saved = config;
            self.draft.tray.clock_enabled = true;
            let result = self
                .taskbar
                .as_ref()
                .map(|service| service.configure(self.saved.clone(), taskbar_now()))
                .transpose();
            self.set_status(match result {
                Ok(_) => tr("已启用任务栏时钟").into(),
                Err(error) => error,
            });
            self.update_views();
            self.schedule_tick();
        }
    }

    pub(super) unsafe fn tray_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, w) = content_column(width, 664);
            let field = x + w - 226;
            self.section("鼠标操作", x, 96, w);
            self.label("点击时钟", x, 148, w - 240, 24);
            self.combo(
                &["时间弹层", "系统日历"],
                usize::from(c.clock.click_action == ClickAction::SystemCalendar),
                208,
                field,
                142,
                226,
            );
            self.check(
                "时钟滚轮调音量 · 每格 2%",
                c.clock.volume_scroll,
                VOLUME_SCROLL,
                x,
                194,
                w,
            );
            self.check(
                "时钟中键静音 / 恢复",
                c.clock.volume_mute,
                VOLUME_MUTE,
                x,
                242,
                w,
            );
            self.divider(x, 292, w);
            let base = 316;
            self.section("时钟与图标", x, base, w);
            self.label("时钟显示范围", x, base + 53, w - 240, 24);
            self.combo(
                &["所有显示器", "仅主显示器", "指定显示器"],
                match c.tray.scope {
                    MonitorScope::All => 0,
                    MonitorScope::Primary => 1,
                    MonitorScope::Selected => 2,
                },
                301,
                field,
                base + 46,
                226,
            );
            self.check(
                "复制主屏托盘图标到副屏",
                c.tray.enabled && c.tray.show_icons,
                308,
                x,
                base + 96,
                w,
            );
            self.button("刷新", 307, x + w - 112, base + 142, 112);
            self.monitor_rows = monitors::choices(&self.monitor_snapshot, &c.tray.selected_devices);
            let list = self.control(
                "LISTBOX",
                "",
                305,
                WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_MULTIPLESEL as u32,
                x,
                base + 194,
                w,
                110,
            );
            for (index, row) in self.monitor_rows.iter().enumerate() {
                SendMessageW(list, LB_ADDSTRING, 0, wide(&row.label).as_ptr() as isize);
                SendMessageW(list, LB_SETSEL, usize::from(row.selected), index as isize);
            }
            self.control(
                "STATIC",
                &self.monitor_summary(),
                306,
                SS_LEFT as u32,
                x,
                base + 148,
                w - 136,
                46,
            );
            self.sync_monitor_list();
        }
    }
    pub(super) unsafe fn sync_monitor_list(&self) {
        unsafe {
            let selected = self.selected(301) == 2;
            for id in [305, 306, 307] {
                ShowWindow(self.field(id), if selected { SW_SHOWNA } else { SW_HIDE });
            }
            set_text(self.field(306), &self.monitor_summary());
            InvalidateRect(self.page_host, null(), 0);
        }
    }

    pub(super) unsafe fn general_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, w) = content_column(width, 664);
            self.section("启动与语言", x, 96, w);
            self.check(
                "登录 Windows 时启动 ChronoTray",
                c.start_with_windows,
                502,
                x,
                148,
                w,
            );
            self.label("界面语言", x, 206, w - 240, 24);
            self.combo(
                &["跟随系统", "简体中文", "English"],
                match c.language {
                    Language::System => 0,
                    Language::ZhCn => 1,
                    Language::En => 2,
                },
                LANGUAGE,
                x + w - 226,
                200,
                226,
            );
            self.divider(x, 258, w);
            self.proxy_settings(c, x, w, 286);
            self.flow_divider(proxy_settings::TOOLS, x, 350, w);
            self.section("数据与维护", x, 378, w);
            self.check(
                "关闭设置窗口时释放页面缓存",
                c.release_settings_cache_on_close,
                RELEASE_SETTINGS_CACHE,
                x,
                424,
                w,
            );
            self.caption(
                "关闭设置后释放缓存页面并整理内存，重新打开时按需重建",
                x,
                456,
                w,
                24,
            );
            self.button("打开配置目录", 503, x, 490, w);
            self.button("导出诊断信息", 504, x, 536, w);
            self.divider(x, 590, w);
            self.button("退出 ChronoTray", EXIT, x, 610, w);
            self.sync_proxy_controls();
        }
    }

    // A disclosure moves the following section as a unit. Use current client
    // coordinates so toggling it on a scrolled page cannot accumulate offsets.
    unsafe fn flow_divider(&mut self, id: u16, x: i32, y: i32, w: i32) {
        unsafe {
            let line = self.control("STATIC", "", id, 0, x, y, w, 1);
            widgets::divider(line);
        }
    }
    pub(super) unsafe fn flow_after(&self, section: u16, anchor: u16, gap: i32) {
        unsafe {
            let line = self.field(section);
            let Some(first) = self.children.iter().position(|&child| child == line) else {
                return;
            };
            let bottom = widgets::field_box(self.field(anchor), self.page_host).bottom;
            let delta = bottom + self.scale(gap) - widgets::field_box(line, self.page_host).top;
            if delta == 0 {
                return;
            }
            for &child in &self.children[first..] {
                if GetParent(child) != self.page_host {
                    continue;
                }
                let mut rect = RECT::default();
                GetWindowRect(child, &mut rect);
                MapWindowPoints(
                    null_mut(),
                    self.page_host,
                    &mut rect as *mut RECT as *mut POINT,
                    2,
                );
                SetWindowPos(
                    child,
                    null_mut(),
                    rect.left,
                    rect.top + delta,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            InvalidateRect(self.page_host, null(), 0);
        }
    }

    pub(super) unsafe fn weather_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, total) = content_column(width, 548);
            self.section("城市", x, 96, total - 180);
            self.check("启用天气", c.weather.enabled, 400, x + total - 150, 94, 150);
            self.location_controls(x, total);
            self.divider(x, 276, total);
            self.weather_services(c, x, total);
        }
    }

    pub(super) unsafe fn weather_services(&mut self, c: &Config, x: i32, total: i32) {
        unsafe {
            let base = 298;
            let right = x + total - 304;
            self.section("来源优先级", x, base + 5, total - 314);
            self.combo(&[], 0, 405, right, base, 180);
            let action = x + total - 112;
            self.button("添加", 406, action, base, 112);
            self.control(
                "LISTBOX",
                "",
                404,
                WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32,
                x,
                base + 50,
                total - 124,
                126,
            );
            for (i, (name, id)) in [("上移", 408), ("下移", 409), ("移除", 407)]
                .into_iter()
                .enumerate()
            {
                self.button(name, id, action, base + 50 + i as i32 * 46, 112);
            }
            self.refresh_providers(0);
            self.divider(x, base + 198, total);
            let end = x + total;
            for (name, value, id, unit, left, input) in [
                (
                    "刷新间隔",
                    c.weather.refresh_minutes.to_string(),
                    414,
                    if i18n::english() { "min" } else { "分钟" },
                    x,
                    x + 132,
                ),
                (
                    "请求超时",
                    c.weather.timeout_seconds.to_string(),
                    415,
                    "秒",
                    end - 246,
                    end - 124,
                ),
            ] {
                self.label(name, left, base + 230, input - left - 6, 24);
                self.control(
                    "EDIT",
                    &value,
                    id,
                    WS_TABSTOP | ES_CENTER as u32 | ES_AUTOHSCROLL as u32,
                    input,
                    base + 224,
                    72,
                    30,
                );
                self.caption(unit, input + 82, base + 230, 42, 24);
            }
            self.button("配置服务密钥", CREDENTIALS, x, base + 276, 208);
            self.combo(&["和风天气", "OpenWeather"], 0, 410, x, base + 340, 160);
            self.control(
                "EDIT",
                "",
                411,
                WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_PASSWORD as u32,
                x + 176,
                base + 340,
                total - 344,
                30,
            );
            SendMessageW(
                self.field(411),
                EM_SETCUEBANNER,
                0,
                wide("API Key").as_ptr() as isize,
            );
            self.button("保存", 412, x + total - 152, base + 338, 68);
            self.button("删除", 413, x + total - 68, base + 338, 68);
            self.control(
                "STATIC",
                "和风 API Host",
                HOST_LABEL,
                SS_LEFT as u32,
                x,
                base + 392,
                160,
                24,
            );
            self.control(
                "EDIT",
                &c.weather.qweather_host,
                416,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x + 176,
                base + 387,
                total - 176,
                30,
            );
            SendMessageW(
                self.field(416),
                EM_SETCUEBANNER,
                0,
                wide(tr("仅使用和风天气时填写")).as_ptr() as isize,
            );
            self.show_weather_credentials(false);
        }
    }
    pub(super) fn available_providers(&self) -> impl Iterator<Item = Provider> + '_ {
        Provider::ALL
            .into_iter()
            .filter(|p| !self.draft.weather.providers.contains(p))
    }

    pub(super) unsafe fn refresh_providers(&self, next: usize) {
        unsafe {
            let list = self.field(404);
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for p in &self.draft.weather.providers {
                SendMessageW(list, LB_ADDSTRING, 0, wide(tr(p.label())).as_ptr() as isize);
            }
            let last = self.draft.weather.providers.len().saturating_sub(1);
            SendMessageW(list, LB_SETCURSEL, next.min(last), 0);
            let combo = self.field(405);
            let previous = window_text(combo);
            SendMessageW(combo, CB_RESETCONTENT, 0, 0);
            let mut selected = 0;
            for (i, p) in self.available_providers().enumerate() {
                if previous == tr(p.label()) {
                    selected = i;
                }
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    0,
                    wide(tr(p.label())).as_ptr() as isize,
                );
            }
            let available = SendMessageW(combo, CB_GETCOUNT, 0, 0) > 0;
            if !available {
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    0,
                    wide(tr("已添加全部来源")).as_ptr() as isize,
                );
            }
            SendMessageW(combo, CB_SETCURSEL, selected, 0);
            EnableWindow(combo, available as i32);
            EnableWindow(self.field(406), available as i32);
            self.update_provider_actions();
        }
    }

    pub(super) unsafe fn update_provider_actions(&self) {
        unsafe {
            let row = SendMessageW(self.field(404), LB_GETCURSEL, 0, 0);
            let count = self.draft.weather.providers.len() as isize;
            EnableWindow(
                self.field(407),
                (row >= 0 && (count > 1 || !self.checked(400))) as i32,
            );
            EnableWindow(self.field(408), (row > 0) as i32);
            EnableWindow(self.field(409), (row >= 0 && row + 1 < count) as i32);
        }
    }

    pub(super) unsafe fn toggle_weather_credentials(&self, show: bool) {
        unsafe {
            self.show_weather_credentials(show);
            page::finish(self.page_host);
            if show {
                SendMessageW(self.page_host, WM_VSCROLL, SB_BOTTOM as usize, 0);
            }
        }
    }

    pub(super) unsafe fn show_weather_credentials(&self, show: bool) {
        unsafe {
            for id in [410, 411, 412, 413] {
                ShowWindow(self.field(id), if show { SW_SHOWNA } else { SW_HIDE });
            }
            let qweather = show && self.selected(410) == 0;
            for id in [416, HOST_LABEL] {
                ShowWindow(self.field(id), if qweather { SW_SHOWNA } else { SW_HIDE });
            }
            InvalidateRect(self.page_host, null(), 0);
            set_text(
                self.field(CREDENTIALS),
                if show {
                    "收起服务密钥"
                } else {
                    "配置服务密钥"
                },
            );
        }
    }

    pub(super) unsafe fn section(&mut self, text: &str, x: i32, y: i32, width: i32) {
        unsafe {
            let hwnd = if interface::code() {
                let label = self.label(&format!("// {}", tr(text)), x, y, width, 26);
                SetPropW(label, wide("LiteTray.Comment").as_ptr(), 1usize as HANDLE);
                label
            } else {
                self.label(text, x, y, width, 26)
            };
            widgets::heading(hwnd, self.dpi);
        }
    }
    pub(super) unsafe fn caption(&mut self, text: &str, x: i32, y: i32, width: i32, height: i32) {
        unsafe {
            let hwnd = self.label(text, x, y, width, height);
            SetPropW(hwnd, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
        }
    }
    pub(super) unsafe fn divider(&mut self, x: i32, y: i32, width: i32) {
        unsafe {
            let hwnd = self.label("", x, y, width, 1);
            widgets::divider(hwnd);
        }
    }
    unsafe fn clock_sample(&mut self, c: &Config, x: i32, width: i32) {
        unsafe {
            let hwnd = self.control(
                "STATIC",
                "时钟预览",
                widgets::PREVIEW,
                SS_NOTIFY as u32,
                x,
                86,
                width,
                100,
            );
            widgets::preview(hwnd, &c.clock, self.dark(), self.dpi);
        }
    }
    unsafe fn preset_choices(&mut self, x: i32, width: i32) {
        unsafe {
            let column = (width + 12) / PRESETS.len() as i32;
            for (index, (name, ..)) in PRESETS.iter().enumerate() {
                self.control(
                    "BUTTON",
                    name,
                    PRESET + index as u16,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    x + index as i32 * column,
                    200,
                    column - 12,
                    88,
                );
            }
            self.sync_preset_choices();
        }
    }
    /// A kept page outlives edits to its own templates; mark the preset
    /// those templates now match.
    pub(super) unsafe fn sync_preset_choices(&self) {
        unsafe {
            let selected = wide("LiteTray.Selected");
            for (index, (_, top, bottom)) in PRESETS.iter().enumerate() {
                let hwnd = self.field(PRESET + index as u16);
                let clock = &self.draft.clock;
                let matches = clock.top_line == *top
                    && clock.bottom_line == *bottom
                    && (!bottom.contains("%date%") || clock.date_format == preset_date(index));
                if matches == GetPropW(hwnd, selected.as_ptr()).is_null() {
                    if matches {
                        SetPropW(hwnd, selected.as_ptr(), 1usize as HANDLE);
                    } else {
                        RemovePropW(hwnd, selected.as_ptr());
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
    }
    /// Brings a kept page back in line with settings other pages edit.
    pub(super) unsafe fn refresh_kept_page(&self) {
        unsafe {
            match self.page {
                1 | 7 | 10 => {
                    widgets::update_preview(self.field(widgets::PREVIEW), &self.draft.clock);
                    if self.page == 1 {
                        self.sync_preset_choices();
                        self.update_clock_samples();
                        self.refresh_field_combo(TOP_TOKEN, LINE_FIELDS);
                        self.refresh_field_combo(BOTTOM_TOKEN, LINE_FIELDS);
                    } else if self.page == 7 {
                        self.refresh_field_combo(TOOLTIP_TOKEN, TOOLTIP_FIELDS);
                        self.update_tooltip_sample();
                    }
                    self.update_weather_sample();
                }
                proxy_settings::PAGE => self.sync_proxy_controls(),
                appearance_settings::PAGE => self.update_interface_controls(),
                6 | 8 | 9 => agenda::resume(self.field(agenda::ID)),
                // The calendar follows `update_views`, as its flyout does.
                _ => {}
            }
        }
    }
    unsafe fn font_picker(
        &mut self,
        value: Option<&str>,
        id: u16,
        x: i32,
        y: i32,
        width: i32,
        inherit: bool,
    ) {
        unsafe {
            self.font_combo(
                inherit.then_some("沿用公共字体"),
                value.filter(|value| !value.is_empty()),
                id,
                x,
                y,
                width,
            );
            SendMessageW(
                self.field(id),
                CB_SETDROPPEDWIDTH,
                self.scale(width.max(320)) as usize,
                0,
            );
            SendMessageW(self.field(id), CB_SETMINVISIBLE, 10, 0);
        }
    }
    unsafe fn size_picker(
        &mut self,
        value: Option<u32>,
        id: u16,
        x: i32,
        y: i32,
        width: i32,
        inherit: bool,
    ) {
        unsafe {
            let mut sizes = (8..=32).map(|size| size.to_string()).collect::<Vec<_>>();
            if inherit {
                sizes.insert(0, "沿用".into());
            }
            let index = value
                .and_then(|value| sizes.iter().position(|s| s == &value.to_string()))
                .unwrap_or(0);
            self.combo(
                &sizes.iter().map(String::as_str).collect::<Vec<_>>(),
                index,
                id,
                x,
                y,
                width,
            );
        }
    }
    pub(super) unsafe fn clock_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, w) = content_column(width, 820);
            let half = (w - 24) / 2;
            let right = x + w - half;
            self.clock_sample(c, x, w);
            self.preset_choices(x, w);
            let fields = field_dropdown_items(LINE_FIELDS, c);
            let field_refs = fields.iter().map(String::as_str).collect::<Vec<_>>();
            for (label, value, id, insert, y) in [
                ("第一行", &c.clock.top_line, 201, TOP_TOKEN, 308),
                ("第二行", &c.clock.bottom_line, 202, BOTTOM_TOKEN, 354),
            ] {
                self.label(label, x, y + 6, 84, 22);
                self.control(
                    "EDIT",
                    value,
                    id,
                    WS_TABSTOP | ES_AUTOHSCROLL as u32,
                    x + 92,
                    y + 2,
                    w - 254,
                    30,
                );
                self.combo(&field_refs, 0, insert, x + w - 148, y, 148);
                SendMessageW(
                    self.field(insert),
                    CB_SETDROPPEDWIDTH,
                    self.scale(380) as usize,
                    0,
                );
                SendMessageW(self.field(insert), CB_SETMINVISIBLE, 14, 0);
            }
            for (id, value, left) in [
                (214, c.clock.date_format.clone(), x),
                (215, clock::effective_time_pattern(&c.clock), right),
            ] {
                self.control(
                    "STATIC",
                    "",
                    id + 2,
                    SS_LEFT as u32 | SS_ENDELLIPSIS,
                    left,
                    400,
                    half,
                    22,
                );
                let edit = self.control(
                    "EDIT",
                    &value,
                    id,
                    WS_TABSTOP | ES_AUTOHSCROLL as u32,
                    left,
                    426,
                    half,
                    30,
                );
                SendMessageW(edit, EM_SETLIMITTEXT, 128, 0);
            }
            self.button("格式帮助", FORMAT_HELP, x, 464, 136);
            self.button("设置天气格式", OPEN_WEATHER_FORMAT, x + w - 148, 464, 148);
            let hint = self.control(
                "STATIC",
                "%time% 时间 · %date% 日期 · %weekday% 星期 · %lunar% 农历 · %weather% 天气",
                TEMPLATE_HINT,
                SS_LEFT as u32 | SS_ENDELLIPSIS,
                x + 140,
                470,
                w - 300,
                22,
            );
            SetPropW(hint, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
            widgets::caption_font(hint, self.dpi);
            for (id, y) in [(218, 500), (219, 522)] {
                let hint = self.control(
                    "STATIC",
                    "",
                    id,
                    SS_LEFT as u32 | SS_ENDELLIPSIS,
                    x,
                    y,
                    w,
                    22,
                );
                SetPropW(hint, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
                widgets::caption_font(hint, self.dpi);
            }
            self.flow_divider(CLOCK_LAYOUT, x, 552, w);
            self.label("小型任务栏布局", x, 570, half - 184, 24);
            self.combo(
                &["单行（默认）", "强制双行"],
                usize::from(c.clock.compact_two_lines),
                COMPACT_LAYOUT,
                x + half - 180,
                564,
                180,
            );
            self.label("时钟宽度", right, 570, half - 184, 24);
            let width = if c.clock.width == 0 {
                String::new()
            } else {
                c.clock.width.to_string()
            };
            let input = self.control(
                "EDIT",
                &width,
                207,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x + w - 100,
                566,
                100,
                30,
            );
            SendMessageW(
                input,
                EM_SETCUEBANNER,
                0,
                wide(tr("自动宽度")).as_ptr() as isize,
            );
            if !self.classic_mode {
                self.button("预览原生时钟", 209, x, 610, 186);
            }
            self.button("恢复系统时钟", 213, x + w - 392, 610, 188);
            self.button("启用任务栏时钟", 212, x + w - 190, 610, 190);
            self.show_format_help(false);
        }
    }
    unsafe fn refresh_field_combo(&self, id: u16, fields: &[(&str, &str)]) {
        unsafe {
            let combo = self.field(id);
            if combo.is_null() || SendMessageW(combo, CB_GETDROPPEDSTATE, 0, 0) != 0 {
                return;
            }
            let items = field_dropdown_items(fields, &self.draft);
            SendMessageW(combo, CB_RESETCONTENT, 0, 0);
            for item in &items {
                SendMessageW(combo, CB_ADDSTRING, 0, wide(item).as_ptr() as isize);
            }
            SendMessageW(combo, CB_SETCURSEL, 0, 0);
        }
    }
    pub(super) unsafe fn insert_clock_field(&self, id: u16) {
        unsafe {
            let (fields, edit_id) = match id {
                TOP_TOKEN => (LINE_FIELDS, 201),
                BOTTOM_TOKEN => (LINE_FIELDS, 202),
                TOOLTIP_TOKEN => (TOOLTIP_FIELDS, 804),
                _ => return,
            };
            if let Some((_, token)) = self
                .selected(id)
                .checked_sub(1)
                .and_then(|i| fields.get(i))
            {
                let edit = self.field(edit_id);
                SendMessageW(edit, EM_REPLACESEL, 1, wide(token).as_ptr() as isize);
                SendMessageW(self.field(id), CB_SETCURSEL, 0, 0);
                SetFocus(edit);
            }
        }
    }

    pub(super) unsafe fn format_help_visible(&self) -> bool {
        unsafe { GetWindowLongW(self.field(TEMPLATE_HINT), GWL_STYLE) as u32 & WS_VISIBLE != 0 }
    }
    pub(super) unsafe fn show_format_help(&self, show: bool) {
        unsafe {
            ShowWindow(
                self.field(TEMPLATE_HINT),
                if show { SW_SHOWNA } else { SW_HIDE },
            );
            set_text(
                self.field(FORMAT_HELP),
                if show { "收起帮助" } else { "格式帮助" },
            );
            self.update_clock_samples();
        }
    }
    pub(super) unsafe fn update_clock_samples(&self) {
        unsafe {
            if self.page != 1 {
                return;
            }
            let mut c = self.draft.clock.clone();
            c.date_format = self.text(214);
            c.time_format = self.text(215);
            c.show_seconds = false;
            let mut last = FORMAT_HELP;
            let mut changed = false;
            for (date, id, pattern, label, token, help) in [
                (
                    true,
                    216,
                    &c.date_format,
                    "日期格式",
                    "%date%",
                    "yyyy / yy 年 · MM 或 mm 月 · dd 日 · ddd / dddd 星期；例如 yyyymmdd",
                ),
                (
                    false,
                    217,
                    &c.time_format,
                    "时间格式",
                    "%time%",
                    "HH 24小时 · hh 12小时 · mm 分 · ss 秒 · tt 上午/下午；例如 HH:mm:ss",
                ),
            ] {
                match clock::validate_pattern(pattern, date) {
                    Ok(()) => {
                        set_text(
                            self.field(id),
                            &format!(
                                "{} · {}",
                                tr(label),
                                clock::format(token, &c, Local::now(), "")
                            ),
                        );
                        set_text(
                            self.field(id + 2),
                            if self.format_help_visible() { help } else { "" },
                        );
                    }
                    Err(error) => {
                        set_text(
                            self.field(id),
                            &format!("{} · {}", tr(label), tr("请检查格式")),
                        );
                        set_text(self.field(id + 2), &error);
                    }
                }
                let hint = self.field(id + 2);
                let has_text = GetWindowTextLengthW(hint) > 0;
                if has_text {
                    last = id + 2;
                }
                if has_text != (GetWindowLongW(hint, GWL_STYLE) as u32 & WS_VISIBLE != 0) {
                    ShowWindow(hint, if has_text { SW_SHOWNA } else { SW_HIDE });
                    changed = true;
                }
            }
            if changed {
                self.flow_after(CLOCK_LAYOUT, last, if last == FORMAT_HELP { 14 } else { 8 });
                page::finish(self.page_host);
            }
        }
    }
    pub(super) unsafe fn weather_format_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, w) = content_column(width, 820);
            let half = (w - 24) / 2;
            self.clock_sample(c, x, w);
            self.label("天气预设", x, 228, half, 24);
            let mut presets = vec!["自定义"];
            presets.extend(clock::weather_format::PRESETS.iter().map(|(name, _)| *name));
            self.combo(&presets, 0, WEATHER_PRESET, x + w - half, 222, half);
            self.label("数值精度", x, 278, half, 24);
            self.combo(
                &["保留各属性精度", "整数", "1 位小数", "2 位小数"],
                0,
                WEATHER_PRECISION,
                x + w - half,
                272,
                half,
            );
            self.divider(x, 334, w);
            self.section("天气内容模板", x, 368, half);
            let mut fields = vec![tr("插入天气属性").to_string()];
            fields.extend(
                clock::weather_format::FIELDS
                    .iter()
                    .map(|(token, label, _)| format!("{}  %{token}%", tr(label))),
            );
            self.combo(
                &fields.iter().map(String::as_str).collect::<Vec<_>>(),
                0,
                WEATHER_FIELD,
                x + w - half,
                362,
                half,
            );
            SendMessageW(
                self.field(WEATHER_FIELD),
                CB_SETDROPPEDWIDTH,
                self.scale(470) as usize,
                0,
            );
            SendMessageW(self.field(WEATHER_FIELD), CB_SETMINVISIBLE, 12, 0);
            self.control(
                "EDIT",
                &c.clock.weather_format,
                WEATHER_FORMAT,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x,
                414,
                w,
                32,
            );
            SendMessageW(self.field(WEATHER_FORMAT), EM_SETLIMITTEXT, 1024, 0);
            let sample = self.control(
                "STATIC",
                "",
                WEATHER_SAMPLE,
                SS_LEFT as u32 | SS_ENDELLIPSIS,
                x,
                464,
                w,
                26,
            );
            SetPropW(sample, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
            self.update_weather_sample();
        }
    }
    pub(super) unsafe fn update_weather_sample(&self) {
        if self.page != 10 {
            return;
        }
        unsafe {
            let template = self.text(WEATHER_FORMAT);
            let summary = match clock::weather_format::validate(&template) {
                Ok(()) => {
                    let now = Local::now();
                    format!(
                        "{} · {}",
                        tr("示例"),
                        clock::weather_format::format(
                            &template,
                            Some(&clock::weather_format::sample(now)),
                            now
                        )
                    )
                }
                Err(error) => error,
            };
            set_text(self.field(WEATHER_SAMPLE), &summary);
            let preset = clock::weather_format::PRESETS
                .iter()
                .position(|(_, value)| *value == template)
                .map_or(0, |index| index + 1);
            SendMessageW(self.field(WEATHER_PRESET), CB_SETCURSEL, preset, 0);
        }
    }
    pub(super) unsafe fn choose_weather_format(&mut self, id: u16) {
        unsafe {
            let index = self.selected(id);
            match id {
                WEATHER_PRESET => {
                    if let Some((_, template)) = index
                        .checked_sub(1)
                        .and_then(|i| clock::weather_format::PRESETS.get(i))
                    {
                        set_text(self.field(WEATHER_FORMAT), template);
                    }
                }
                WEATHER_FIELD => {
                    if let Some((token, _, numeric)) = index
                        .checked_sub(1)
                        .and_then(|i| clock::weather_format::FIELDS.get(i))
                    {
                        let precision = self.selected(WEATHER_PRECISION);
                        let token = if *numeric && precision > 0 {
                            format!("%{token}:{}%", precision - 1)
                        } else {
                            format!("%{token}%")
                        };
                        SendMessageW(
                            self.field(WEATHER_FORMAT),
                            EM_REPLACESEL,
                            1,
                            wide(&token).as_ptr() as isize,
                        );
                        SetFocus(self.field(WEATHER_FORMAT));
                    }
                    SendMessageW(self.field(WEATHER_FIELD), CB_SETCURSEL, 0, 0);
                }
                WEATHER_PRECISION if index > 0 => {
                    let template = clock::weather_format::with_precision(
                        &self.text(WEATHER_FORMAT),
                        index - 1,
                    );
                    set_text(self.field(WEATHER_FORMAT), &template);
                }
                _ => {}
            }
            if self.collect_page().is_ok() {
                widgets::update_preview(self.field(widgets::PREVIEW), &self.draft.clock);
                self.update_weather_sample();
            }
        }
    }
    pub(super) unsafe fn style_settings(&mut self, c: &Config, width: i32) {
        #[cfg(test)]
        let _timing = navigation_timing::scope(navigation_timing::Phase::StyleControls);
        unsafe {
            use litetray_adapter_protocol::clock::Alignment;
            let align = |a| match a {
                Alignment::Native => 0,
                Alignment::Left => 1,
                Alignment::Center => 2,
                Alignment::Right => 3,
            };
            let (x, w) = content_column(width, 820);
            self.clock_sample(c, x, w);
            let half = (w - 24) / 2;
            let right = x + w - half;
            let family_width = w - 384;
            for (label, left, span) in [
                ("公共字体", x, family_width),
                ("字号", x + family_width + 16, 128),
                ("对齐", x + w - 224, 224),
            ] {
                self.caption(label, left, 208, span, 22);
            }
            self.font_picker(Some(&c.clock.font_family), 205, x, 236, family_width, false);
            self.size_picker(
                Some(c.clock.font_size),
                206,
                x + family_width + 16,
                236,
                128,
                false,
            );
            self.combo(
                &["保留原样", "左对齐", "居中", "右对齐"],
                align(c.clock.alignment),
                803,
                x + w - 224,
                236,
                224,
            );
            self.divider(x, 292, w);
            for (title, line, value, color_id, font_id, left) in [
                (
                    "第一行",
                    &c.clock.top_style,
                    &c.clock.top_color,
                    801,
                    806,
                    x,
                ),
                (
                    "第二行",
                    &c.clock.bottom_style,
                    &c.clock.bottom_color,
                    802,
                    809,
                    right,
                ),
            ] {
                self.section(title, left, 312, half);
                self.font_picker(
                    line.font_family.as_deref(),
                    font_id,
                    left,
                    348,
                    half - 116,
                    true,
                );
                self.size_picker(
                    line.font_size,
                    font_id + 1,
                    left + half - 104,
                    348,
                    104,
                    true,
                );
                self.combo(
                    &["沿用公共对齐", "保留原样", "左对齐", "居中", "右对齐"],
                    line.alignment.map(|a| align(a) + 1).unwrap_or(0),
                    font_id + 2,
                    left,
                    396,
                    half - 222,
                );
                let edit = self.control(
                    "EDIT",
                    value,
                    color_id,
                    WS_TABSTOP | ES_AUTOHSCROLL as u32,
                    left + half - 210,
                    398,
                    124,
                    30,
                );
                SendMessageW(
                    edit,
                    EM_SETCUEBANNER,
                    0,
                    wide(tr("系统默认色")).as_ptr() as isize,
                );
                self.button(
                    "选色",
                    if color_id == 801 { 812 } else { 813 },
                    left + half - 76,
                    396,
                    76,
                );
            }
            self.divider(x, 452, w);
            self.section("悬停提示", x, 472, 160);
            self.caption(
                if self.classic_mode {
                    "留空显示时钟内容，支持变量和换行"
                } else {
                    "留空隐藏，支持变量和换行"
                },
                x + 164,
                476,
                w - 324,
                24,
            );
            let tooltip_fields = field_dropdown_items(TOOLTIP_FIELDS, c);
            let tooltip_refs = tooltip_fields.iter().map(String::as_str).collect::<Vec<_>>();
            self.combo(&tooltip_refs, 0, TOOLTIP_TOKEN, x + w - 148, 468, 148);
            SendMessageW(
                self.field(TOOLTIP_TOKEN),
                CB_SETDROPPEDWIDTH,
                self.scale(380) as usize,
                0,
            );
            SendMessageW(self.field(TOOLTIP_TOKEN), CB_SETMINVISIBLE, 14, 0);
            let tip = self.control(
                "EDIT",
                &c.clock.tooltip_line.replace('\n', "\r\n"),
                804,
                WS_TABSTOP | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32,
                x,
                508,
                w,
                60,
            );
            SendMessageW(tip, EM_SETLIMITTEXT, 1024, 0);
            let sample = self.control(
                "STATIC",
                "",
                TOOLTIP_SAMPLE,
                SS_LEFT as u32 | SS_ENDELLIPSIS,
                x,
                572,
                w,
                22,
            );
            SetPropW(sample, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
            widgets::caption_font(sample, self.dpi);
            self.update_tooltip_sample();
            if !self.classic_mode {
                self.button("预览原生时钟", 209, x, 602, 186);
            }
            self.button("重置样式", 805, x + w - 140, 602, 140);
        }
    }
    pub(super) unsafe fn update_tooltip_sample(&self) {
        unsafe {
            if self.page != 7 {
                return;
            }
            let sample = self.field(TOOLTIP_SAMPLE);
            if sample.is_null() {
                return;
            }
            let template = self.text(804).replace("\r\n", "\n");
            let text = if template.is_empty() {
                tr(if self.classic_mode {
                    "预览：留空将显示时钟内容"
                } else {
                    "预览：留空时隐藏悬停提示"
                })
                .to_string()
            } else if let Err(error) = clock::validate_template(&template) {
                format!("{}：{}", tr("预览"), tr(&error))
            } else {
                let now = Local::now();
                let weather = clock::weather_format::sample(now);
                let rendered =
                    clock::format_with_weather(&template, &self.draft.clock, Some(&weather), now);
                format!("{}：{}", tr("预览"), rendered.replace('\n', " ↵ "))
            };
            set_text(sample, &text);
        }
    }
}
