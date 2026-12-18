//! In-card forecast pages. Controls remain alive when switching; no page
//! rebuild or network request is needed to browse the downloaded hours.
use super::*;
use chrono::{DateTime, Utc};
use design::{Theme, rect, text};
pub(super) const HOURLY: u16 = 1120;
pub(super) const DAILY: u16 = 1121;
pub(super) const PREVIOUS: u16 = 1122;
pub(super) const NEXT: u16 = 1123;
pub(super) const PER_PAGE: usize = 4;
#[derive(Default)]
pub(super) struct State {
    prefer_daily: bool,
    has_days: bool,
    pub page: usize,
    pub count: usize,
    first: Option<DateTime<Utc>>,
}
impl State {
    pub fn sync(&mut self, weather: Option<&weather::Weather>, now: DateTime<Utc>) -> bool {
        let hours = weather.map(|w| w.upcoming_hours(now)).unwrap_or_default();
        let first = hours.first().map(|h| h.at);
        let before = (self.count, self.first, self.page, self.has_days);
        self.has_days = weather.is_some_and(|w| !w.days.is_empty());
        self.count = hours.len();
        self.first = first;
        self.page = self.page.min(self.count.saturating_sub(1) / PER_PAGE);
        before != (self.count, self.first, self.page, self.has_days)
    }
    pub fn has_tabs(&self) -> bool {
        self.has_days && self.count > 0
    }
    pub fn daily(&self) -> bool {
        self.has_days && (self.prefer_daily || self.count == 0)
    }
    pub fn command(&mut self, id: u16) {
        match id {
            HOURLY | DAILY if self.has_tabs() => self.prefer_daily = id == DAILY,
            PREVIOUS => self.page = self.page.saturating_sub(1),
            NEXT => self.page = (self.page + 1).min(self.count.saturating_sub(1) / PER_PAGE),
            _ => {}
        }
    }
    pub fn selected(&self, id: u16) -> bool {
        (id == DAILY) == self.daily()
    }
    pub unsafe fn render(
        &self,
        dc: HDC,
        w: &weather::Weather,
        now: DateTime<Utc>,
        fonts: [HFONT; 5],
        dark: bool,
        bounds: windows_sys::Win32::Foundation::RECT,
    ) {
        unsafe {
            let factor = f64::from(bounds.bottom - bounds.top) / 184.0;
            let width = (f64::from(bounds.right - bounds.left) / factor).round() as i32;
            let column = width / PER_PAGE as i32;
            let s = |n: i32| (n as f64 * factor).round() as i32;
            let r = |x, y, width, height| {
                rect(
                    bounds.left + s(x - 400),
                    bounds.top + s(y - 288),
                    s(width),
                    s(height),
                )
            };
            let t = Theme::new(dark);
            if !self.has_tabs() && (self.has_days || self.count > 0) {
                let label = if self.daily() {
                    "三日预报"
                } else {
                    "逐小时预报"
                };
                text(
                    dc,
                    tr(label),
                    r(402, 288, width - 84, 30),
                    fonts[0],
                    if interface::code() {
                        t.secondary()
                    } else {
                        t.text
                    },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            if self.daily() {
                for (i, day) in w.days.iter().take(3).enumerate() {
                    let y = 334 + i as i32 * 38;
                    let label = chrono::NaiveDate::parse_from_str(&day.date, "%Y-%m-%d")
                        .ok()
                        .map(|d| d.format("%-m/%-d").to_string())
                        .unwrap_or_default();
                    text(
                        dc,
                        &label,
                        r(402, y, 48, 24),
                        fonts[1],
                        t.muted,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
                    );
                    weather_icons::condition(dc, r(452, y + 2, 20, 20), t, &day.description);
                    text(
                        dc,
                        tr(&day.description),
                        r(480, y, width - 174, 24),
                        fonts[1],
                        t.text,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    text(
                        dc,
                        &format!("{:.0}° / {:.0}°", day.low_c, day.high_c),
                        r(400 + width - 88, y, 86, 24),
                        fonts[1],
                        t.text,
                        DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
                    );
                }
                return;
            }
            let hours = w.upcoming_hours(now);
            let page = self.page.min(hours.len().saturating_sub(1) / PER_PAGE);
            let shown: Vec<_> = hours.iter().skip(page * PER_PAGE).take(PER_PAGE).collect();
            if shown.is_empty() {
                text(
                    dc,
                    tr("暂无预报数据"),
                    r(402, 340, width - 4, 60),
                    fonts[1],
                    t.muted,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                return;
            }
            let compact = shown.iter().any(|hour| {
                typography::line_width(tr(&hour.description), fonts[1])
                    .is_some_and(|width| width > s(column - 5))
            });
            let has_rain = shown
                .iter()
                .any(|hour| hour.precipitation_probability.is_some());
            for (i, hour) in shown.iter().enumerate() {
                let x = 400 + i as i32 * column;
                let middle = x + (column - 4) / 2;
                let center = |value: &str, y, height, font, color| {
                    text(
                        dc,
                        value,
                        r(x, y, column - 4, height),
                        fonts[font],
                        color,
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    )
                };
                center(
                    &hour.at.with_timezone(&Local).format("%H:%M").to_string(),
                    330,
                    22,
                    1,
                    t.muted,
                );
                weather_icons::condition(
                    dc,
                    if compact && !has_rain {
                        r(middle - 18, 362, 36, 36)
                    } else if compact {
                        r(middle - 14, 360, 28, 28)
                    } else if has_rain {
                        r(middle - 11, 354, 22, 22)
                    } else {
                        r(middle - 15, 356, 30, 30)
                    },
                    t,
                    &hour.description,
                );
                if !compact {
                    center(
                        tr(&hour.description),
                        if has_rain { 378 } else { 389 },
                        20,
                        1,
                        t.text,
                    );
                }
                center(
                    &format!("{:.0}°", hour.temperature_c),
                    if has_rain { 398 } else { 411 },
                    26,
                    2,
                    t.text,
                );
                if let Some(chance) = hour.precipitation_probability {
                    let value = format!("{chance:.0}%");
                    let w = typography::line_width(&value, fonts[1]).unwrap_or(s(28));
                    let left = bounds.left + s(middle - 400) - (s(15) + w) / 2;
                    let top = bounds.top + s(427 - 288);
                    let color = if chance >= 50. {
                        t.secondary()
                    } else {
                        t.muted
                    };
                    icons::draw(
                        dc,
                        icons::Icon::Drop,
                        rect(left, top + s(4), s(12), s(12)),
                        color,
                        t.surface,
                    );
                    text(
                        dc,
                        &value,
                        rect(left + s(15), top, w + s(3), s(20)),
                        fonts[1],
                        color,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
                    );
                } else if has_rain {
                    center("—", 427, 20, 1, t.muted);
                }
            }
            let first = shown.first().unwrap().at.with_timezone(&Local);
            let last = shown.last().unwrap().at.with_timezone(&Local);
            let date = if first.date_naive() == last.date_naive() {
                first.format("%-m/%-d").to_string()
            } else {
                format!("{}–{}", first.format("%-m/%-d"), last.format("%-m/%-d"))
            };
            text(
                dc,
                &format!(
                    "{date} · {} · {}/{}",
                    tr("本机时间"),
                    page + 1,
                    hours.len().div_ceil(PER_PAGE)
                ),
                r(400, 453, width - 4, 20),
                fonts[1],
                t.muted,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
        }
    }
}
