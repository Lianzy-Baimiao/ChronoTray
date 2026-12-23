//! Calendar/weather view shared by the home page and taskbar flyout. Date
//! cells are real named buttons; arrow keys retain a single calendar tab stop.
use super::*;
use chrono::{Datelike, NaiveDate};
use design::{Theme, fill, rect, rounded, text};
const CLASS: &str = "LiteTray.Dashboard.2";
pub(super) const ID: u16 = 950;
const FIRST: u16 = 1000;
const PREV: u16 = 1100;
const NEXT: u16 = 1101;
const TODAY: u16 = 1102;
const ADD_EVENT: u16 = 1103;
pub(super) const FOCUS: u16 = 1104;
const MANAGE: u16 = 1106;
const EARLIER: u16 = 1107;
const LATER: u16 = 1108;
const WEATHER_SETTINGS: u16 = 1109;
const FIRST_ENTRY: u16 = 1150;
const SELECT_DAY: u32 = WM_APP + 80;
const WIDTH: i32 = popup::WIDTH;
#[cfg(test)]
const HEIGHT: i32 = popup::HEIGHT;
use config::PanelModule::*;
pub(super) use panel_layout::Layout;
struct View {
    sample_layout: Option<Layout>,
    home_bounds: RECT,
    calendar: calendar::Calendar,
    displayed: Option<calendar::Calendar>,
    today: NaiveDate,
    days: Vec<NaiveDate>,
    buttons: Vec<HWND>,
    weather: Option<weather::WeatherResult>,
    forecast: forecast::State,
    city: String,
    enabled: bool,
    busy: bool,
    feedback: Feedback,
    lunar: bool,
    history: history::Catalog,
    almanac: bool,
    almanac_hover: almanac_tip::Hover,
    seconds: bool,
    flyout: bool,
    detached: bool,
    dark: bool,
    factor: f64,
    fonts: [HFONT; 5],
    store: Option<Rc<RefCell<organizer::Store>>>,
    revision: u64,
    lunar_labels: Vec<String>,
    solar_terms: Vec<Option<String>>,
    festivals: Vec<Vec<&'static str>>,
    markers: Vec<bool>,
    entries: Vec<(u64, String, String)>,
    entry_count: usize,
    entry_offset: usize,
    editor: HWND,
    editing: bool,
    tips: Option<icons::Tips>,
    detail_tips: Option<icons::Tips>,
    holidays: Option<Rc<RefCell<holidays::Catalog>>>,
    holiday_revision: u64,
    holiday_days: Vec<Option<holidays::Day>>,
    holiday_status: String,
}
impl View {
    fn new(dark: bool, flyout: bool) -> Self {
        let today = Local::now().date_naive();
        Self {
            sample_layout: None,
            home_bounds: RECT::default(),
            calendar: calendar::Calendar::new(today),
            displayed: None,
            today,
            days: vec![],
            buttons: vec![],
            weather: None,
            forecast: Default::default(),
            city: String::new(),
            enabled: true,
            busy: false,
            feedback: Feedback::Idle,
            lunar: true,
            history: Default::default(),
            almanac: true,
            almanac_hover: Default::default(),
            seconds: true,
            flyout,
            detached: false,
            dark,
            factor: 1.,
            fonts: [null_mut(); 5],
            store: None,
            revision: u64::MAX,
            lunar_labels: vec![],
            solar_terms: vec![],
            festivals: vec![],
            markers: vec![],
            entries: vec![],
            entry_count: 0,
            entry_offset: 0,
            editor: null_mut(),
            editing: false,
            tips: None,
            detail_tips: None,
            holidays: None,
            holiday_revision: u64::MAX,
            holiday_days: vec![],
            holiday_status: String::new(),
        }
    }
    fn refresh_dates(&mut self) {
        self.days = self.calendar.grid();
        self.festivals = self
            .days
            .iter()
            .map(|date| festivals::on_date(*date))
            .collect();
        self.solar_terms = self
            .days
            .iter()
            .map(|date| solar_terms::on_date(*date))
            .collect();
        self.lunar_labels = self
            .days
            .iter()
            .map(|date| {
                lunar::for_date(*date)
                    .map(|day| day.short)
                    .unwrap_or_default()
            })
            .collect();
    }
    unsafe fn scaled_fonts(factor: f64) -> [HFONT; 5] {
        let face = design::font_face();
        [(14, 400), (12, 400), (19, 600), (44, 400), (15, 600)].map(|(size, weight)| unsafe {
            make_font((f64::from(size) * factor).round() as i32, weight, &face)
        })
    }
    fn geometry(&self) -> Layout {
        if let Some(layout) = self.sample_layout {
            layout
        } else if self.flyout {
            Layout::current()
        } else {
            Layout::home().fit_home(self.home_bounds)
        }
    }
}
/// A read-only view bound to the preview button. Unlike a popup it has no
/// editor, tooltips, weather requests, focus changes or per-day windows.
pub(super) struct Preview {
    view: View,
    last_tick: i64,
    history_revision: u64,
}
impl Preview {
    pub fn new(app: &App) -> Self {
        let mut view = View::new(app.dark(), true);
        view.store = Some(app.organizer.clone());
        view.history = app.history.clone();
        view.holidays = Some(app.holidays.clone());
        Self {
            view,
            last_tick: 0,
            history_revision: 0,
        }
    }

    pub fn sync(&mut self, app: &App) -> bool {
        let v = &mut self.view;
        let c = &app.draft;
        let now = Local::now();
        let today = now.date_naive();
        let new_day = v.today != today || v.days.is_empty();
        if new_day {
            v.calendar = calendar::Calendar::new(today);
            v.today = today;
            v.refresh_dates();
        }
        let plans = new_day || v.revision != app.organizer.borrow().revision;
        if plans {
            refresh_agenda(v);
        }
        let holidays = app.holidays.borrow();
        let dates = new_day || v.holiday_revision != holidays.revision;
        if dates {
            v.holiday_days = v.days.iter().map(|d| holidays.day(*d).cloned()).collect();
            v.holiday_revision = holidays.revision;
        }
        let weather = app.weather_for(c);
        let changed = v.weather.as_ref() != weather
            || v.busy != app.weather_busy
            || v.enabled != c.weather.enabled
            || v.city != c.weather.city
            || v.lunar != c.clock.show_lunar
            || v.seconds != clock::needs_second_ticks(&c.clock);
        if changed {
            v.enabled = c.weather.enabled;
            v.busy = app.weather_busy;
            v.city.clone_from(&c.weather.city);
            v.weather = weather.cloned();
            v.lunar = c.clock.show_lunar;
            v.seconds = clock::needs_second_ticks(&c.clock);
        }
        let hourly = v.forecast.sync(
            v.weather.as_ref().and_then(|r| r.weather.as_ref()),
            Utc::now(),
        );
        let tick = now.timestamp() / if v.seconds { 1 } else { 60 };
        let clock_changed = self.last_tick != tick;
        self.last_tick = tick;
        let history = v.history.borrow().revision;
        let history_changed = history != self.history_revision;
        self.history_revision = history;
        changed || hourly || plans || dates || clock_changed || history_changed
    }

    pub unsafe fn paint(&mut self, dc: HDC, bounds: RECT, layout: Layout) {
        unsafe {
            let v = &mut self.view;
            v.sample_layout = Some(layout);
            let client = rect(0, 0, bounds.right - bounds.left, bounds.bottom - bounds.top);
            let scale = layout.scale(client);
            if v.fonts[0].is_null() || (v.factor - scale).abs() > f64::EPSILON {
                for font in v.fonts {
                    if !font.is_null() {
                        DeleteObject(font);
                    }
                }
                v.factor = scale;
                v.fonts = View::scaled_fonts(scale);
            }
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            OffsetViewportOrgEx(dc, bounds.left, bounds.top, null_mut());
            IntersectClipRect(dc, 0, 0, client.right, client.bottom);
            render(dc, client, v);
            for button in button_specs(v).into_iter().filter(|b| b.visible) {
                draw_button(
                    v,
                    &DRAWITEMSTRUCT {
                        CtlType: ODT_BUTTON,
                        CtlID: button.id.into(),
                        hDC: dc,
                        rcItem: button.rect,
                        ..std::mem::zeroed()
                    },
                );
            }
            RestoreDC(dc, saved);
        }
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
        }
    }
}
pub(super) unsafe fn create(parent: HWND, bounds: RECT, dark: bool, flyout: bool) -> HWND {
    unsafe {
        let class = wide(CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide(tr("日历与天气")).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_TABSTOP,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            parent,
            ID as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            return hwnd;
        }
        let view = View::new(dark, flyout);
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            Box::into_raw(Box::new(RefCell::new(view))) as isize,
        );
        layout(hwnd);
        hwnd
    }
}
pub(super) unsafe fn bind_store(hwnd: HWND, store: Rc<RefCell<organizer::Store>>) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut v) = cell.try_borrow_mut()
        {
            v.store = Some(store);
        }
        layout(hwnd);
    }
}
pub(super) unsafe fn bind_history(hwnd: HWND, catalog: history::Catalog) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            view.history = catalog;
        }
    }
}
pub(super) unsafe fn refresh_history(hwnd: HWND) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
            && let Some(area) = view.geometry().cell(History)
        {
            update_detail_tips(hwnd, &mut view);
            invalidate_part(hwnd, view.factor, area);
        }
    }
}
pub(super) unsafe fn bind_holidays(hwnd: HWND, catalog: Rc<RefCell<holidays::Catalog>>) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            view.holidays = Some(catalog);
            view.holiday_revision = u64::MAX;
        }
        layout(hwnd);
    }
}
pub(super) unsafe fn set_detached(hwnd: HWND, detached: bool) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut v) = cell.try_borrow_mut()
        {
            v.detached = detached;
        }
        layout(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}
pub(super) unsafe fn refresh_theme(hwnd: HWND, dark: bool) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut v) = cell.try_borrow_mut()
        {
            v.dark = dark;
            v.factor = 0.;
            refresh_agenda(&mut v);
        }
        quick_agenda::invalidate_resources(panel::card(hwnd, quick_agenda::ID));
        layout(hwnd);
        RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}
fn refresh_agenda(v: &mut View) {
    let Some(store) = &v.store else {
        return;
    };
    let store = store.borrow();
    v.revision = store.revision;
    v.markers = v
        .days
        .iter()
        .map(|date| store.data.entries.iter().any(|e| e.occurs_on(*date)))
        .collect();
    let mut entries = store
        .data
        .entries
        .iter()
        .filter(|e| e.occurs_on(v.calendar.selected))
        .collect::<Vec<_>>();
    entries.sort_by_key(|e| (e.time, e.id));
    v.entry_count = entries.len();
    v.entry_offset = v.entry_offset.min(entries.len().saturating_sub(1) / 3 * 3);
    v.entries = entries
        .iter()
        .skip(v.entry_offset)
        .take(3)
        .map(|e| {
            (
                e.id,
                e.title.clone(),
                format!(
                    "{} · {}",
                    e.time
                        .map(|time| time.format("%H:%M").to_string())
                        .unwrap_or_else(|| tr("全天").into()),
                    tr(e.kind.label())
                ),
            )
        })
        .collect();
}
pub(super) unsafe fn editing(hwnd: HWND) -> bool {
    unsafe {
        (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>)
            .as_ref()
            .and_then(|v| v.try_borrow().ok())
            .is_some_and(|v| v.editing)
    }
}
pub(super) unsafe fn focus_content(hwnd: HWND) {
    unsafe {
        let editor = panel::card(hwnd, quick_agenda::ID);
        SetFocus(if editing(hwnd) {
            GetDlgItem(editor, 4610)
        } else if GetWindowLongW(GetDlgItem(hwnd, TODAY as i32), GWL_STYLE) as u32 & WS_VISIBLE != 0
        {
            GetDlgItem(hwnd, TODAY as i32)
        } else {
            GetDlgItem(hwnd, 40)
        });
    }
}
pub(super) unsafe fn dismiss_editor(hwnd: HWND) -> bool {
    unsafe {
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return false;
        };
        let Ok(v) = cell.try_borrow() else {
            return false;
        };
        v.editing && quick_agenda::dismiss(v.editor)
    }
}
unsafe fn edit(hwnd: HWND, id: Option<u64>) {
    unsafe {
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return;
        };
        let Ok(mut v) = cell.try_borrow_mut() else {
            return;
        };
        let Some(store) = v.store.clone() else {
            return;
        };
        let entry = if let Some(id) = id {
            store
                .borrow()
                .data
                .entries
                .iter()
                .find(|e| e.id == id)
                .cloned()
        } else {
            Some(organizer::Entry::new(
                organizer::Kind::Event,
                v.calendar.selected,
            ))
        };
        let Some(entry) = entry else {
            return;
        };
        if v.editor.is_null() {
            v.editor = quick_agenda::create(hwnd, store, v.dark);
        }
        let editor = v.editor;
        if !quick_agenda::prepare(editor, entry) {
            return;
        }
        v.editing = true;
        v.almanac_hover.hide();
        drop(v);
        layout(hwnd);
        panel::show_card(editor);
        InvalidateRect(hwnd, null(), 0);
        if IsWindowVisible(editor) != 0 {
            focus_content(hwnd);
            panel::present(GetAncestor(editor, GA_ROOT));
        }
    }
}
pub(super) unsafe fn selection(hwnd: HWND) -> Option<calendar::Calendar> {
    unsafe {
        (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>)
            .as_ref()?
            .try_borrow()
            .ok()
            .map(|v| v.calendar)
    }
}
#[cfg(test)]
unsafe fn restore_selection(hwnd: HWND, calendar: calendar::Calendar) {
    unsafe {
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return;
        };
        if let Ok(mut v) = cell.try_borrow_mut() {
            v.calendar = calendar;
        }
        layout(hwnd);
    }
}
#[cfg(test)]
pub(super) unsafe fn update(
    hwnd: HWND,
    config: &Config,
    weather: &Option<weather::WeatherResult>,
    busy: bool,
) {
    unsafe {
        update_with_calendar(
            hwnd,
            config,
            weather.as_ref(),
            busy,
            Feedback::Idle,
            config.clock.show_lunar,
            config.clock.show_almanac,
        )
    }
}

