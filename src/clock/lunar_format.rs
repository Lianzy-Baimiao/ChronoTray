//! Offline Chinese lunar fields for taskbar clock lines and tooltips.
//! Uses traditional month names (冬月 / 腊月, leap months prefixed with 闰)
//! and lunar-year sexagenary cycle / zodiac matching the calendar almanac.
use chrono::{Datelike, NaiveDate};
use std::{cell::RefCell, collections::VecDeque};
use tyme4rs::tyme::{Culture, solar::SolarDay};

pub const FIELDS: &[(&str, &str)] = &[
    ("lunar", "农历"),
    ("lunar_smart", "农历智能"),
    ("lunar_short", "农历简写"),
    ("lunar_full", "农历完整"),
    ("lunar_year", "农历年"),
    ("lunar_month", "农历月"),
    ("lunar_day", "农历日"),
    ("lunar_zodiac", "生肖"),
    ("solar_term", "节气"),
    ("festival", "节日"),
    ("lunar_cycles", "干支纪日"),
    ("almanac_suitable", "黄历宜"),
    ("almanac_avoid", "黄历忌"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Parts {
    month_day: String,
    smart: String,
    short: String,
    full: String,
    year: String,
    month: String,
    day: String,
    zodiac: String,
    solar_term: String,
    festival: String,
    cycles: String,
}

thread_local! {
    static CACHE: RefCell<VecDeque<(NaiveDate, Parts)>> = const { RefCell::new(VecDeque::new()) };
}

pub fn supports(token: &str) -> bool {
    FIELDS.iter().any(|(id, _)| *id == token)
}

pub fn value(token: &str, date: NaiveDate) -> String {
    if !supports(token) {
        return format!("%{token}%");
    }
    match token {
        "almanac_suitable" => {
            return crate::almanac::for_date(date)
                .map(|day| day.suitable.replace('\u{3000}', " "))
                .unwrap_or_else(|| "—".into());
        }
        "almanac_avoid" => {
            return crate::almanac::for_date(date)
                .map(|day| day.avoid.replace('\u{3000}', " "))
                .unwrap_or_else(|| "—".into());
        }
        _ => {}
    }
    let Some(parts) = parts_for_date(date) else {
        return if matches!(token, "solar_term" | "festival") {
            String::new()
        } else {
            "—".into()
        };
    };
    match token {
        "lunar" => parts.month_day,
        "lunar_smart" => parts.smart,
        "lunar_short" => parts.short,
        "lunar_full" => parts.full,
        "lunar_year" => parts.year,
        "lunar_month" => parts.month,
        "lunar_day" => parts.day,
        "lunar_zodiac" => parts.zodiac,
        "solar_term" => parts.solar_term,
        "festival" => parts.festival,
        "lunar_cycles" => parts.cycles,
        _ => format!("%{token}%"),
    }
}

fn parts_for_date(date: NaiveDate) -> Option<Parts> {
    if !(1901..=2100).contains(&date.year()) {
        return None;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, parts)) = cache.iter().find(|(d, _)| *d == date) {
            return Some(parts.clone());
        }
        let solar = SolarDay::from_ymd(
            date.year() as isize,
            date.month() as usize,
            date.day() as usize,
        );
        let lunar = solar.get_lunar_day();
        let month_obj = lunar.get_lunar_month();
        let cycle = month_obj.get_lunar_year().get_sixty_cycle();
        let zodiac = cycle.get_earth_branch().get_zodiac().to_string();
        let month = month_obj
            .get_name()
            .replace("十一月", "冬月")
            .replace("十二月", "腊月");
        let day = lunar.get_name();
        let short = if lunar.get_day() == 1 {
            month.clone()
        } else {
            day.clone()
        };
        let month_day = format!("{month}{day}");
        let full = format!("农历{cycle}年{month_day}");
        let year = format!("{cycle}{zodiac}年");
        let solar_term = crate::solar_terms::on_date(date).unwrap_or_default();
        let festivals = crate::festivals::on_date(date);
        let festival = festivals.join(" ");
        let smart = festivals
            .first()
            .map(|name| (*name).to_string())
            .or_else(|| (!solar_term.is_empty()).then(|| solar_term.clone()))
            .unwrap_or_else(|| month_day.clone());
        let sixty_day = solar.get_sixty_cycle_day();
        let cycles = format!(
            "{}年 {}月 {}日",
            sixty_day.get_year(),
            sixty_day.get_month(),
            sixty_day.get_sixty_cycle()
        );
        let parts = Parts {
            month_day,
            smart,
            short,
            full,
            year,
            month,
            day,
            zodiac,
            solar_term,
            festival,
            cycles,
        };
        if cache.len() >= 32 {
            cache.pop_front();
        }
        cache.push_back((date, parts.clone()));
        Some(parts)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn formats_ordinary_new_year_eve_winter_and_leap_dates() {
        // 2026-12-23: 丙午马年 冬月十五 (普通日)
        let ordinary = day(2026, 12, 23);
        assert_eq!(value("lunar", ordinary), "冬月十五");
        assert_eq!(value("lunar_smart", ordinary), "冬月十五");
        assert_eq!(value("lunar_short", ordinary), "十五");
        assert_eq!(value("lunar_full", ordinary), "农历丙午年冬月十五");
        assert_eq!(value("lunar_year", ordinary), "丙午马年");
        assert_eq!(value("lunar_month", ordinary), "冬月");
        assert_eq!(value("lunar_day", ordinary), "十五");
        assert_eq!(value("lunar_zodiac", ordinary), "马");
        assert_eq!(value("solar_term", ordinary), "");
        assert_eq!(value("festival", ordinary), "");
        assert!(!value("almanac_suitable", ordinary).is_empty());
        assert!(!value("almanac_avoid", ordinary).is_empty());

        // 2026-12-16: 丙午年 庚子月 甲子日
        assert_eq!(value("lunar_cycles", day(2026, 12, 16)), "丙午年 庚子月 甲子日");

        // 2026-12-22: 冬至 (节气优先于普通农历)
        let solstice = day(2026, 12, 22);
        assert_eq!(value("solar_term", solstice), "冬至");
        assert_eq!(value("festival", solstice), "");
        assert_eq!(value("lunar_smart", solstice), "冬至");

        // 2026-02-16: 乙巳蛇年 腊月廿九 (除夕)
        let eve = day(2026, 2, 16);
        assert_eq!(value("lunar", eve), "腊月廿九");
        assert_eq!(value("lunar_smart", eve), "除夕");
        assert_eq!(value("lunar_short", eve), "廿九");
        assert_eq!(value("lunar_full", eve), "农历乙巳年腊月廿九");
        assert_eq!(value("lunar_year", eve), "乙巳蛇年");
        assert_eq!(value("lunar_month", eve), "腊月");
        assert_eq!(value("lunar_day", eve), "廿九");
        assert_eq!(value("lunar_zodiac", eve), "蛇");
        assert_eq!(value("festival", eve), "除夕");

        // 2026-02-17: 丙午马年 正月初一 (春节)
        let new_year = day(2026, 2, 17);
        assert_eq!(value("lunar", new_year), "正月初一");
        assert_eq!(value("lunar_smart", new_year), "春节");
        assert_eq!(value("lunar_short", new_year), "正月");
        assert_eq!(value("lunar_full", new_year), "农历丙午年正月初一");
        assert_eq!(value("lunar_year", new_year), "丙午马年");
        assert_eq!(value("lunar_month", new_year), "正月");
        assert_eq!(value("lunar_day", new_year), "初一");
        assert_eq!(value("lunar_zodiac", new_year), "马");
        assert_eq!(value("festival", new_year), "春节");

        // 2025-07-25: 乙巳蛇年 闰六月初一
        let leap = day(2025, 7, 25);
        assert_eq!(value("lunar", leap), "闰六月初一");
        assert_eq!(value("lunar_smart", leap), "闰六月初一");
        assert_eq!(value("lunar_short", leap), "闰六月");
        assert_eq!(value("lunar_full", leap), "农历乙巳年闰六月初一");
        assert_eq!(value("lunar_year", leap), "乙巳蛇年");
        assert_eq!(value("lunar_month", leap), "闰六月");
        assert_eq!(value("lunar_day", leap), "初一");
        assert_eq!(value("lunar_zodiac", leap), "蛇");
    }

    #[test]
    fn out_of_range_years_degrade_safely_and_cache_is_bounded() {
        for year in [1601, 1900, 2101, 9999] {
            for (token, _) in FIELDS {
                let expected = if matches!(*token, "solar_term" | "festival") {
                    ""
                } else {
                    "—"
                };
                assert_eq!(value(token, day(year, 1, 1)), expected, "{year} {token}");
            }
        }
        assert_eq!(value("unknown", day(2026, 12, 23)), "%unknown%");
        for offset in 0..48 {
            let d = day(2026, 1, 1) + chrono::Days::new(offset);
            assert_eq!(value("lunar", d), value("lunar", d));
        }
        CACHE.with(|cache| assert!(cache.borrow().len() <= 32));
    }
}
