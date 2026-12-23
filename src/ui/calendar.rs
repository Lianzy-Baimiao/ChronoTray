use chrono::{Datelike, Days, Duration, Months, NaiveDate};

pub(super) fn calendar_span(start: NaiveDate, end: NaiveDate) -> (u32, u32, u32) {
    if end <= start {
        return (0, 0, 0);
    }
    let mut total_months = ((end.year() - start.year()) * 12
        + (end.month() as i32 - start.month() as i32))
        .max(0) as u32;
    while total_months > 0
        && start
            .checked_add_months(Months::new(total_months))
            .is_none_or(|d| d > end)
    {
        total_months -= 1;
    }
    let anchor = start
        .checked_add_months(Months::new(total_months))
        .unwrap_or(start);
    let days = (end - anchor).num_days().max(0) as u32;
    (total_months / 12, total_months % 12, days)
}

pub(super) fn relative_days_label(target: NaiveDate, today: NaiveDate) -> String {
    let delta = (target - today).num_days();
    if chronotray::i18n::english() {
        match delta {
            0 => "Today".into(),
            1 => "In 1 day".into(),
            d if d > 1 => format!("In {d} days"),
            -1 => "1 day ago".into(),
            d => format!("{} days ago", d.unsigned_abs()),
        }
    } else {
        match delta {
            0 => "今天".into(),
            d if d > 0 => format!("还有 {d} 天"),
            d => format!("已过去 {} 天", d.unsigned_abs()),
        }
    }
}

pub(super) fn relative_days_tooltip(target: NaiveDate, today: NaiveDate) -> Option<String> {
    let (start, end) = if target >= today {
        (today, target)
    } else {
        (target, today)
    };
    let (years, months, _) = calendar_span(start, end);
    (years > 0 || months > 0).then(|| relative_days_detail(target, today))
}