pub(super) unsafe fn update_with_calendar(
    hwnd: HWND,
    config: &Config,
    weather: Option<&weather::WeatherResult>,
    busy: bool,
    feedback: Feedback,
    lunar: bool,
    almanac: bool,
) {
    unsafe {
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return;
        };
        let Ok(mut view) = cell.try_borrow_mut() else {
            return;
        };
        let previous_feedback = view.feedback;
        view.feedback = feedback;
        let weather_changed = view.city != config.weather.city
            || view.enabled != config.weather.enabled
            || view.weather.as_ref() != weather
            || (view.busy != busy && weather.is_none_or(|r| r.weather.is_none()));
        let lunar_changed = view.lunar != lunar;
        let day_changed = view.today != Local::now().date_naive();
        view.city = config.weather.city.clone();
        view.enabled = config.weather.enabled;
        view.busy = busy;
        if weather_changed {
            view.weather = weather.cloned();
        }
        let hourly_changed = view
            .forecast
            .sync(weather.and_then(|r| r.weather.as_ref()), Utc::now());
        view.lunar = lunar;
        view.almanac = almanac;
        if !view.almanac {
            view.almanac_hover.hide();
        }
        view.seconds = clock::needs_second_ticks(&config.clock);
        let changed = view
            .store
            .as_ref()
            .is_some_and(|s| s.borrow().revision != view.revision);
        let holiday_changed = view
            .holidays
            .as_ref()
            .is_some_and(|h| h.borrow().revision != view.holiday_revision);
        let accessible = format!(
            "日历与天气。{}。{}",
            view.city,
            view.weather
                .as_ref()
                .map(|r| format!(
                    "{}。{}",
                    r.weather.as_ref().map(|w| w.summary()).unwrap_or_default(),
                    r.status()
                ))
                .unwrap_or_else(|| if view.enabled {
                    "天气暂无数据"
                } else {
                    "天气已关闭"
                }
                .into())
        );
        if window_text(hwnd) != accessible {
            set_text(hwnd, &accessible);
        }
        let factor = view.factor;
        let geo = view.geometry();
        if previous_feedback != feedback {
            let button = GetDlgItem(hwnd, REFRESH as i32);
            if !button.is_null() {
                if previous_feedback == Feedback::Idle || feedback == Feedback::Idle {
                    update_button_tips(hwnd, &mut view);
                }
                set_text(button, feedback.label());
                InvalidateRect(button, null(), 0);
                invalidate_part(hwnd, factor, refresh_bounds(geo));
            }
        }
        if geo.has(Weather) && (weather_changed || hourly_changed) {
            update_detail_tips(hwnd, &mut view);
        }
        let flyout = view.flyout;
        drop(view);
        if changed || day_changed || holiday_changed || weather_changed || hourly_changed {
            layout(hwnd);
        }
        invalidate_part(hwnd, factor, rect(20, 10, geo.drag_width(flyout) - 20, 55));
        let timer = GetDlgItem(hwnd, FOCUS as i32);
        if !timer.is_null() && IsWindowVisible(timer) != 0 {
            InvalidateRect(timer, null(), 0);
        }
        if geo.has(Weather) && (weather_changed || hourly_changed) {
            invalidate_part(hwnd, factor, geo.weather());
        }
        if lunar_changed {
            for id in FIRST..FIRST + 42 {
                InvalidateRect(GetDlgItem(hwnd, id as i32), null(), 0);
            }
            invalidate_part(hwnd, factor, geo.area(Lunar));
        }
    }
}
struct ButtonSpec {
    name: String,
    id: u16,
    rect: RECT,
    tab: bool,
    visible: bool,
}
fn button_specs(v: &View) -> Vec<ButtonSpec> {
    let s = |n: i32| (n as f64 * v.factor).round() as i32;
    let spec = |name: String, id, x, y, w, h, tab| ButtonSpec {
        name,
        id,
        rect: rect(s(x), s(y), s(w), s(h)),
        tab,
        visible: true,
    };
    let geo = v.geometry();
    let right = geo.width - WIDTH;
    let calendar = geo.area(Calendar);
    let calendar_end = calendar.left + 20 + geo.calendar_width();
    let month_y = calendar.top + 12;
    let agenda = geo.area(Agenda);
    let agenda_end = (agenda.right - 20).max(340);
    let agenda_y = geo.agenda_y();
    let mut buttons = vec![
        spec(
            "上个月".into(),
            PREV,
            calendar_end - 111,
            month_y,
            30,
            32,
            true,
        ),
        spec(
            "今天".into(),
            TODAY,
            calendar_end - 80,
            month_y,
            48,
            32,
            true,
        ),
        spec(
            "下个月".into(),
            NEXT,
            calendar_end - 30,
            month_y,
            30,
            32,
            true,
        ),
        spec(
            v.feedback.label().into(),
            REFRESH,
            right + 574,
            18,
            36,
            34,
            true,
        ),
        spec(
            if v.flyout { "设置" } else { "展开" }.into(),
            if v.flyout { 40 } else { CALENDAR },
            right + if v.flyout { 618 } else { 662 },
            18,
            36,
            34,
            true,
        ),
        spec(
            "新建事项".into(),
            ADD_EVENT,
            agenda_end - 82,
            agenda_y,
            32,
            30,
            true,
        ),
        spec(
            "完整日程管理".into(),
            MANAGE,
            agenda_end - 38,
            agenda_y,
            32,
            30,
            true,
        ),
        spec(
            tr("计时器").into(),
            FOCUS,
            right + if geo.has(Weather) { 458 } else { 502 },
            18,
            108,
            34,
            true,
        ),
    ];
    for (id, x, label, visible) in [
        (EARLIER, agenda_end - 154, "上一组日程", v.entry_offset > 0),
        (
            LATER,
            agenda_end - 122,
            "下一组日程",
            v.entry_offset + 3 < v.entry_count,
        ),
    ] {
        let mut button = spec(label.into(), id, x, agenda_y, 30, 30, true);
        button.visible = visible;
        buttons.push(button);
    }
    for button in &mut buttons {
        button.visible &= match button.id {
            FOCUS => v.flyout,
            PREV | TODAY | NEXT => geo.has(Calendar),
            EARLIER | LATER | ADD_EVENT | MANAGE => geo.has(Agenda),
            REFRESH => geo.has(Weather) && v.enabled,
            _ => true,
        };
    }
    if v.flyout {
        let mut detach = spec(
            "分离面板，可拖动并保持展开".into(),
            panel::DETACH,
            right + 662,
            18,
            36,
            34,
            true,
        );
        detach.visible = !v.detached;
        let mut close = spec(
            "关闭分离面板".into(),
            panel::CLOSE,
            right + 662,
            18,
            36,
            34,
            true,
        );
        close.visible = v.detached;
        buttons.push(detach);
        buttons.push(close);
    }
    let weather_visible =
        geo.has(Weather) && v.enabled && v.weather.as_ref().is_some_and(|r| r.weather.is_some());
    let weather = geo.weather();
    let mut setup = spec(
        "天气设置".into(),
        WEATHER_SETTINGS,
        (weather.left + weather.right) / 2 - 78,
        (weather.top + weather.bottom) / 2 + 24,
        156,
        34,
        true,
    );
    setup.visible = geo.has(Weather) && !weather_visible && !(v.enabled && v.busy);
    buttons.push(setup);
    let (forecast_x, forecast_y) = geo.forecast_origin();
    let tabs = weather_visible && v.forecast.has_tabs();
    for (id, label, x, width, visible) in [
        (forecast::HOURLY, "逐小时", 400, 90, tabs),
        (forecast::DAILY, "三日", 498, 90, tabs),
        (
            forecast::PREVIOUS,
            "前四小时",
            612,
            30,
            weather_visible && !v.forecast.daily() && v.forecast.page > 0,
        ),
        (
            forecast::NEXT,
            "后四小时",
            650,
            30,
            weather_visible
                && !v.forecast.daily()
                && (v.forecast.page + 1) * forecast::PER_PAGE < v.forecast.count,
        ),
    ] {
        let mut button = spec(
            label.into(),
            id,
            forecast_x + x - 400
                + if id >= forecast::PREVIOUS {
                    geo.forecast_width() - 280
                } else {
                    0
                },
            forecast_y,
            width,
            30,
            true,
        );
        button.visible = visible;
        buttons.push(button);
    }
    for (i, date) in v.days.iter().enumerate() {
        let mut button = spec(
            format!(
                "{}，{}{}{}",
                date.format(tr("%Y年%m月%d日")),
                calendar::relative_days_label(*date, v.today),
                v.holiday_days
                    .get(i)
                    .and_then(|d| d.as_ref())
                    .map(|d| format!("，{}", d.description()))
                    .unwrap_or_default(),
                observance_suffix(
                    v.solar_terms.get(i).and_then(Option::as_deref),
                    v.festivals.get(i).map_or(&[], Vec::as_slice),
                    "，"
                )
            ),
            FIRST + i as u16,
            calendar.left + 20 + (i % 7) as i32 * geo.day_step(),
            calendar.top + 78 + (i / 7) as i32 * 48,
            geo.day_step() - 4,
            44,
            *date == v.calendar.selected,
        );
        button.visible = geo.has(Calendar);
        buttons.push(button);
    }
    for i in 0..3 {
        let entry = v.entries.get(i);
        let mut row = spec(
            entry
                .map(|(_, title, detail)| format!("{detail}，{title}"))
                .unwrap_or_default(),
            FIRST_ENTRY + i as u16,
            agenda.left + 20,
            agenda_y + 39 + i as i32 * 29,
            agenda_end - agenda.left - 20,
            28,
            true,
        );
        row.visible = geo.has(Agenda) && entry.is_some();
        buttons.push(row);
    }
    buttons
}
unsafe fn update_button_tips(hwnd: HWND, v: &mut View) {
    unsafe {
        // Avoid covering the inline result with the native refresh tooltip.
        v.tips = None;
        let mut tips = icons::Tips::new(hwnd);
        for b in button_specs(v) {
            if button_icon(b.id).is_some() && (b.id != REFRESH || v.feedback == Feedback::Idle) {
                tips.add(hwnd, GetDlgItem(hwnd, b.id as i32), &b.name);
            }
        }
        v.tips = Some(tips);
    }
}

/// Hover exposes clipped rows, full forecasts and observation times.
unsafe fn update_detail_tips(hwnd: HWND, v: &mut View) {
    unsafe {
        v.detail_tips = None;
        let geo = v.geometry();
        if !geo.has(Lunar) && !geo.has(History) && !geo.has(Almanac) && !geo.has(Weather) {
            return;
        }
        let dc = GetDC(hwnd);
        if dc.is_null() {
            return;
        }
        let old = SelectObject(dc, v.fonts[0]);
        let s = |n: i32| (n as f64 * v.factor).round() as i32;
        let mut tips = None;
        let mut add = |title: &str, x, y, width| {
            let value = wide(title);
            let mut size = SIZE::default();
            if GetTextExtentPoint32W(dc, value.as_ptr(), value.len() as i32 - 1, &mut size) != 0
                && size.cx > s(width)
            {
                let tooltip = tips.get_or_insert_with(|| icons::Tips::new(hwnd));
                tooltip.add_region(hwnd, rect(s(x), s(y), s(width), s(28)), title);
            }
        };
        let lunar_band = lunar_band_layout(v, geo);
        if let Some(band) = lunar_band.as_ref() {
            add(
                &band.heading,
                band.heading_rect.left,
                band.heading_rect.top,
                band.heading_rect.right - band.heading_rect.left,
            );
            if band.details_rect.right > band.details_rect.left {
                add(
                    &band.details,
                    band.details_rect.left,
                    band.details_rect.top,
                    band.details_rect.right - band.details_rect.left,
                );
            }
        }
        if let Some(area) = geo.cell(History)
            && let Some(events) = v.history.borrow().entries(v.calendar.selected)
        {
            for (index, event) in events.iter().take(3).enumerate() {
                add(
                    &event.title,
                    area.left + 76,
                    area.top + 47 + index as i32 * 29,
                    area.right - area.left - 96,
                );
            }
        }
        if let Some(area) = geo.cell(Almanac)
            && let Some(day) = chronotray::almanac::for_date(v.calendar.selected)
        {
            add(&day.suitable, 58, area.top + 14, geo.width - 80);
            add(&day.avoid, 58, area.top + 49, geo.width - 80);
        }
        SelectObject(dc, old);
        ReleaseDC(hwnd, dc);
        if let Some(band) = lunar_band
            && let Some(detail) = calendar::relative_days_tooltip(v.calendar.selected, v.today)
        {
            let tooltip = tips.get_or_insert_with(|| icons::Tips::new(hwnd));
            tooltip.add_region(hwnd, scaled_bounds(v.factor, band.badge_rect), &detail);
        }
        if geo.has(Weather)
            && v.enabled
            && let Some(w) = v.weather.as_ref().and_then(|r| r.weather.as_ref())
        {
            let tooltip = tips.get_or_insert_with(|| icons::Tips::new(hwnd));
            let area = geo.weather();
            let (fx, fy) = geo.forecast_origin();
            let bounds = if geo.wide_weather() {
                rect(
                    s(area.left + 20),
                    s(area.top + 10),
                    s(fx - area.left - 36),
                    s(186),
                )
            } else {
                rect(
                    s(area.left + 24),
                    s(area.top + 10),
                    s(area.right - area.left - 52),
                    s(fy - area.top - 12),
                )
            };
            let status = format!(
                "{} · {}\n{} · {} {}",
                v.city,
                tr(&w.description),
                w.provider.label(),
                tr("数据时间"),
                w.data_at.with_timezone(&Local).format("%m-%d %H:%M")
            );
            tooltip.add_region(hwnd, bounds, &status);
            if v.forecast.daily() {
                for (i, day) in w.days.iter().take(3).enumerate() {
                    let detail = format!(
                        "{} · {}  {:.0}° / {:.0}°",
                        day.date,
                        tr(&day.description),
                        day.low_c,
                        day.high_c
                    );
                    tooltip.add_region(
                        hwnd,
                        rect(
                            s(fx),
                            s(fy + 46 + i as i32 * 38),
                            s(geo.forecast_width()),
                            s(24),
                        ),
                        &detail,
                    );
                }
            } else {
                for (i, hour) in w
                    .upcoming_hours(Utc::now())
                    .into_iter()
                    .skip(v.forecast.page * forecast::PER_PAGE)
                    .take(forecast::PER_PAGE)
                    .enumerate()
                {
                    let mut detail = format!(
                        "{}  {}  {:.0}°",
                        hour.at.with_timezone(&Local).format("%H:%M"),
                        tr(&hour.description),
                        hour.temperature_c
                    );
                    if let Some(chance) = hour.precipitation_probability {
                        detail.push_str(&format!(" · {} {chance:.0}%", tr("降水概率")));
                    }
                    tooltip.add_region(
                        hwnd,
                        rect(
                            s(fx + i as i32 * geo.forecast_width() / 4),
                            s(fy + 38),
                            s(geo.forecast_width() / 4 - 4),
                            s(124),
                        ),
                        &detail,
                    );
                }
            }
        }
        v.detail_tips = tips;
    }
}
unsafe fn layout(hwnd: HWND) {
    unsafe {
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return;
        };
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return;
        };
        let v = &mut *guard;
        let today = Local::now().date_naive();
        let today_changed = v.today != today;
        if today_changed && !v.editing && v.calendar.selected == v.today {
            v.calendar.select(today);
        }
        v.today = today;
        let previous = v.displayed;
        let selection_changed = previous.is_none_or(|c| c.selected != v.calendar.selected);
        let month_changed = previous.is_none_or(|c| c.month != v.calendar.month);
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        v.home_bounds = r;
        let geo = v.geometry();
        let factor = geo.scale(r);
        let resized = v.fonts[0].is_null() || (factor - v.factor).abs() > f64::EPSILON;
        if resized || month_changed || selection_changed {
            v.almanac_hover.hide();
        }
        v.factor = factor;
        let s = |n: i32| (n as f64 * factor).round() as i32;
        let old_fonts = v.fonts;
        if resized {
            v.fonts = View::scaled_fonts(factor);
        }
        if month_changed {
            v.refresh_dates();
        }
        let old_holidays = v.holiday_days.clone();
        let old_holiday_status = v.holiday_status.clone();
        if let Some(catalog) = &v.holidays {
            let catalog = catalog.borrow();
            if month_changed || catalog.revision != v.holiday_revision {
                v.holiday_days = v.days.iter().map(|d| catalog.day(*d).cloned()).collect();
                v.holiday_revision = catalog.revision;
                v.holiday_status = catalog.status(v.calendar.month.year());
            }
        }
        let old_markers = v.markers.clone();
        let old_entries = v.entries.clone();
        if selection_changed {
            v.entry_offset = 0;
        }
        if selection_changed
            || month_changed
            || v.store
                .as_ref()
                .is_some_and(|store| store.borrow().revision != v.revision)
        {
            refresh_agenda(v);
        }
        let entries_changed = old_entries != v.entries;
        let mut dirty = vec![];
        let focused = GetFocus();
        let mut forecast_focus_hidden = false;
        let card = geo.editor_bounds();
        let editor_width = card.right - card.left;
        let editor_bounds = rect(
            s(card.left),
            s(card.top),
            s(editor_width),
            s(card.bottom - card.top),
        );
        let inline = editor_bounds.bottom <= r.bottom + 1;
        for mut b in button_specs(v) {
            if v.editing
                && inline
                && IntersectRect(&mut RECT::default(), &editor_bounds, &b.rect) != 0
            {
                b.visible = false;
            }
            let mut child = GetDlgItem(hwnd, b.id as i32);
            let created = child.is_null();
            let mut changed = created || resized;
            if created {
                child = CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    wide(&b.name).as_ptr(),
                    WS_CHILD
                        | WS_CLIPSIBLINGS
                        | BS_OWNERDRAW as u32
                        | if b.tab { WS_TABSTOP } else { 0 }
                        | if b.visible { WS_VISIBLE } else { 0 },
                    b.rect.left,
                    b.rect.top,
                    b.rect.right - b.rect.left,
                    b.rect.bottom - b.rect.top,
                    hwnd,
                    b.id as usize as HMENU,
                    GetModuleHandleW(null()),
                    null(),
                );
                SetWindowSubclass(child, Some(button_proc), 1, 0);
                SetWindowSubclass(child, Some(design::hover_proc), 2, 0);
                v.buttons.push(child);
            } else {
                let mut actual: RECT = std::mem::zeroed();
                GetWindowRect(child, &mut actual);
                MapWindowPoints(null_mut(), hwnd, &mut actual as *mut RECT as *mut POINT, 2);
                if resized
                    || actual.left != b.rect.left
                    || actual.top != b.rect.top
                    || actual.right != b.rect.right
                    || actual.bottom != b.rect.bottom
                {
                    changed = true;
                    SetWindowPos(
                        child,
                        null_mut(),
                        b.rect.left,
                        b.rect.top,
                        b.rect.right - b.rect.left,
                        b.rect.bottom - b.rect.top,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
                    );
                }
                if window_text(child) != b.name {
                    set_text(child, &b.name);
                    changed = true;
                }
                let style = GetWindowLongW(child, GWL_STYLE) as u32;
                if (style & WS_TABSTOP != 0) != b.tab {
                    SetWindowLongW(
                        child,
                        GWL_STYLE,
                        (if b.tab {
                            style | WS_TABSTOP
                        } else {
                            style & !WS_TABSTOP
                        }) as i32,
                    );
                    changed = true;
                }
                if (style & WS_VISIBLE != 0) != b.visible {
                    if child == focused
                        && !b.visible
                        && (forecast::HOURLY..=forecast::NEXT).contains(&b.id)
                    {
                        forecast_focus_hidden = true;
                    }
                    ShowWindow(child, if b.visible { SW_SHOWNA } else { SW_HIDE });
                    changed = true;
                }
            }
            if created || resized {
                SendMessageW(child, WM_SETFONT, v.fonts[0] as usize, 0);
            }
            if (FIRST..FIRST + 42).contains(&b.id) {
                let i = (b.id - FIRST) as usize;
                changed |= month_changed || today_changed || old_markers.get(i) != v.markers.get(i);
                changed |= old_holidays.get(i) != v.holiday_days.get(i);
            }
            if changed && b.visible {
                dirty.push(child);
            }
        }
        let holiday_status_changed =
            old_holiday_status != v.holiday_status || old_holidays != v.holiday_days;
        if resized
            || selection_changed
            || today_changed
            || holiday_status_changed
            || !v.editor.is_null()
        {
            update_detail_tips(hwnd, v);
        }
        v.displayed = Some(v.calendar);
        if v.tips.is_none() {
            update_button_tips(hwnd, v);
        }
        let editor = v.editor;
        let dark = v.dark;
        let month = v.calendar.month;
        if resized {
            for font in old_fonts {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
        }
        drop(guard);
        if forecast_focus_hidden {
            for target in [
                forecast::HOURLY,
                forecast::NEXT,
                forecast::PREVIOUS,
                REFRESH,
                WEATHER_SETTINGS,
            ] {
                let button = GetDlgItem(hwnd, target as i32);
                if GetWindowLongW(button, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                    SetFocus(button);
                    break;
                }
            }
        }
        quick_agenda::resize(hwnd, editor, editor_bounds, editor_width, factor, dark);
        // Keep every native button alive. Only dates whose state changed and
        // the selected day's summary are invalidated; weather stays intact.
        for child in dirty {
            InvalidateRect(child, null(), 0);
        }
        if resized {
            InvalidateRect(hwnd, null(), 0);
        } else {
            if month_changed || (!geo.has(Lunar) && (selection_changed || today_changed)) {
                let area = geo.area(Calendar);
                invalidate_part(
                    hwnd,
                    factor,
                    rect(
                        area.left + 20,
                        area.top + 12,
                        geo.calendar_width() - 116,
                        32,
                    ),
                );
            }
            if selection_changed || today_changed || holiday_status_changed {
                invalidate_part(hwnd, factor, geo.area(Lunar));
            }
            if selection_changed {
                invalidate_part(hwnd, factor, geo.area(History));
                invalidate_part(hwnd, factor, geo.area(Almanac));
            }
            if entries_changed || selection_changed {
                invalidate_part(hwnd, factor, geo.area(Agenda));
            }
        }
        if geo.has(History) && IsWindowVisible(hwnd) != 0 && (selection_changed || resized) {
            PostMessageW(panel::host(hwnd), history::REQUEST, 0, 0);
        }
        if month_changed {
            PostMessageW(
                panel::host(hwnd),
                holiday_data::REQUEST,
                month.year() as usize,
                month.month() as isize,
            );
        }
    }
}