pub(super) fn relative_days_detail(target: NaiveDate, today: NaiveDate) -> String {
    let delta = (target - today).num_days();
    let english = chronotray::i18n::english();
    if delta == 0 {
        return if english { "Today" } else { "今天" }.into();
    }
    let (start, end) = if delta > 0 {
        (today, target)
    } else {
        (target, today)
    };
    let (years, months, days) = calendar_span(start, end);
    let abs_days = delta.unsigned_abs();
    let breakdown = if years > 0 || months > 0 {
        let mut parts = Vec::with_capacity(3);
        if english {
            if years > 0 {
                parts.push(format!("{years}y"));
            }
            if months > 0 {
                parts.push(format!("{months}mo"));
            }
            if days > 0 {
                parts.push(format!("{days}d"));
            }
            Some(parts.join(" "))
        } else {
            if years > 0 {
                parts.push(format!("{years}年"));
            }
            if months > 0 {
                parts.push(format!("{months}个月"));
            }
            if days > 0 {
                parts.push(format!("{days}天"));
            }
            Some(parts.concat())
        }
    } else {
        None
    };
    if english {
        let base = if delta > 0 {
            if abs_days == 1 {
                "1 day from today".into()
            } else {
                format!("In {abs_days} days")
            }
        } else if abs_days == 1 {
            "1 day ago".into()
        } else {
            format!("{abs_days} days ago")
        };
        match breakdown {
            Some(span) => format!("{base} ({span})"),
            None => base,
        }
    } else {
        let base = if delta > 0 {
            format!("距离今天还有 {abs_days} 天")
        } else {
            format!("距离今天已过去 {abs_days} 天")
        };
        match breakdown {
            Some(span) => format!("{base}（{span}）"),
            None => base,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Calendar {
    pub month: NaiveDate,
    pub selected: NaiveDate,
}
impl Calendar {
    pub fn new(today: NaiveDate) -> Self {
        Self {
            month: today.with_day(1).unwrap(),
            selected: today,
        }
    }
    pub fn grid(&self) -> Vec<NaiveDate> {
        let start = self.month - Days::new(self.month.weekday().num_days_from_monday() as u64);
        (0..42).map(|i| start + Days::new(i)).collect()
    }
    pub fn select(&mut self, date: NaiveDate) {
        if (1601..=9999).contains(&date.year()) {
            self.month = date.with_day(1).unwrap();
            self.selected = date;
        }
    }
    pub fn move_days(&mut self, delta: i64) {
        if let Some(date) = self.selected.checked_add_signed(Duration::days(delta)) {
            self.select(date);
        }
    }
    pub fn move_month(&mut self, next: bool) {
        let month = if next {
            self.month.checked_add_months(Months::new(1))
        } else {
            self.month.checked_sub_months(Months::new(1))
        };
        if let Some(month) = month {
            self.select(month);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_grid_and_keyboard_cross_leap_and_year_boundaries() {
        let mut c = Calendar::new(NaiveDate::from_ymd_opt(2024, 2, 28).unwrap());
        let grid = c.grid();
        assert_eq!(grid.len(), 42);
        assert_eq!(grid[0].weekday(), chrono::Weekday::Mon);
        assert!(grid.contains(&NaiveDate::from_ymd_opt(2024, 2, 29).unwrap()));
        c.move_days(1);
        assert_eq!(c.selected.day(), 29);
        c.move_days(1);
        assert_eq!((c.month.month(), c.selected.day()), (3, 1));
        c.select(NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
        c.move_days(1);
        assert_eq!(c.selected, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
        c.move_month(false);
        assert_eq!(c.month, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        c.select(NaiveDate::from_ymd_opt(1601, 1, 1).unwrap());
        c.move_month(false);
        c.move_days(-1);
        assert_eq!(c.selected, NaiveDate::from_ymd_opt(1601, 1, 1).unwrap());
    }

    #[test]
    fn relative_days_format_handles_past_today_future_and_calendar_spans() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        assert_eq!(
            calendar_span(
                NaiveDate::from_ymd_opt(2026, 1, 31).unwrap(),
                NaiveDate::from_ymd_opt(2026, 2, 28).unwrap(),
            ),
            (0, 1, 0)
        );
        assert_eq!(
            calendar_span(
                NaiveDate::from_ymd_opt(2024, 2, 29).unwrap(),
                NaiveDate::from_ymd_opt(2025, 2, 28).unwrap(),
            ),
            (1, 0, 0)
        );
        assert_eq!(
            calendar_span(today, NaiveDate::from_ymd_opt(2028, 2, 25).unwrap()),
            (1, 2, 2)
        );

        chronotray::i18n::set_language(chronotray::i18n::Language::ZhCn);
        assert_eq!(relative_days_label(today, today), "今天");
        assert_eq!(
            relative_days_label(NaiveDate::from_ymd_opt(2026, 12, 26).unwrap(), today),
            "还有 3 天"
        );
        assert_eq!(
            relative_days_label(NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(), today),
            "已过去 5 天"
        );
        assert_eq!(relative_days_detail(today, today), "今天");
        assert_eq!(
            relative_days_detail(NaiveDate::from_ymd_opt(2026, 12, 26).unwrap(), today),
            "距离今天还有 3 天"
        );
        assert_eq!(
            relative_days_tooltip(NaiveDate::from_ymd_opt(2026, 12, 26).unwrap(), today),
            None
        );
        assert_eq!(
            relative_days_detail(NaiveDate::from_ymd_opt(2028, 2, 25).unwrap(), today),
            "距离今天还有 429 天（1年2个月2天）"
        );
        assert_eq!(
            relative_days_tooltip(NaiveDate::from_ymd_opt(2028, 2, 25).unwrap(), today),
            Some("距离今天还有 429 天（1年2个月2天）".into())
        );
        assert_eq!(
            relative_days_detail(NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(), today),
            "距离今天已过去 33 天（1个月3天）"
        );

        chronotray::i18n::set_language(chronotray::i18n::Language::En);
        assert_eq!(relative_days_label(today, today), "Today");
        assert_eq!(
            relative_days_label(NaiveDate::from_ymd_opt(2026, 12, 24).unwrap(), today),
            "In 1 day"
        );
        assert_eq!(
            relative_days_label(NaiveDate::from_ymd_opt(2026, 12, 26).unwrap(), today),
            "In 3 days"
        );
        assert_eq!(
            relative_days_label(NaiveDate::from_ymd_opt(2026, 12, 22).unwrap(), today),
            "1 day ago"
        );
        assert_eq!(
            relative_days_label(NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(), today),
            "5 days ago"
        );
        assert_eq!(
            relative_days_detail(NaiveDate::from_ymd_opt(2028, 2, 25).unwrap(), today),
            "In 429 days (1y 2mo 2d)"
        );
        chronotray::i18n::set_language(chronotray::i18n::Language::ZhCn);
    }
}