fn scaled_bounds(factor: f64, r: RECT) -> RECT {
    let s = |n: i32| (n as f64 * factor).round() as i32;
    RECT {
        left: s(r.left),
        top: s(r.top),
        right: s(r.right),
        bottom: s(r.bottom),
    }
}
unsafe fn invalidate_part(hwnd: HWND, factor: f64, r: RECT) {
    unsafe {
        InvalidateRect(hwnd, &scaled_bounds(factor, r), 0);
    }
}
unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        let id = GetDlgCtrlID(hwnd) as u16;
        if msg == WM_LBUTTONDOWN && id != FOCUS {
            panel::back_to_calendar(GetParent(GetParent(hwnd)));
        }
        if (FIRST..FIRST + 42).contains(&id)
            && matches!(
                msg,
                WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_KEYDOWN
            )
        {
            let owner = GetParent(hwnd);
            if let Some(cell) =
                (GetWindowLongPtrW(owner, GWLP_USERDATA) as *const RefCell<View>).as_ref()
                && let Ok(mut view) = cell.try_borrow_mut()
            {
                match msg {
                    WM_MOUSEMOVE if view.almanac && panel::timer(GetParent(owner)).is_null() => {
                        if let Some(date) = view.days.get((id - FIRST) as usize).copied() {
                            view.almanac_hover.begin(owner, hwnd, date);
                        }
                    }
                    WM_MOUSELEAVE => view.almanac_hover.leave(hwnd),
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_KEYDOWN => view.almanac_hover.hide(),
                    _ => {}
                }
            }
        }
        if (FIRST..FIRST + 42).contains(&id) && msg == WM_GETDLGCODE {
            return DefSubclassProc(hwnd, msg, w, l) | DLGC_WANTARROWS as isize;
        }
        if (FIRST..FIRST + 42).contains(&id) && msg == WM_KEYDOWN {
            let delta = match w as u16 {
                VK_LEFT => -1,
                VK_RIGHT => 1,
                VK_UP => -7,
                VK_DOWN => 7,
                _ => 0,
            };
            if delta != 0 {
                PostMessageW(GetParent(hwnd), SELECT_DAY, delta as usize, 0);
                return 0;
            }
        }
        if msg == WM_KEYDOWN && w == VK_ESCAPE as usize {
            if dismiss_editor(GetParent(hwnd)) {
                return 0;
            }
            PostMessageW(GetAncestor(hwnd, GA_ROOT), WM_CLOSE, 0, 0);
            return 0;
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(button_proc), 1);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            KillTimer(hwnd, MANAGE as usize);
            let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<View>;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !raw.is_null() {
                drop(Box::from_raw(raw));
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<View>;
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        match msg {
            WM_LBUTTONDOWN => {
                if (*raw).try_borrow().is_ok_and(|v| !v.flyout) {
                    return interface::drag_background(hwnd, l);
                }
                panel::back_to_calendar(GetParent(hwnd));
                0
            }
            WM_COMMAND if w == WEATHER_SETTINGS as usize => {
                PostMessageW(
                    panel::host(hwnd),
                    settings_open::OPEN_WEATHER,
                    0,
                    hwnd as isize,
                );
                0
            }
            WM_COMMAND | WM_TIMER if w == FOCUS as usize => {
                if let Ok(mut v) = (*raw).try_borrow_mut() {
                    v.almanac_hover.hide();
                    KillTimer(hwnd, FOCUS as usize);
                    if v.flyout
                        && let Some(store) = v.store.clone()
                    {
                        let dark = v.dark;
                        drop(v);
                        panel::show_timer(GetParent(hwnd), dark, store);
                    }
                } else {
                    SetTimer(hwnd, FOCUS as usize, 50, None);
                }
                0
            }
            WM_COMMAND | WM_TIMER if w == MANAGE as usize => {
                // A native click can reenter while this calendar is updating.
                // Keep one pending open instead of silently consuming it.
                if let Ok(v) = (*raw).try_borrow() {
                    let date = v.calendar.selected.num_days_from_ce();
                    drop(v);
                    KillTimer(hwnd, MANAGE as usize);
                    PostMessageW(
                        panel::host(hwnd),
                        agenda::OPEN_DATE,
                        date as usize,
                        hwnd as isize,
                    );
                } else {
                    SetTimer(hwnd, MANAGE as usize, 16, None);
                }
                0
            }
            WM_TIMER if w == almanac_tip::TIMER => {
                if let Ok(mut v) = (*raw).try_borrow_mut() {
                    let dark = v.dark;
                    v.almanac_hover.tick(dark);
                }
                0
            }
            WM_COMMAND if matches!(w as u16, 40 | REFRESH) && w >> 16 == BN_CLICKED as usize => {
                // These toolbar commands do not depend on calendar state.
                PostMessageW(GetParent(hwnd), WM_COMMAND, w, l);
                0
            }
            quick_agenda::CLOSED => {
                if let Ok(mut v) = (*raw).try_borrow_mut() {
                    v.editing = false;
                    refresh_agenda(&mut v);
                }
                layout(hwnd);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_NCHITTEST => {
                if let Ok(v) = (*raw).try_borrow()
                    && v.flyout
                    && v.detached
                {
                    let mut point = POINT {
                        x: l as u16 as i16 as i32,
                        y: (l >> 16) as u16 as i16 as i32,
                    };
                    ScreenToClient(hwnd, &mut point);
                    if point.y >= 0
                        && point.y < (72. * v.factor) as i32
                        && point.x < (v.geometry().drag_width(v.flyout) as f64 * v.factor) as i32
                    {
                        return HTTRANSPARENT as isize;
                    }
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_SETFOCUS => {
                let Ok(v) = (*raw).try_borrow() else {
                    return 0;
                };
                if let Some(i) = v.days.iter().position(|d| *d == v.calendar.selected) {
                    SetFocus(GetDlgItem(hwnd, (FIRST + i as u16) as i32));
                }
                0
            }
            WM_SHOWWINDOW if w != 0 => {
                refresh_history(hwnd);
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_SIZE => {
                layout(hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                if let Ok(v) = (*raw).try_borrow() {
                    paint(hwnd, &v);
                } else {
                    ValidateRect(hwnd, null());
                }
                0
            }
            WM_PRINTCLIENT => {
                if let Ok(v) = (*raw).try_borrow() {
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut client);
                    render(w as HDC, client, &v);
                }
                0
            }
            WM_DRAWITEM if l != 0 => {
                if let Ok(v) = (*raw).try_borrow() {
                    draw_button_buffered(&v, &*(l as *const DRAWITEMSTRUCT));
                }
                1
            }
            WM_COMMAND | SELECT_DAY => {
                let Ok(mut guard) = (*raw).try_borrow_mut() else {
                    return 0;
                };
                let v = &mut *guard;
                let id = (w & 0xffff) as u16;
                let mut focus = None;
                if msg == WM_COMMAND && (forecast::HOURLY..=forecast::NEXT).contains(&id) {
                    if !v.enabled
                        || GetWindowLongW(GetDlgItem(hwnd, id as i32), GWL_STYLE) as u32
                            & WS_VISIBLE
                            == 0
                    {
                        return 0;
                    }
                    v.forecast.command(id);
                    update_detail_tips(hwnd, v);
                    let factor = v.factor;
                    drop(guard);
                    layout(hwnd);
                    let geo = (*raw).borrow().geometry();
                    let (x, y) = geo.forecast_origin();
                    invalidate_part(hwnd, factor, rect(x, y, geo.forecast_width(), 190));
                    for id in forecast::HOURLY..=forecast::NEXT {
                        InvalidateRect(GetDlgItem(hwnd, id as i32), null(), 0);
                    }
                    return 0;
                }
                if msg == SELECT_DAY {
                    let delta = w as isize as i64;
                    if !matches!(delta, -7 | -1 | 1 | 7) {
                        return 0;
                    }
                    v.calendar.move_days(delta);
                    focus = Some(v.calendar.selected);
                } else if (FIRST..FIRST + 42).contains(&id) {
                    v.calendar.select(v.days[(id - FIRST) as usize]);
                    focus = Some(v.calendar.selected);
                } else if id == PREV || id == NEXT {
                    v.calendar.move_month(id == NEXT);
                } else if id == TODAY {
                    v.calendar.select(Local::now().date_naive());
                    focus = Some(v.calendar.selected);
                } else if id == ADD_EVENT {
                    drop(guard);
                    edit(hwnd, None);
                    return 0;
                } else if id == EARLIER || id == LATER {
                    v.entry_offset = if id == EARLIER {
                        v.entry_offset.saturating_sub(3)
                    } else {
                        v.entry_offset + 3
                    };
                    refresh_agenda(v);
                    drop(guard);
                    layout(hwnd);
                    let view = (*raw).borrow();
                    invalidate_part(hwnd, view.factor, view.geometry().area(Agenda));
                    return 0;
                } else if (FIRST_ENTRY..FIRST_ENTRY + 3).contains(&id) {
                    let entry = v.entries.get((id - FIRST_ENTRY) as usize).map(|e| e.0);
                    drop(guard);
                    if let Some(entry) = entry {
                        edit(hwnd, Some(entry));
                    }
                    return 0;
                } else {
                    PostMessageW(GetParent(hwnd), WM_COMMAND, w, l);
                    return 0;
                }
                if v.editing && focus.is_some() {
                    quick_agenda::set_date(v.editor, v.calendar.selected);
                }
                drop(guard);
                layout(hwnd);
                if let Some(date) = focus {
                    let Ok(v) = (*raw).try_borrow() else {
                        return 0;
                    };
                    if let Some(i) = v.days.iter().position(|d| *d == date) {
                        SetFocus(GetDlgItem(hwnd, (FIRST + i as u16) as i32));
                    }
                } else {
                    SetFocus(GetDlgItem(hwnd, id as i32));
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
fn button_icon(id: u16) -> Option<icons::Icon> {
    use icons::Icon;
    Some(match id {
        PREV | EARLIER | forecast::PREVIOUS => Icon::Left,
        NEXT | LATER | forecast::NEXT => Icon::Right,
        REFRESH => Icon::Refresh,
        40 => Icon::Settings,
        CALENDAR | panel::DETACH => Icon::Detach,
        panel::CLOSE => Icon::Close,
        ADD_EVENT => Icon::Plus,
        FOCUS => Icon::Timer,
        MANAGE => Icon::List,
        _ => return None,
    })
}
fn holiday_colors(t: Theme, off: bool) -> (u32, u32) {
    if t.high_contrast {
        (t.accent, t.on_accent)
    } else {
        let dark = t.dark_surface;
        let ink = match (off, dark) {
            (true, true) => rgb(255, 155, 155),
            (true, false) => rgb(166, 39, 58),
            (false, true) => rgb(132, 193, 255),
            (false, false) => rgb(26, 78, 158),
        };
        (design::blend(t.surface, ink, 15), ink)
    }
}
fn day_sublabel(v: &View, index: usize) -> Option<&str> {
    v.solar_terms
        .get(index)
        .and_then(|s| s.as_deref())
        .or_else(|| {
            v.festivals
                .get(index)
                .and_then(|names| names.first().copied())
        })
        .or_else(|| {
            v.lunar
                .then(|| v.lunar_labels.get(index))
                .flatten()
                .map(String::as_str)
        })
}
fn selected_date_summary(v: &View) -> String {
    let index = v.days.iter().position(|d| *d == v.calendar.selected);
    let mut result = v.calendar.selected.format(tr("%-m月%-d日")).to_string();
    result.push_str(&observance_suffix(
        index
            .and_then(|i| v.solar_terms.get(i))
            .and_then(Option::as_deref),
        index
            .and_then(|i| v.festivals.get(i))
            .map_or(&[], Vec::as_slice),
        " · ",
    ));
    result
}
struct LunarBand {
    area: RECT,
    heading: String,
    details: String,
    relative: String,
    heading_rect: RECT,
    details_rect: RECT,
    badge_rect: RECT,
}

fn lunar_band_layout(v: &View, geo: panel_layout::Layout) -> Option<LunarBand> {
    let mut area = geo.cell(Lunar)?;
    if v.editing && geo.width > 528 && geo.editor_bounds().bottom <= geo.height {
        let card = geo.editor_bounds();
        if card.left == 20 {
            area.left = card.right + 8;
        } else {
            area.right = card.left - 8;
        }
    }
    let mut heading = selected_date_summary(v);
    if let Some(holiday) = v
        .days
        .iter()
        .position(|d| *d == v.calendar.selected)
        .and_then(|i| v.holiday_days.get(i))
        .and_then(Option::as_ref)
        && !heading.contains(&holiday.name)
    {
        heading.push_str(" · ");
        heading.push_str(&holiday.name);
    }
    let details = chronotray::almanac::for_date(v.calendar.selected)
        .map(|day| day.summary)
        .unwrap_or_else(|| tr("该日期暂无农历数据").into());
    let relative = calendar::relative_days_label(v.calendar.selected, v.today);
    let width = (area.right - area.left).max(0);
    let factor = v.factor.max(0.01);
    let badge_px = unsafe { typography::line_width(&relative, v.fonts[1]) }
        .unwrap_or((64.0 * factor).round() as i32);
    let badge_w = ((badge_px as f64 / factor).ceil() as i32 + 16).clamp(44, (width - 140).max(44));
    let badge_x = area.right - 22 - badge_w;
    let badge_rect = rect(badge_x, area.top + 11, badge_w, 26);

    let content_left = area.left + 24;
    let content_right = (badge_x - 10).max(content_left);
    let avail = (content_right - content_left).max(0);
    let heading_px = unsafe { typography::line_width(&heading, v.fonts[0]) }
        .unwrap_or((100.0 * factor).round() as i32);
    let heading_w = ((heading_px as f64 / factor).ceil() as i32 + 12)
        .min((avail - 120).max(avail / 2))
        .clamp(0, avail);
    let heading_rect = rect(content_left, area.top + 10, heading_w, 28);
    let details_x = content_left + heading_w + 12;
    let details_w = (content_right - details_x).max(0);
    let details_rect = rect(details_x, area.top + 10, details_w, 28);

    Some(LunarBand {
        area,
        heading,
        details,
        relative,
        heading_rect,
        details_rect,
        badge_rect,
    })
}

fn observance_suffix(term: Option<&str>, festivals: &[&str], separator: &str) -> String {
    let mut result = String::new();
    for name in term.into_iter().chain(festivals.iter().copied()) {
        result.push_str(separator);
        result.push_str(name);
    }
    result
}
unsafe fn draw_button_buffered(v: &View, item: &DRAWITEMSTRUCT) {
    unsafe {
        let (buffer, buffered) = design::PaintBuffer::item(item);
        draw_button(v, &buffered);
        drop(buffer);
    }
}
unsafe fn draw_button(v: &View, item: &DRAWITEMSTRUCT) {
    unsafe {
        let t = Theme::new(v.dark);
        let s = |n: i32| (n as f64 * v.factor).round() as i32;
        let id = item.CtlID as u16;
        if (forecast::HOURLY..=forecast::NEXT).contains(&id) {
            let selected = id <= forecast::DAILY && v.forecast.selected(id);
            let hovered = !item.hwndItem.is_null()
                && !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
            let ground = t.surface;
            let background = if hovered { t.tint } else { ground };
            fill(item.hDC, item.rcItem, ground);
            rounded(item.hDC, item.rcItem, background, background, s(7));
            if id >= forecast::PREVIOUS {
                icons::draw(
                    item.hDC,
                    button_icon(id).unwrap(),
                    rect(
                        item.rcItem.left + s(6),
                        item.rcItem.top + s(6),
                        s(18),
                        s(18),
                    ),
                    t.text,
                    background,
                );
                return;
            }
            text(
                item.hDC,
                tr(if id == forecast::HOURLY {
                    "逐小时"
                } else {
                    "三日"
                }),
                item.rcItem,
                v.fonts[0],
                if selected { t.accent } else { t.muted },
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
            if selected || item.itemState & ODS_FOCUS != 0 {
                fill(
                    item.hDC,
                    rect(
                        item.rcItem.left + s(12),
                        item.rcItem.bottom - s(3),
                        item.rcItem.right - item.rcItem.left - s(24),
                        s(2),
                    ),
                    t.accent,
                );
            }
            return;
        }
        if (FIRST_ENTRY..FIRST_ENTRY + 3).contains(&id) {
            let hovered = !item.hwndItem.is_null()
                && !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
            fill(
                item.hDC,
                item.rcItem,
                if hovered { t.tint } else { t.surface },
            );
            if let Some((_, title, detail)) = v.entries.get((id - FIRST_ENTRY) as usize) {
                let title_x = v
                    .entries
                    .iter()
                    .filter_map(|(_, _, detail)| typography::line_width(detail, v.fonts[1]))
                    .max()
                    .unwrap_or(s(104))
                    .min(s(146))
                    + s(22);
                let marker = if id == FIRST_ENTRY + 1 {
                    t.accent
                } else {
                    t.secondary()
                };
                fill(
                    item.hDC,
                    rect(item.rcItem.left, item.rcItem.top + s(6), s(3), s(16)),
                    marker,
                );
                text(
                    item.hDC,
                    detail,
                    rect(
                        item.rcItem.left + s(8),
                        item.rcItem.top,
                        title_x - s(18),
                        item.rcItem.bottom - item.rcItem.top,
                    ),
                    v.fonts[1],
                    t.muted,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                text(
                    item.hDC,
                    title,
                    rect(
                        item.rcItem.left + title_x,
                        item.rcItem.top,
                        item.rcItem.right - item.rcItem.left - title_x - s(4),
                        item.rcItem.bottom - item.rcItem.top,
                    ),
                    v.fonts[0],
                    t.text,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            return;
        }
        let focused = item.itemState & ODS_FOCUS != 0;
        let pressed = item.itemState & ODS_SELECTED != 0;
        let hover = !item.hwndItem.is_null()
            && !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
        let day = (FIRST..FIRST + 42).contains(&id);
        let date = day.then(|| v.days[(id - FIRST) as usize]);
        let holiday = day
            .then(|| v.holiday_days.get((id - FIRST) as usize))
            .flatten()
            .and_then(|d| d.as_ref());
        let sublabel = day
            .then(|| day_sublabel(v, (id - FIRST) as usize))
            .flatten();
        let timer_open =
            id == FOCUS && !panel::timer(GetParent(GetParent(item.hwndItem))).is_null();
        let selected = date == Some(v.calendar.selected);
        fill(item.hDC, item.rcItem, t.surface);
        let color = if selected {
            t.accent
        } else if pressed
            || hover
            || timer_open
            || id == WEATHER_SETTINGS
            || (id == REFRESH && v.feedback.is_refreshing())
        {
            t.tint
        } else {
            t.surface
        };
        let border = if focused
            || date == Some(Local::now().date_naive())
            || id == WEATHER_SETTINGS && hover
        {
            t.accent
        } else {
            color
        };
        rounded(
            item.hDC,
            item.rcItem,
            color,
            border,
            s(if day { 22 } else { 10 }),
        );
        if id == FOCUS {
            let remaining = v.store.as_ref().and_then(|store| {
                let data = store.try_borrow().ok()?;
                let timer = data
                    .data
                    .timers
                    .iter()
                    .filter(|t| !t.finished)
                    .min_by_key(|t| (t.due.is_none(), t.due))?;
                let value = timer.display(Utc::now());
                Some(value.strip_prefix("00:").unwrap_or(&value).to_owned())
            });
            let ink = if timer_open || remaining.is_some() {
                t.accent
            } else {
                t.text
            };
            let x = item.rcItem.left;
            let y = item.rcItem.top;
            icons::draw(
                item.hDC,
                icons::Icon::Timer,
                rect(x + s(6), y + s(7), s(19), s(19)),
                ink,
                color,
            );
            text(
                item.hDC,
                remaining.as_deref().unwrap_or(tr("计时器")),
                rect(x + s(28), y, s(78), s(34)),
                v.fonts[0],
                ink,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
            return;
        }
        if let Some(icon) = button_icon(id) {
            let (icon, ink) = if id == REFRESH {
                v.feedback.appearance(t)
            } else {
                (icon, t.text)
            };
            let side = s(19);
            icons::draw(
                item.hDC,
                icon,
                rect(
                    item.rcItem.left + (item.rcItem.right - item.rcItem.left - side) / 2,
                    item.rcItem.top + (item.rcItem.bottom - item.rcItem.top - side) / 2,
                    side,
                    side,
                ),
                ink,
                color,
            );
            return;
        }
        let label = if let Some(date) = date {
            date.day().to_string()
        } else {
            match id {
                PREV => "‹".into(),
                NEXT => "›".into(),
                TODAY => "今天".into(),
                WEATHER_SETTINGS => "天气设置".into(),
                40 => "设置".into(),
                CALENDAR => "展开".into(),
                ADD_EVENT => "添加日程".into(),
                panel::DETACH => "分离".into(),
                panel::CLOSE => "关闭".into(),
                _ if item.hwndItem.is_null() => String::new(),
                _ => window_text(item.hwndItem),
            }
        };
        let color = if selected {
            t.on_accent
        } else if date.is_some_and(|d| d.month() != v.calendar.month.month()) {
            t.muted
        } else if !day {
            t.accent
        } else {
            t.text
        };
        text(
            item.hDC,
            tr(&label),
            if day && sublabel.is_some() {
                rect(
                    item.rcItem.left,
                    item.rcItem.top + s(2),
                    item.rcItem.right
                        - item.rcItem.left
                        - if holiday.is_some() { s(14) } else { 0 },
                    s(22),
                )
            } else {
                item.rcItem
            },
            v.fonts[0],
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        if day {
            let index = (id - FIRST) as usize;
            if let Some(label) = sublabel {
                text(
                    item.hDC,
                    label,
                    rect(
                        item.rcItem.left,
                        item.rcItem.top + s(24),
                        item.rcItem.right - item.rcItem.left,
                        s(18),
                    ),
                    v.fonts[1],
                    if selected {
                        t.on_accent
                    } else if (v.solar_terms.get(index).is_some_and(Option::is_some)
                        || v.festivals
                            .get(index)
                            .is_some_and(|names| !names.is_empty()))
                        && date.is_some_and(|d| d.month() == v.calendar.month.month())
                    {
                        t.warm()
                    } else {
                        t.muted
                    },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            if let Some(holiday) = holiday {
                let badge = rect(
                    item.rcItem.right - s(15),
                    item.rcItem.top + s(3),
                    s(14),
                    s(15),
                );
                let (background, foreground) = holiday_colors(t, holiday.off);
                rounded(item.hDC, badge, background, background, s(7));
                text(
                    item.hDC,
                    holiday.badge(),
                    badge,
                    v.fonts[1],
                    foreground,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            if v.markers.get(index) == Some(&true) {
                let dot = if selected { t.on_accent } else { t.secondary() };
                rounded(
                    item.hDC,
                    rect(
                        item.rcItem.left + s(4),
                        item.rcItem.top + s(5),
                        s(4).max(2),
                        s(4).max(2),
                    ),
                    dot,
                    dot,
                    s(4),
                );
            }
        }
    }
}
fn refresh_bounds(geo: Layout) -> RECT {
    rect(geo.width - 236, 53, 216, 18)
}

unsafe fn paint(hwnd: HWND, v: &View) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let buffer = design::PaintBuffer::for_window(dc, client, hwnd);
        render(buffer.as_ref().map_or(dc, |buffer| buffer.dc), client, v);
        drop(buffer);
        EndPaint(hwnd, &ps);
    }
}
// Shared by the live panel and the offscreen visual check. No HWND, process
// discovery, taskbar connection, settings, or network is needed to draw it.
unsafe fn render(dc: HDC, client: RECT, v: &View) {
    unsafe {
        let t = Theme::new(v.dark);
        let s = |n: i32| (n as f64 * v.factor).round() as i32;
        let r = |x, y, w, h| rect(s(x), s(y), s(w), s(h));
        fill(dc, client, t.surface);
        let tx = |value: &str, x, y, w, h, font, color| {
            text(
                dc,
                value,
                r(x, y, w, h),
                v.fonts[font],
                color,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            )
        };
        let geo = v.geometry();
        let code = interface::code();
        let now = Local::now();
        let title_width = geo.drag_width(v.flyout) - 24;
        let compact_date = code && title_width < 300;
        let weekday = if compact_date {
            ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
        } else {
            [
                "星期一",
                "星期二",
                "星期三",
                "星期四",
                "星期五",
                "星期六",
                "星期日",
            ]
        };
        let gap = if compact_date { " " } else { "  " };
        let date = format!(
            "{}{gap}{}{}",
            now.format(tr("%-m月%-d日")),
            tr(weekday[now.weekday().num_days_from_monday() as usize]),
            observance_suffix(
                solar_terms::on_date(now.date_naive()).as_deref(),
                &festivals::on_date(now.date_naive()),
                " · "
            )
        );
        let time = now.format(if v.seconds { "%H:%M:%S" } else { "%H:%M" });
        let detached = if v.detached { tr(" · 已分离") } else { "" };
        if code {
            tx(">", 20, 10, 20, 29, 2, t.secondary());
            tx("date", 42, 10, 50, 29, 2, t.accent);
            tx(
                &date,
                103,
                10,
                title_width - 83,
                29,
                if compact_date { 4 } else { 2 },
                t.text,
            );
            tx("$ time", 20, 41, 64, 20, 0, t.secondary());
            tx(
                &format!("{time}{detached}"),
                103,
                41,
                title_width - 83,
                20,
                0,
                t.warm(),
            );
        } else {
            tx(&date, 20, 10, title_width, 29, 2, t.text);
            tx(
                &format!("{}  ·  {time}{detached}", now.format(tr("%Y年"))),
                20,
                40,
                title_width,
                20,
                0,
                t.muted,
            );
        }
        if v.feedback != Feedback::Idle && v.enabled && geo.has(Weather) {
            text(
                dc,
                v.feedback.label(),
                scaled_bounds(v.factor, refresh_bounds(geo)),
                v.fonts[1],
                v.feedback.appearance(t).1,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
        }
        let separator = if code && !t.high_contrast {
            design::blend(t.surface, t.accent, 48)
        } else {
            t.border
        };
        fill(dc, r(20, 72, geo.width - 40, 1), separator);
        if let Some(area) = geo.cell(Calendar) {
            let mut month = v.calendar.month.format(tr("%Y年 %-m月")).to_string();
            if !geo.has(Lunar) && v.calendar.selected != v.today {
                month.push_str(" · ");
                month.push_str(&calendar::relative_days_label(v.calendar.selected, v.today));
            }
            tx(
                &if code { format!("// {month}") } else { month },
                area.left + 20,
                area.top + 12,
                geo.calendar_width() - 116,
                32,
                4,
                if code { t.secondary() } else { t.text },
            );
            for (i, name) in ["一", "二", "三", "四", "五", "六", "日"]
                .iter()
                .enumerate()
            {
                text(
                    dc,
                    tr(name),
                    r(
                        area.left + 20 + i as i32 * geo.day_step(),
                        area.top + 49,
                        geo.day_step() - 4,
                        23,
                    ),
                    v.fonts[1],
                    t.muted,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
        }
        // Lunar already forms a band. Use one inset rule only where two
        // unshaded rows meet, leaving the column gutters open.
        for module in [Agenda, History, Weather, Calendar, Almanac] {
            if let Some(area) = geo.cell(module)
                && area.left == 0
                && area.top > 72
                && !geo.cell(Lunar).is_some_and(|band| band.bottom == area.top)
            {
                fill(dc, r(20, area.top, geo.width - 40, 1), t.border);
            }
        }
        if let Some(lunar_band) = lunar_band_layout(v, geo) {
            let area = lunar_band.area;
            let width = area.right - area.left;
            let band = if t.high_contrast {
                t.surface
            } else {
                design::blend(t.surface, t.accent, if v.dark { 8 } else { 6 })
            };
            rounded(
                dc,
                r(area.left + 12, area.top + 4, width - 24, 40),
                band,
                band,
                s(14),
            );
            tx(
                &lunar_band.heading,
                lunar_band.heading_rect.left,
                lunar_band.heading_rect.top,
                lunar_band.heading_rect.right - lunar_band.heading_rect.left,
                lunar_band.heading_rect.bottom - lunar_band.heading_rect.top,
                0,
                t.accent,
            );
            let details_w = lunar_band.details_rect.right - lunar_band.details_rect.left;
            if details_w > 24 {
                tx(
                    &lunar_band.details,
                    lunar_band.details_rect.left,
                    lunar_band.details_rect.top,
                    details_w,
                    lunar_band.details_rect.bottom - lunar_band.details_rect.top,
                    0,
                    if code { t.secondary() } else { t.text },
                );
            }
            let badge_tone = if v.calendar.selected > v.today {
                t.accent
            } else if v.calendar.selected < v.today {
                t.warm()
            } else {
                t.secondary()
            };
            let (badge_fill, badge_border, badge_text) = if t.high_contrast {
                (t.surface, t.border, t.text)
            } else {
                let fill = design::blend(band, badge_tone, if v.dark { 22 } else { 14 });
                (fill, fill, badge_tone)
            };
            let badge_bounds = scaled_bounds(v.factor, lunar_band.badge_rect);
            rounded(dc, badge_bounds, badge_fill, badge_border, s(9));
            text(
                dc,
                &lunar_band.relative,
                badge_bounds,
                v.fonts[1],
                badge_text,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        if let Some(area) = geo.cell(Almanac) {
            if let Some(day) = chronotray::almanac::for_date(v.calendar.selected) {
                for (label, value, color, y) in [
                    ("宜", day.suitable, t.secondary(), 14),
                    ("忌", day.avoid, t.warm(), 49),
                ] {
                    rounded(
                        dc,
                        r(20, area.top + y, 26, 26),
                        design::blend(t.surface, color, 14),
                        t.surface,
                        s(8),
                    );
                    tx(label, 26, area.top + y, 22, 26, 0, color);
                    tx(&value, 58, area.top + y, geo.width - 80, 26, 0, t.text);
                }
            } else {
                tx(
                    tr("该日期暂无农历数据"),
                    20,
                    area.top + 30,
                    geo.width - 40,
                    28,
                    0,
                    t.muted,
                );
            }
        }
        if let Some(area) = geo.cell(History) {
            let x = area.left + 20;
            let width = area.right - area.left - 40;
            tx(
                &format!(
                    "{}  {}",
                    if code { "history" } else { tr("往年今日") },
                    v.calendar.selected.format("%-m/%-d")
                ),
                x,
                area.top + 8,
                width - 86,
                30,
                4,
                if code { t.secondary() } else { t.text },
            );
            text(
                dc,
                tr("百度百科"),
                r(x + width - 84, area.top + 8, 84, 30),
                v.fonts[1],
                t.muted,
                DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
            );
            let data = v.history.borrow();
            match data.entries(v.calendar.selected) {
                Some(entries) if !entries.is_empty() => {
                    for (i, event) in entries.iter().take(3).enumerate() {
                        let top = area.top + 47 + i as i32 * 29;
                        tx(&event.year, x, top, 54, 28, 0, t.accent);
                        tx(&event.title, x + 56, top, width - 56, 28, 0, t.text);
                    }
                }
                other => tx(
                    tr(if other.is_none() && v.sample_layout.is_some() {
                        "打开弹层后加载"
                    } else if other.is_none() {
                        "历史事件加载中…"
                    } else {
                        "暂无历史事件"
                    }),
                    x,
                    area.top + 56,
                    width,
                    28,
                    1,
                    t.muted,
                ),
            }
        }
        if geo.has(Weather) {
            let weather_area = geo.weather();
            let wide = geo.wide_weather();
            let x = weather_area.left + if wide { 20 } else { 24 };
            let y = weather_area.top + 12;
            let w_info = if wide {
                geo.width - geo.forecast_width() - 68
            } else {
                weather_area.right - weather_area.left - 52
            };
            let (fx, fy) = geo.forecast_origin();
            if v.enabled
                && let Some(result) = v.weather.as_ref()
                && let Some(w) = result.weather.as_ref()
            {
                let status = if result.cached {
                    format!(
                        "{} · {}",
                        tr("离线缓存 · 非实时"),
                        w.data_at.with_timezone(&Local).format("%m-%d %H:%M")
                    )
                } else {
                    format!(
                        "{}{} · {}",
                        if result.fallback {
                            tr("备用来源 · ")
                        } else {
                            ""
                        },
                        w.provider.label(),
                        w.data_at.with_timezone(&Local).format("%H:%M")
                    )
                };
                let source_width = typography::line_width(&status, v.fonts[1]).unwrap_or(s(140));
                let source_width = (source_width as f64 / v.factor).ceil() as i32 + 4;
                let city_indent = if code { 21 } else { 0 };
                let inline = !wide
                    && typography::line_width(&v.city, v.fonts[4])
                        .is_some_and(|width| width <= s(w_info - source_width - city_indent - 12));
                let city_width = if inline {
                    w_info - source_width - 10
                } else {
                    w_info
                };
                let icon_color = weather_icons::color(t, &w.description);
                let icon_box = r(x + w_info - 74, y + 30, 70, 70);
                weather_icons::halo(dc, icon_box, t, icon_color);
                if code {
                    tx("@", x, y, 18, 26, 4, t.accent);
                    tx(
                        &v.city,
                        x + city_indent,
                        y,
                        city_width - city_indent,
                        26,
                        4,
                        t.secondary(),
                    );
                } else {
                    tx(&v.city, x, y, city_width, 26, 4, t.text);
                }
                let source_rect = if inline {
                    r(x + w_info - source_width, y, source_width, 26)
                } else if wide {
                    r(x, y + 150, w_info + 8, 42)
                } else {
                    r(x, y + 130, w_info, 22)
                };
                let alignment = if inline {
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE
                } else if wide {
                    DT_LEFT | DT_WORDBREAK
                } else {
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE
                };
                text(
                    dc,
                    &status,
                    source_rect,
                    v.fonts[1],
                    if result.cached || result.fallback {
                        t.warm()
                    } else {
                        t.muted
                    },
                    alignment | DT_END_ELLIPSIS,
                );
                tx(
                    &format!("{:.0}°", w.temperature_c),
                    x - 2,
                    y + 22,
                    w_info - 78,
                    62,
                    3,
                    if code { t.warm() } else { t.text },
                );
                weather_icons::condition(dc, icon_box, t, &w.description);
                let mut details = Vec::with_capacity(3);
                if let Some(feels) = w.feels_like_c {
                    details.push(format!("{} {feels:.0}°", tr("体感")));
                }
                let humidity_index = details.len();
                if let Some(humidity) = w.humidity_percent {
                    details.push(format!("{} {humidity:.0}%", tr("湿度")));
                }
                let wind = w
                    .wind_kmh
                    .map(|speed| format!("{} {speed:.0} km/h", tr("风速")));
                let description_y = if wide { 80 } else { 85 };
                tx(
                    tr(&w.description),
                    x,
                    y + description_y,
                    w_info,
                    24,
                    0,
                    t.text,
                );
                if let Some(wind) = wind {
                    if wide && !details.is_empty() {
                        tx(&wind, x, y + 125, w_info, 20, 1, t.muted);
                    } else {
                        details.push(wind);
                    }
                }
                let mut summary = details.join("  ·  ");
                if typography::line_width(&summary, v.fonts[1])
                    .is_some_and(|width| width > s(w_info))
                {
                    if let Some(humidity) = w.humidity_percent {
                        details[humidity_index] = format!("{} {humidity:.0}%", tr("相对湿度"));
                    }
                    summary = details.join(" · ");
                }
                let summary_y = if wide { 105 } else { 108 };
                tx(&summary, x, y + summary_y, w_info, 22, 1, t.muted);
                v.forecast.render(
                    dc,
                    w,
                    now.with_timezone(&Utc),
                    v.fonts,
                    v.dark,
                    r(fx, fy, geo.forecast_width(), 184),
                );
            } else {
                let center_x = (weather_area.left + weather_area.right) / 2;
                let center_y = (weather_area.top + weather_area.bottom) / 2;
                let label = if !v.enabled {
                    "天气已关闭"
                } else if v.busy {
                    "正在获取天气"
                } else {
                    "暂无天气数据"
                };
                weather_icon(
                    dc,
                    r(center_x - 22, center_y - 65, 44, 44),
                    t.muted,
                    "晴间多云",
                );
                text(
                    dc,
                    tr(label),
                    r(center_x - 150, center_y - 14, 300, 26),
                    v.fonts[0],
                    t.muted,
                    DT_VCENTER | DT_CENTER | DT_SINGLELINE,
                );
            }
        }
        if let Some(agenda) = geo.cell(Agenda) {
            let agenda_y = geo.agenda_y();
            let content_width = agenda.right - agenda.left - 40;
            let heading = if code {
                format!("agenda[{}]", v.entry_count)
            } else if v.entry_count > 0 {
                format!("{} · {}", tr("当日安排"), v.entry_count)
            } else {
                tr("当日安排").into()
            };
            tx(
                &heading,
                agenda.left + 20,
                agenda_y,
                content_width - 156,
                30,
                4,
                if code { t.secondary() } else { t.text },
            );
            if v.entries.is_empty() {
                tx(
                    tr("暂无日程"),
                    agenda.left + 20,
                    agenda_y + 48,
                    content_width,
                    28,
                    1,
                    t.muted,
                );
            }
        }
    }
}
pub(super) unsafe fn weather_icon(dc: HDC, r: RECT, color: u32, description: &str) {
    unsafe {
        super::weather_icons::draw(dc, r, color, description);
    }
}
#[cfg(test)]
pub(super) unsafe fn with_borrowed_view(hwnd: HWND, action: impl FnOnce()) {
    unsafe {
        let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
        let _held = cell.borrow_mut();
        action();
    }
}
#[cfg(test)]
mod visual_checks {
    use super::*;
    #[test]
    fn truncated_history_tooltips_follow_selected_date_and_column_width() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let mut app = super::super::visual_checks::app_for_check(
                true,
                120,
                &std::env::temp_dir().join("litetray-history-tips-unused.json"),
            );
            app.prewarm_panels();
            let panel = app.panel;
            let hwnd = GetDlgItem(panel, ID as i32);
            let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
            let date = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
            let title = "历史事件".repeat(6);
            app.receive_history(
                12,
                HashMap::from([(
                    16,
                    vec![history::Entry {
                        year: "1980".into(),
                        title,
                    }],
                )]),
            );
            restore_selection(hwnd, calendar::Calendar::new(date));
            assert!(cell.borrow().detail_tips.is_some());
            restore_selection(hwnd, calendar::Calendar::new(date.succ_opt().unwrap()));
            assert!(cell.borrow().detail_tips.is_none());
            restore_selection(hwnd, calendar::Calendar::new(date));
            panel::set_detached(panel, true);
            app.draft.interface.calendar_layout = config::CalendarLayout::Stacked;
            app.recreate_resources();
            assert!(cell.borrow().detail_tips.is_none());
            assert_eq!(selection(hwnd).unwrap().selected, date);
            app.close_panel();
            DestroyWindow(app.hwnd);
            app.release_resources();
        });
    }
    #[test]
    fn rollover_tracks_today_except_when_browsing_or_editing() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                720,
                660,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            let hwnd = create(parent, rect(0, 0, WIDTH, HEIGHT), false, true);
            let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
            let today = Local::now().date_naive();
            let yesterday = today.pred_opt().unwrap();
            for (editing, selected, expected) in [
                (false, yesterday, today),
                (
                    false,
                    yesterday.pred_opt().unwrap(),
                    yesterday.pred_opt().unwrap(),
                ),
                (true, yesterday, yesterday),
            ] {
                {
                    let mut view = cell.borrow_mut();
                    view.today = yesterday;
                    view.calendar.select(selected);
                    view.editing = editing;
                }
                layout(hwnd);
                assert_eq!(selection(hwnd).unwrap().selected, expected);
            }
            DestroyWindow(parent);
        });
    }
    #[test]
    fn hourly_forecast_switches_and_pages_without_rebuilding_calendar() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            let now = Utc::now();
            let start = now.timestamp() / 3600 * 3600;
            let fixture = serde_json::json!({"utc_offset_seconds":28800,
                "current":{"time":now.timestamp(),"temperature_2m":25,"weather_code":2,"relative_humidity_2m":68,"apparent_temperature":26,"wind_speed_10m":12},
                "hourly":{"time":(0..48).map(|i|start+i*3600).collect::<Vec<_>>(),"temperature_2m":(0..48).map(|i|24-i%8).collect::<Vec<_>>(),
                "weather_code":(0..48).map(|i|[2,0,61,3][i%4]).collect::<Vec<_>>(),"precipitation_probability":(0..48).map(|i|[0,10,75,20][i%4]).collect::<Vec<_>>()},
                "daily":{"time":["2026-11-07","2026-11-08","2026-11-09"],"temperature_2m_min":[19,20,18],"temperature_2m_max":[26,27,24],"weather_code":[2,0,61]}});
            let config = Config::default();
            let w = weather::parse(Provider::OpenMeteo, &fixture, &config.weather, now).unwrap();
            let result = Some(weather::WeatherResult {
                weather: Some(w.clone()),
                cached: false,
                fallback: false,
                attempts: vec![],
                cache_error: None,
            });
            for dark in [false, true] {
                for scale in [1., 1.5, 2.] {
                    let width = (WIDTH as f64 * scale) as i32;
                    let height = (HEIGHT as f64 * scale) as i32;
                    let parent = CreateWindowExW(
                        0,
                        wide("STATIC").as_ptr(),
                        wide("Hourly weather fixture").as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        width,
                        height,
                        null_mut(),
                        null_mut(),
                        GetModuleHandleW(null()),
                        null(),
                    );
                    let hwnd = create(parent, rect(0, 0, width, height), dark, true);
                    bind_store(
                        hwnd,
                        Rc::new(RefCell::new(organizer::Store::open(
                            &std::env::temp_dir().join(format!(
                                "litetray-hourly-unused-{}.json",
                                std::process::id()
                            )),
                        ))),
                    );
                    update(hwnd, &config, &result, false);
                    let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
                    let buttons = cell.borrow().buttons.clone();
                    assert_eq!(cell.borrow().forecast.count, 24);
                    let snapshot = |suffix: &str| {
                        if let Some(output) = std::env::var_os("LITETRAY_HOURLY_RENDER_DIR") {
                            let output = std::path::PathBuf::from(output);
                            std::fs::create_dir_all(&output).unwrap();
                            super::super::visual_checks::write_window(
                                hwnd,
                                &output.join(format!(
                                    "hourly-{}-{}-{suffix}.bmp",
                                    if dark { "dark" } else { "light" },
                                    (scale * 100.) as i32
                                )),
                            );
                        }
                    };
                    snapshot("hours");
                    for i in 1..6 {
                        SendMessageW(hwnd, WM_COMMAND, forecast::NEXT as usize, 0);
                        assert_eq!(cell.borrow().forecast.page, i);
                    }
                    SendMessageW(hwnd, WM_COMMAND, forecast::NEXT as usize, 0);
                    assert_eq!(cell.borrow().forecast.page, 5);
                    assert_eq!(
                        GetWindowLongW(GetDlgItem(hwnd, forecast::NEXT as i32), GWL_STYLE) as u32
                            & WS_VISIBLE,
                        0
                    );
                    SendMessageW(hwnd, WM_COMMAND, forecast::DAILY as usize, 0);
                    assert!(cell.borrow().forecast.daily());
                    snapshot("days");
                    SendMessageW(hwnd, WM_COMMAND, forecast::HOURLY as usize, 0);
                    assert!(!cell.borrow().forecast.daily());
                    assert_eq!(cell.borrow().forecast.page, 5);
                    assert_eq!(cell.borrow().buttons, buttons);
                    SendMessageW(hwnd, WM_COMMAND, ADD_EVENT as usize, 0);
                    for id in forecast::HOURLY..=forecast::NEXT {
                        assert_eq!(
                            GetWindowLongW(GetDlgItem(hwnd, id as i32), GWL_STYLE) as u32
                                & WS_VISIBLE,
                            0,
                            "forecast control exposed over inline editor"
                        );
                    }
                    assert!(dismiss_editor(hwnd));
                    flush_editor(hwnd);
                    let visible = |id| {
                        GetWindowLongW(GetDlgItem(hwnd, i32::from(id)), GWL_STYLE) as u32
                            & WS_VISIBLE
                            != 0
                    };
                    let mut single = result.clone();
                    single
                        .as_mut()
                        .unwrap()
                        .weather
                        .as_mut()
                        .unwrap()
                        .hourly
                        .clear();
                    update(hwnd, &config, &single, false);
                    assert!(cell.borrow().forecast.daily());
                    assert_eq!(cell.borrow().forecast.page, 0);
                    assert!(!(forecast::HOURLY..=forecast::NEXT).any(visible));
                    snapshot("daily-only");
                    update(hwnd, &config, &result, false);
                    assert!(!cell.borrow().forecast.daily());
                    SendMessageW(hwnd, WM_COMMAND, forecast::DAILY as usize, 0);
                    SetFocus(GetDlgItem(hwnd, forecast::DAILY as i32));
                    let mut hourly = result.clone();
                    let fallback = hourly.as_mut().unwrap();
                    fallback.fallback = true;
                    let data = fallback.weather.as_mut().unwrap();
                    data.provider = Provider::MetNorway;
                    data.days.clear();
                    data.feels_like_c = None;
                    for hour in &mut data.hourly {
                        hour.precipitation_probability = None;
                    }
                    update(hwnd, &config, &hourly, false);
                    assert!(!cell.borrow().forecast.daily());
                    assert!(!visible(forecast::HOURLY) && !visible(forecast::DAILY));
                    assert!(visible(forecast::NEXT));
                    assert_eq!(GetFocus(), GetDlgItem(hwnd, forecast::NEXT as i32));
                    snapshot("hourly-only");
                    for _ in 0..5 {
                        SendMessageW(hwnd, WM_COMMAND, forecast::NEXT as usize, 0);
                    }
                    assert_eq!(GetFocus(), GetDlgItem(hwnd, forecast::PREVIOUS as i32));
                    single
                        .as_mut()
                        .unwrap()
                        .weather
                        .as_mut()
                        .unwrap()
                        .days
                        .clear();
                    update(hwnd, &config, &single, false);
                    assert_eq!(cell.borrow().forecast.count, 0);
                    assert!(!(forecast::HOURLY..=forecast::NEXT).any(visible));
                    assert_eq!(GetFocus(), GetDlgItem(hwnd, REFRESH as i32));
                    snapshot("unavailable");
                    update(hwnd, &config, &result, false);
                    assert!(cell.borrow().forecast.daily());
                    assert!(visible(forecast::HOURLY) && visible(forecast::DAILY));
                    assert_eq!(cell.borrow().buttons, buttons);
                    DestroyWindow(parent);
                }
            }
            let mut state = forecast::State::default();
            state.sync(Some(&w), now);
            state.command(forecast::NEXT);
            state.sync(Some(&w), now + chrono::Duration::hours(80));
            assert_eq!(state.count, 0);
            assert_eq!(state.page, 0);
        });
    }
    #[test]
    fn solar_terms_are_visible_without_hover_and_survive_month_navigation() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Solar term calendar").as_ptr(),
                WS_POPUP,
                0,
                0,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            let hwnd = create(parent, rect(0, 0, WIDTH, HEIGHT), false, true);
            bind_holidays(hwnd, Rc::new(RefCell::new(holidays::Catalog::default())));
            let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
            let first_button = GetDlgItem(hwnd, FIRST as i32);
            let date = NaiveDate::from_ymd_opt(2026, 11, 7).unwrap();
            restore_selection(hwnd, calendar::Calendar::new(date));
            let index = cell.borrow().days.iter().position(|d| *d == date).unwrap();
            let button = GetDlgItem(hwnd, FIRST as i32 + index as i32);
            assert_eq!(day_sublabel(&cell.borrow(), index), Some("立冬"));
            assert!(window_text(button).contains("立冬"));
            assert!(selected_date_summary(&cell.borrow()).contains("立冬"));
            assert_ne!(day_sublabel(&cell.borrow(), index + 1), Some("立冬"));
            let mut config = Config::default();
            config.clock.show_lunar = false;
            config.clock.show_almanac = false;
            update(hwnd, &config, &None, false);
            assert_eq!(day_sublabel(&cell.borrow(), index), Some("立冬"));
            assert_eq!(day_sublabel(&cell.borrow(), index + 1), None);
            SendMessageW(hwnd, WM_COMMAND, NEXT as usize, 0);
            assert!(!window_text(button).contains("立冬"));
            assert_eq!(GetDlgItem(hwnd, FIRST as i32), first_button);
            let qingming = NaiveDate::from_ymd_opt(2026, 4, 5).unwrap();
            restore_selection(hwnd, calendar::Calendar::new(qingming));
            let i = cell
                .borrow()
                .days
                .iter()
                .position(|d| *d == qingming)
                .unwrap();
            assert_eq!(day_sublabel(&cell.borrow(), i), Some("清明"));
            assert_eq!(
                cell.borrow().holiday_days[i].as_ref().unwrap().badge(),
                "休"
            );
            DestroyWindow(parent);
        });
    }
    #[test]
    fn festivals_are_visible_without_lunar_labels_and_keep_colliding_names() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            for dark in [false, true] {
                for scale in [1., 1.25, 1.5, 2.] {
                    let width = (WIDTH as f64 * scale) as i32;
                    let height = (HEIGHT as f64 * scale) as i32;
                    let parent = CreateWindowExW(
                        0,
                        wide("STATIC").as_ptr(),
                        wide("Festival calendar").as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        width,
                        height,
                        null_mut(),
                        null_mut(),
                        GetModuleHandleW(null()),
                        null(),
                    );
                    let hwnd = create(parent, rect(0, 0, width, height), dark, true);
                    bind_holidays(hwnd, Rc::new(RefCell::new(holidays::Catalog::default())));
                    let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
                    let buttons = cell.borrow().buttons.clone();
                    let mut config = Config::default();
                    config.clock.show_lunar = false;
                    config.clock.show_almanac = false;
                    update(hwnd, &config, &None, false);
                    for (year, month, day, label, other) in [
                        (2026, 10, 31, "万圣节", None),
                        (2026, 12, 25, "圣诞节", None),
                        (2026, 2, 17, "春节", None),
                        (2026, 5, 10, "母亲节", None),
                        (2026, 6, 21, "夏至", Some("父亲节")),
                        (2020, 10, 1, "中秋节", Some("国庆节")),
                    ] {
                        let date = NaiveDate::from_ymd_opt(year, month, day).unwrap();
                        restore_selection(hwnd, calendar::Calendar::new(date));
                        let v = cell.borrow();
                        let i = v.days.iter().position(|d| *d == date).unwrap();
                        let name = window_text(GetDlgItem(hwnd, FIRST as i32 + i as i32));
                        assert_eq!(day_sublabel(&v, i), Some(label));
                        assert!(name.contains(label));
                        assert!(selected_date_summary(&v).contains(label));
                        if let Some(other) = other {
                            assert!(name.contains(other), "{date}: {name}");
                            assert!(selected_date_summary(&v).contains(other));
                        }
                        if month == 10 && day == 31 {
                            assert!(
                                v.holiday_days[i].is_none(),
                                "Halloween must not imply a day off"
                            );
                        }
                        if let Some(output) = std::env::var_os("LITETRAY_FESTIVAL_RENDER_DIR") {
                            let output = std::path::PathBuf::from(output);
                            std::fs::create_dir_all(&output).unwrap();
                            super::super::visual_checks::write_window(
                                hwnd,
                                &output.join(format!(
                                    "festivals-{}-{}-{date}.bmp",
                                    if dark { "dark" } else { "light" },
                                    (scale * 100.) as i32,
                                )),
                            );
                        }
                        drop(v);
                        assert_eq!(
                            cell.borrow().buttons,
                            buttons,
                            "month navigation rebuilt controls"
                        );
                    }
                    restore_selection(
                        hwnd,
                        calendar::Calendar::new(NaiveDate::from_ymd_opt(2026, 10, 31).unwrap()),
                    );
                    SendMessageW(hwnd, WM_COMMAND, NEXT as usize, 0);
                    let v = cell.borrow();
                    for (i, date) in v.days.iter().enumerate() {
                        if (date.month(), date.day()) != (10, 31) {
                            assert_ne!(day_sublabel(&v, i), Some("万圣节"));
                        }
                    }
                    drop(v);
                    config.clock.show_lunar = true;
                    update(hwnd, &config, &None, false);
                    restore_selection(
                        hwnd,
                        calendar::Calendar::new(NaiveDate::from_ymd_opt(2026, 10, 31).unwrap()),
                    );
                    if let Some(output) = std::env::var_os("LITETRAY_FESTIVAL_RENDER_DIR") {
                        super::super::visual_checks::write_window(
                            hwnd,
                            &std::path::PathBuf::from(output).join(format!(
                                "festivals-{}-{}-lunar.bmp",
                                if dark { "dark" } else { "light" },
                                (scale * 100.) as i32,
                            )),
                        );
                    }
                    DestroyWindow(parent);
                }
            }
        });
    }
    #[test]
    fn almanac_toggle_and_month_navigation_cancel_pending_hover() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Almanac calendar").as_ptr(),
                WS_POPUP,
                0,
                0,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            let hwnd = create(parent, rect(0, 0, WIDTH, HEIGHT), false, true);
            let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
            let button = GetDlgItem(hwnd, FIRST as i32);
            let selected = cell.borrow().calendar.selected;
            SendMessageW(button, WM_MOUSEMOVE, 0, 0);
            assert!(cell.borrow().almanac_hover.is_pending());
            assert_eq!(cell.borrow().calendar.selected, selected);
            let mut config = Config::default();
            config.clock.show_almanac = false;
            update(hwnd, &config, &None, false);
            assert!(!cell.borrow().almanac_hover.is_pending());
            SendMessageW(button, WM_MOUSEMOVE, 0, 0);
            assert!(!cell.borrow().almanac_hover.is_pending());
            config.clock.show_almanac = true;
            config.clock.show_lunar = false;
            update(hwnd, &config, &None, false);
            SendMessageW(button, WM_MOUSEMOVE, 0, 0);
            assert!(
                cell.borrow().almanac_hover.is_pending(),
                "almanac must be independent of date cell lunar labels"
            );
            SendMessageW(hwnd, WM_COMMAND, NEXT as usize, 0);
            assert!(!cell.borrow().almanac_hover.is_pending());
            assert_eq!(
                GetDlgItem(hwnd, FIRST as i32),
                button,
                "hover support recreated date cells"
            );
            SendMessageW(button, WM_MOUSEMOVE, 0, 0);
            SendMessageW(button, WM_LBUTTONDOWN, 0, 0);
            assert!(!cell.borrow().almanac_hover.is_pending());
            DestroyWindow(parent);
        });
    }
    unsafe fn flush_editor(hwnd: HWND) {
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(
                &mut message,
                hwnd,
                quick_agenda::CLOSED,
                quick_agenda::CLOSED,
                PM_REMOVE,
            ) != 0
            {
                DispatchMessageW(&message);
            }
        }
    }
    #[test]
    fn inline_editor_saves_six_kinds_without_opening_settings_and_preserves_drafts() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            let path = std::env::temp_dir().join(format!(
                "litetray-inline-{}-{}.json",
                std::process::id(),
                Utc::now().timestamp_nanos_opt().unwrap()
            ));
            let store = Rc::new(RefCell::new(organizer::Store::open(&path)));
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Inline fixture").as_ptr(),
                WS_POPUP,
                0,
                0,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!parent.is_null());
            let hwnd = create(parent, rect(0, 0, WIDTH, HEIGHT), false, true);
            bind_store(hwnd, store.clone());
            bind_holidays(hwnd, Rc::new(RefCell::new(holidays::Catalog::default())));
            let date = NaiveDate::from_ymd_opt(2027, 2, 14).unwrap();
            restore_selection(hwnd, calendar::Calendar::new(date));
            let original = interface::current();
            for (index, kind) in organizer::Kind::ALL.iter().enumerate() {
                let stacked = index % 2 == 0;
                interface::configure(&config::InterfaceConfig {
                    calendar_layout: if stacked {
                        config::CalendarLayout::Stacked
                    } else {
                        config::CalendarLayout::SideBySide
                    },
                    ..original.clone()
                });
                let geo = Layout::current();
                MoveWindow(hwnd, 0, 0, geo.width, geo.height, 0);
                SendMessageW(hwnd, WM_COMMAND, ADD_EVENT as usize, 0);
                let editor = panel::card(hwnd, quick_agenda::ID);
                assert!(!editor.is_null());
                assert!(editing(hwnd));
                let title = widgets::field_box(GetDlgItem(editor, 4610), editor);
                let notes = widgets::field_box(GetDlgItem(editor, 4615), editor);
                let expected = if stacked {
                    (20, geo.width - 20)
                } else {
                    (18, 306)
                };
                assert_eq!((title.left, title.right), expected);
                assert_eq!((notes.left, notes.right), expected);
                set_text(GetDlgItem(editor, 4610), &format!("{}回归", kind.label()));
                set_text(GetDlgItem(editor, 4615), "备注不得因类型或主题切换丢失");
                SendMessageW(editor, WM_COMMAND, 4600 + index, 0);
                let title = GetDlgItem(editor, 4610);
                refresh_theme(hwnd, true);
                refresh_theme(hwnd, false);
                assert_eq!(GetDlgItem(editor, 4610), title);
                assert_eq!(window_text(title), format!("{}回归", kind.label()));
                // These windows never leave the hidden test surface.
                assert_eq!(IsWindowVisible(parent), 0);
                SendMessageW(editor, WM_COMMAND, 4620, 0);
                flush_editor(hwnd);
                assert!(!editing(hwnd));
                assert_eq!(store.borrow().data.entries.len(), index + 1);
                let saved = organizer::Store::open(&path);
                let entry = &saved.data.entries[index];
                assert_eq!(entry.kind, *kind);
                assert_eq!(entry.date, date);
                assert!(entry.notes.contains("不得"));
                if matches!(
                    kind,
                    organizer::Kind::Birthday | organizer::Kind::Anniversary
                ) {
                    assert_eq!(entry.repeat, organizer::Repeat::Yearly);
                }
            }
            interface::configure(&original);
            let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
            assert_eq!(cell.borrow().entry_count, 6);
            SendMessageW(hwnd, WM_COMMAND, LATER as usize, 0);
            assert_eq!(cell.borrow().entry_offset, 3);
            let edited_id = cell.borrow().entries[0].0;
            SendMessageW(hwnd, WM_COMMAND, FIRST_ENTRY as usize, 0);
            let editor = panel::card(hwnd, quick_agenda::ID);
            set_text(GetDlgItem(editor, 4610), "弹层内修改");
            let target = date.succ_opt().unwrap();
            let index = cell
                .borrow()
                .days
                .iter()
                .position(|d| *d == target)
                .unwrap();
            SendMessageW(hwnd, WM_COMMAND, (FIRST + index as u16) as usize, 0);
            assert_eq!(window_text(GetDlgItem(editor, 4611)), target.to_string());
            set_text(GetDlgItem(editor, 4612), "25:90");
            SendMessageW(editor, WM_COMMAND, 4620, 0);
            flush_editor(hwnd);
            assert!(
                editing(hwnd),
                "invalid input must keep the editor and draft"
            );
            assert!(
                !store
                    .borrow()
                    .data
                    .entries
                    .iter()
                    .any(|e| e.title == "弹层内修改")
            );
            set_text(GetDlgItem(editor, 4612), "10:30");
            SendMessageW(editor, WM_COMMAND, 4620, 0);
            flush_editor(hwnd);
            let changed = store
                .borrow()
                .data
                .entries
                .iter()
                .find(|e| e.id == edited_id)
                .unwrap()
                .clone();
            assert_eq!(changed.title, "弹层内修改");
            assert_eq!(changed.date, target);
            edit(hwnd, Some(edited_id));
            SendMessageW(editor, WM_COMMAND, 4621, 0);
            assert!(
                store
                    .borrow()
                    .data
                    .entries
                    .iter()
                    .any(|e| e.id == edited_id),
                "first delete click only arms confirmation"
            );
            SendMessageW(editor, WM_COMMAND, 4621, 0);
            flush_editor(hwnd);
            assert!(
                !store
                    .borrow()
                    .data
                    .entries
                    .iter()
                    .any(|e| e.id == edited_id)
            );
            let mut message: MSG = std::mem::zeroed();
            assert_eq!(
                PeekMessageW(
                    &mut message,
                    parent,
                    agenda::OPEN_DATE,
                    agenda::OPEN_ENTRY,
                    PM_REMOVE
                ),
                0,
                "quick editing must not launch the full organizer"
            );
            assert_eq!(IsWindowVisible(parent), 0);
            DestroyWindow(parent);
            super::super::visual_checks::assert_external_foreground();
            std::fs::remove_file(path).unwrap();
        });
    }

    #[test]
    #[ignore = "Renders inline editor with hidden native controls"]
    fn render_inline_editor_artifacts() {
        let output = std::path::PathBuf::from(std::env::var_os("LITETRAY_RENDER_DIR").unwrap());
        std::fs::create_dir_all(&output).unwrap();
        unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            let original = interface::current();
            for layout in [
                config::CalendarLayout::SideBySide,
                config::CalendarLayout::Stacked,
            ] {
                interface::configure(&config::InterfaceConfig {
                    calendar_layout: layout,
                    ..original.clone()
                });
                let geo = Layout::current();
                for (dark, factor) in [(false, 1.), (true, 1.25), (true, 1.5), (false, 2.)] {
                    let s = |n: i32| (n as f64 * factor).round() as i32;
                    let parent = CreateWindowExW(
                        0,
                        wide("STATIC").as_ptr(),
                        wide("Inline render").as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        s(geo.width),
                        s(geo.height),
                        null_mut(),
                        null_mut(),
                        GetModuleHandleW(null()),
                        null(),
                    );
                    let hwnd = create(parent, rect(0, 0, s(geo.width), s(geo.height)), dark, true);
                    let date = NaiveDate::from_ymd_opt(2027, 2, 14).unwrap();
                    restore_selection(hwnd, calendar::Calendar::new(date));
                    let store = Rc::new(RefCell::new(organizer::Store::open(
                        &output.join("unused-inline.json"),
                    )));
                    for (kind, title) in [
                        (organizer::Kind::Todo, "整理本周计划"),
                        (organizer::Kind::Event, "和家人一起吃晚饭"),
                    ] {
                        let mut entry = organizer::Entry::new(kind, date);
                        entry.title = title.into();
                        store.borrow_mut().data.put(entry).unwrap();
                    }
                    bind_store(hwnd, store);
                    bind_holidays(hwnd, Rc::new(RefCell::new(holidays::Catalog::default())));
                    edit(hwnd, None);
                    let editor = panel::card(hwnd, quick_agenda::ID);
                    set_text(GetDlgItem(editor, 4610), "整理下周的工作计划");
                    set_text(GetDlgItem(editor, 4612), "09:30");
                    set_text(
                        GetDlgItem(editor, 4615),
                        "列出三个重要目标，留出专注的时间。",
                    );
                    let mut bounds = RECT::default();
                    GetClientRect(editor, &mut bounds);
                    assert_eq!(
                        bounds.right,
                        s(if geo.stacked {
                            geo.width
                        } else {
                            quick_agenda::WIDTH
                        })
                    );
                    let mut title = RECT::default();
                    GetWindowRect(GetDlgItem(editor, 4610), &mut title);
                    assert!(title.right - title.left >= bounds.right - s(40));
                    let mut child = GetWindow(editor, GW_CHILD);
                    while !child.is_null() {
                        let mut b: RECT = std::mem::zeroed();
                        GetWindowRect(child, &mut b);
                        MapWindowPoints(null_mut(), editor, &mut b as *mut RECT as *mut POINT, 2);
                        let mut client: RECT = std::mem::zeroed();
                        GetClientRect(editor, &mut client);
                        assert!(
                            b.left >= 0
                                && b.top >= 0
                                && b.right <= client.right + 1
                                && b.bottom <= client.bottom + 1,
                            "editor control outside bounds: {}",
                            GetDlgCtrlID(child)
                        );
                        child = GetWindow(child, GW_HWNDNEXT);
                    }
                    super::super::visual_checks::write_window(
                        hwnd,
                        &output.join(format!(
                            "panel-{layout:?}-{}-{}-editor.bmp",
                            if dark { "dark" } else { "light" },
                            (factor * 100.) as u32
                        )),
                    );
                    DestroyWindow(parent);
                }
            }
            interface::configure(&original);
            super::super::visual_checks::assert_external_foreground();
        }
    }

    #[test]
    fn extended_break_days_show_the_lunar_date_beside_the_rest_badge() {
        let mut view = View::new(false, true);
        let first = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        view.calendar = calendar::Calendar::new(first);
        view.refresh_dates();
        let holidays = holidays::Catalog::default();
        view.holiday_days = view
            .days
            .iter()
            .map(|date| holidays.day(*date).cloned())
            .collect();
        let index = view.days.iter().position(|d| *d == first).unwrap();
        assert_eq!(day_sublabel(&view, index), Some("元旦"));
        for day in [index + 1, index + 2] {
            assert_eq!(view.holiday_days[day].as_ref().unwrap().badge(), "休");
            assert_eq!(
                day_sublabel(&view, day),
                Some(view.lunar_labels[day].as_str())
            );
        }
        view.lunar = false;
        assert_eq!(day_sublabel(&view, index + 1), None);
    }

    #[test]
    fn holiday_updates_keep_native_dates_without_source_button() {
        super::super::visual_checks::on_isolated_desktop(|| unsafe {
            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Holiday regression").as_ptr(),
                WS_POPUP,
                0,
                0,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!parent.is_null());
            let hwnd = create(parent, rect(0, 0, WIDTH, HEIGHT), false, true);
            let date = NaiveDate::from_ymd_opt(2027, 2, 14).unwrap();
            restore_selection(hwnd, calendar::Calendar::new(date));
            let catalog = Rc::new(RefCell::new(holidays::Catalog::default()));
            bind_holidays(hwnd, catalog.clone());
            let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
            let before = cell.borrow().buttons.clone();
            let fonts = cell.borrow().fonts;
            let index = cell.borrow().days.iter().position(|d| *d == date).unwrap();
            let selected = GetDlgItem(hwnd, (FIRST + index as u16) as i32);
            assert!(window_text(selected).contains("春节 · 调休补班"));
            let mut config = Config::default();
            config.clock.show_lunar = false;
            update(hwnd, &config, &None, false);
            assert_eq!(
                cell.borrow().holiday_days[index].as_ref().unwrap().badge(),
                "班"
            );
            let mut data = catalog.borrow().seed(2027).unwrap();
            data.days.iter_mut().find(|d| d.date == date).unwrap().off = true;
            catalog.borrow_mut().apply(
                2027,
                holidays::Outcome {
                    data: Some(data),
                    next_check: Utc::now(),
                    note: "更新回归".into(),
                },
            );
            RedrawWindow(
                hwnd,
                null(),
                null_mut(),
                RDW_VALIDATE | RDW_NOERASE | RDW_ALLCHILDREN,
            );
            update(hwnd, &config, &None, false);
            assert!(window_text(selected).contains("春节 · 放假"));
            assert_eq!(cell.borrow().calendar.selected, date);
            assert_eq!(
                cell.borrow().buttons,
                before,
                "download must not recreate the calendar"
            );
            assert_eq!(cell.borrow().fonts, fonts);
            let mut region: RECT = std::mem::zeroed();
            let dirty = (FIRST..FIRST + 42)
                .filter(|id| GetUpdateRect(GetDlgItem(hwnd, *id as i32), &mut region, 0) != 0)
                .count();
            // Hidden controls may consume their update region synchronously
            // when SetWindowText changes the accessible date description.
            assert!(
                dirty <= 1,
                "unrelated holiday dates were invalidated: {dirty}"
            );
            assert!(
                GetDlgItem(hwnd, 1105).is_null(),
                "source links must not crowd the calendar toolbar"
            );
            assert_eq!(IsWindowVisible(parent), 0);
            DestroyWindow(parent);
            super::super::visual_checks::assert_external_foreground();
        });
    }

    unsafe extern "system" fn count_destroyed(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        data: usize,
    ) -> LRESULT {
        unsafe {
            if msg == WM_NCDESTROY {
                let count = &*(data as *const Cell<usize>);
                count.set(count.get() + 1);
                RemoveWindowSubclass(hwnd, Some(count_destroyed), id);
            }
            DefSubclassProc(hwnd, msg, w, l)
        }
    }

    #[test]
    fn changing_date_preserves_calendar_controls_and_weather() {
        // Each Rust test has its own STA thread. WinRT's process-wide factory
        // cache can outlive an exited apartment; use the same fresh-process,
        // non-input desktop harness as the other native window tests.
        super::super::visual_checks::on_isolated_desktop(|| {
            for dark in [false, true] {
                for flyout in [false, true] {
                    unsafe {
                        check_date_repaints(dark, flyout);
                    }
                }
            }
        });
    }

    unsafe fn check_date_repaints(dark: bool, flyout: bool) {
        unsafe {
            let _ = RoInitialize(RO_INIT_SINGLETHREADED);

            let parent = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Calendar repaint regression").as_ptr(),
                WS_POPUP,
                0,
                0,
                WIDTH,
                HEIGHT,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!parent.is_null());
            let hwnd = create(parent, rect(0, 0, WIDTH, HEIGHT), dark, flyout);
            let date = NaiveDate::from_ymd_opt(2026, 11, 7).unwrap();
            restore_selection(hwnd, calendar::Calendar::new(date));
            let store = Rc::new(RefCell::new(organizer::Store::open(
                &std::env::temp_dir().join(format!(
                    "litetray-calendar-{}-{}.json",
                    std::process::id(),
                    Utc::now().timestamp_nanos_opt().unwrap()
                )),
            )));
            let mut entry = organizer::Entry::new(organizer::Kind::Event, date.succ_opt().unwrap());
            entry.title = "Date-switch regression fixture".into();
            store.borrow_mut().data.put(entry).unwrap();
            bind_store(hwnd, store);
            bind_holidays(hwnd, Rc::new(RefCell::new(holidays::Catalog::default())));
            update(hwnd, &Config::default(), &None, false);
            let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>);
            let before = cell.borrow().buttons.clone();
            let fonts = cell.borrow().fonts;
            let destroyed = Cell::new(0usize);
            for child in &before {
                SetWindowSubclass(
                    *child,
                    Some(count_destroyed),
                    91,
                    &destroyed as *const _ as usize,
                );
            }
            RedrawWindow(
                hwnd,
                null(),
                null_mut(),
                RDW_VALIDATE | RDW_NOERASE | RDW_ALLCHILDREN,
            );
            let index = cell
                .borrow()
                .days
                .iter()
                .position(|d| *d == date.succ_opt().unwrap())
                .unwrap();
            SendMessageW(
                GetDlgItem(hwnd, (FIRST + index as u16) as i32),
                BM_CLICK,
                0,
                0,
            );
            let selected = cell.borrow().calendar.selected;
            let destroyed_on_selection = destroyed.get();
            let mut region: RECT = std::mem::zeroed();
            let weather_invalidated =
                GetUpdateRect(GetDlgItem(hwnd, REFRESH as i32), &mut region, 0) != 0;
            let dirty_dates = (FIRST..FIRST + 42)
                .filter(|id| GetUpdateRect(GetDlgItem(hwnd, *id as i32), &mut region, 0) != 0)
                .count();
            let damaged = CreateRectRgn(0, 0, 0, 0);
            GetUpdateRgn(hwnd, damaged, 0);
            let weather_damaged = PtInRegion(damaged, 500, 300) != 0;
            DeleteObject(damaged);
            assert_eq!(
                cell.borrow().entries.len(),
                1,
                "selected-day agenda must still update"
            );
            // Repeated clicks, keyboard arrows across a year, month navigation,
            // returning to today, and clock ticks all keep native objects alive.
            for n in 0..60 {
                let target = if n % 2 == 0 {
                    date
                } else {
                    date.succ_opt().unwrap()
                };
                let index = cell
                    .borrow()
                    .days
                    .iter()
                    .position(|d| *d == target)
                    .unwrap();
                SendMessageW(
                    GetDlgItem(hwnd, (FIRST + index as u16) as i32),
                    BM_CLICK,
                    0,
                    0,
                );
            }
            restore_selection(
                hwnd,
                calendar::Calendar::new(NaiveDate::from_ymd_opt(2026, 12, 31).unwrap()),
            );
            let index = cell
                .borrow()
                .days
                .iter()
                .position(|d| *d == NaiveDate::from_ymd_opt(2026, 12, 31).unwrap())
                .unwrap();
            SendMessageW(
                GetDlgItem(hwnd, (FIRST + index as u16) as i32),
                WM_KEYDOWN,
                VK_RIGHT as usize,
                0,
            );
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, hwnd, SELECT_DAY, SELECT_DAY, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
            assert_eq!(
                cell.borrow().calendar.selected,
                NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
            );
            SendMessageW(GetDlgItem(hwnd, PREV as i32), BM_CLICK, 0, 0);
            assert_eq!(
                cell.borrow().calendar.month,
                NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
            );
            SendMessageW(GetDlgItem(hwnd, NEXT as i32), BM_CLICK, 0, 0);
            SendMessageW(GetDlgItem(hwnd, TODAY as i32), BM_CLICK, 0, 0);
            assert_eq!(cell.borrow().calendar.selected, Local::now().date_naive());
            RedrawWindow(
                hwnd,
                null(),
                null_mut(),
                RDW_VALIDATE | RDW_NOERASE | RDW_ALLCHILDREN,
            );
            update(hwnd, &Config::default(), &None, false);
            let dirty_after_tick = (FIRST..FIRST + 42)
                .any(|id| GetUpdateRect(GetDlgItem(hwnd, id as i32), &mut region, 0) != 0);
            let destroyed_after_all = destroyed.get();
            assert_eq!(cell.borrow().fonts, fonts, "date switches must reuse fonts");
            assert_eq!(
                cell.borrow().buttons,
                before,
                "date switches must preserve all native button identities"
            );
            for child in &before {
                RemoveWindowSubclass(*child, Some(count_destroyed), 91);
            }
            DestroyWindow(parent);
            super::super::visual_checks::assert_external_foreground();
            assert_eq!(selected, date.succ_opt().unwrap());
            assert_eq!(
                destroyed_on_selection, 0,
                "a date click destroyed native calendar controls, exposing the whole background between frames"
            );
            assert_eq!(
                destroyed_after_all, 0,
                "calendar navigation rebuilt native controls"
            );
            assert!(
                dirty_dates <= 2,
                "same-month selection repainted {dirty_dates} date cells"
            );
            assert!(
                !weather_invalidated,
                "a date click invalidated the unrelated weather control"
            );
            assert!(
                !weather_damaged,
                "a date click invalidated the weather background"
            );
            assert!(!dirty_after_tick, "clock tick repainted calendar cells");
        }
    }

    #[test]
    #[ignore = "Generates offscreen panel artifacts; set LITETRAY_RENDER_DIR"]
    fn render_panel_artifacts() {
        let output = std::env::var_os("LITETRAY_RENDER_DIR").expect("explicit output directory");
        let output = std::path::PathBuf::from(output);
        std::fs::create_dir_all(&output).unwrap();
        for (dark, factor, empty) in [
            (false, 1., false),
            (true, 1., false),
            (false, 1.5, false),
            (true, 2., false),
            (false, 1., true),
            (true, 1., true),
        ] {
            unsafe {
                let _ = RoInitialize(RO_INIT_SINGLETHREADED);
                let s = |n: i32| (n as f64 * factor).round() as i32;
                let today = Local::now().date_naive();
                let calendar = calendar::Calendar::new(if empty {
                    NaiveDate::from_ymd_opt(2026, 10, 1).unwrap()
                } else {
                    NaiveDate::from_ymd_opt(2027, 2, 14).unwrap()
                });
                let holidays = holidays::Catalog::default();
                let now = Utc::now();
                let mut v = View {
                    home_bounds: RECT::default(),
                    sample_layout: None,
                    calendar,
                    displayed: Some(calendar),
                    today,
                    days: calendar.grid(),
                    buttons: vec![],
                    city: "示例 · 深圳".into(),
                    enabled: true,
                    busy: false,
                    feedback: Feedback::Idle,
                    lunar: true,
                    history: Default::default(),
                    almanac: true,
                    almanac_hover: Default::default(),
                    seconds: true,
                    flyout: true,
                    detached: false,
                    dark,
                    factor,
                    store: None,
                    revision: 0,
                    entry_count: if empty { 0 } else { 2 },
                    entry_offset: 0,
                    editor: null_mut(),
                    editing: false,
                    tips: None,
                    detail_tips: None,
                    holiday_days: calendar
                        .grid()
                        .iter()
                        .map(|d| holidays.day(*d).cloned())
                        .collect(),
                    holiday_status: holidays.status(calendar.month.year()),
                    holiday_revision: holidays.revision,
                    holidays: Some(Rc::new(RefCell::new(holidays))),
                    lunar_labels: calendar
                        .grid()
                        .iter()
                        .map(|d| lunar::for_date(*d).map(|l| l.short).unwrap_or_default())
                        .collect(),
                    solar_terms: calendar
                        .grid()
                        .iter()
                        .map(|d| solar_terms::on_date(*d))
                        .collect(),
                    festivals: calendar
                        .grid()
                        .iter()
                        .map(|d| festivals::on_date(*d))
                        .collect(),
                    markers: calendar
                        .grid()
                        .iter()
                        .map(|d| !empty && (*d == calendar.selected || d.day() == 6))
                        .collect(),
                    entries: if empty {
                        vec![]
                    } else {
                        vec![
                            (1, "阅读半小时".into(), "19:30 · 待办".into()),
                            (2, "家人的生日".into(), "全天 · 生日".into()),
                        ]
                    },
                    fonts: [
                        make_font(s(14), 400, &design::font_face()),
                        make_font(s(12), 400, &design::font_face()),
                        make_font(s(19), 600, &design::font_face()),
                        make_font(s(44), 400, "Segoe UI"),
                        make_font(s(15), 600, &design::font_face()),
                    ],
                    weather: (!empty).then(|| weather::WeatherResult {
                        weather: Some(weather::Weather {
                            provider: Provider::OpenMeteo,
                            city: "示例 · 深圳".into(),
                            latitude: 22.6,
                            longitude: 114.,
                            data_at: now,
                            fetched_at: now,
                            temperature_c: 25.,
                            feels_like_c: Some(26.),
                            humidity_percent: Some(68.),
                            wind_kmh: Some(12.),
                            wind_degrees: Some(135.),
                            pressure_hpa: Some(1013.),
                            visibility_km: None,
                            description: "多云".into(),
                            kind: "界面验证示例".into(),
                            days: (0..3)
                                .map(|i| weather::DailyForecast {
                                    date: (today + chrono::Duration::days(i)).to_string(),
                                    low_c: 22. - i as f64,
                                    high_c: 28. - i as f64,
                                    description: ["多云", "晴间多云", "小雨"][i as usize].into(),
                                })
                                .collect(),
                            hourly: vec![],
                        }),
                        cached: false,
                        fallback: false,
                        attempts: vec![],
                        cache_error: None,
                    }),
                    forecast: Default::default(),
                };
                v.forecast
                    .sync(v.weather.as_ref().and_then(|r| r.weather.as_ref()), now);
                let width = s(WIDTH);
                let height = s(HEIGHT);
                let dc = CreateCompatibleDC(null_mut());
                assert!(!dc.is_null());
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                assert!(!bitmap.is_null() && !bits.is_null());
                let old = SelectObject(dc, bitmap);
                render(dc, rect(0, 0, width, height), &v);
                for button in button_specs(&v).into_iter().filter(|b| b.visible) {
                    assert!(
                        button.rect.left >= 0
                            && button.rect.top >= 0
                            && button.rect.right <= width
                            && button.rect.bottom <= height,
                        "button outside panel: {}",
                        button.name
                    );
                    draw_button(
                        &v,
                        &DRAWITEMSTRUCT {
                            CtlType: ODT_BUTTON,
                            CtlID: button.id as u32,
                            hDC: dc,
                            rcItem: button.rect,
                            ..std::mem::zeroed()
                        },
                    );
                }
                GdiFlush();
                let length = (width * height * 4) as usize;
                let mut bmp = Vec::with_capacity(54 + length);
                bmp.extend_from_slice(b"BM");
                bmp.extend_from_slice(&((54 + length) as u32).to_le_bytes());
                bmp.extend_from_slice(&[0; 4]);
                bmp.extend_from_slice(&54u32.to_le_bytes());
                bmp.extend_from_slice(&40u32.to_le_bytes());
                bmp.extend_from_slice(&width.to_le_bytes());
                bmp.extend_from_slice(&(-height).to_le_bytes());
                bmp.extend_from_slice(&1u16.to_le_bytes());
                bmp.extend_from_slice(&32u16.to_le_bytes());
                bmp.extend_from_slice(&[0; 24]);
                bmp.extend_from_slice(std::slice::from_raw_parts(bits.cast::<u8>(), length));
                let path = output.join(format!(
                    "panel-{}-{}-{}.bmp",
                    if dark { "dark" } else { "light" },
                    (factor * 100.) as u32,
                    if empty { "empty" } else { "sample" }
                ));
                std::fs::write(&path, bmp).unwrap();
                SelectObject(dc, old);
                DeleteObject(bitmap);
                DeleteDC(dc);
                println!("{}", path.display());
            }
        }
    }
}
