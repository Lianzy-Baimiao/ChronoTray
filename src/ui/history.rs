//! Public on-this-day events. Fetch only the month, never a user's agenda or year.
use super::*;
use chrono::{Datelike, NaiveDate};
use http::JsonHttp;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub(super) const REQUEST: u32 = WM_APP + 92;
pub(super) type Catalog = Rc<RefCell<State>>;
pub(super) type Month = HashMap<u32, Vec<Entry>>;

#[derive(Serialize, Deserialize, Debug)]
pub(super) struct Entry {
    pub year: String,
    pub title: String,
}

#[derive(Default)]
pub(super) struct State {
    pub revision: u64,
    months: HashMap<u32, Month>,
    retry_after: HashMap<u32, Instant>,
    pending: VecDeque<u32>,
}
impl State {
    pub fn entries(&self, date: NaiveDate) -> Option<&[Entry]> {
        let days = self.months.get(&date.month())?;
        Some(days.get(&date.day()).map(Vec::as_slice).unwrap_or_default())
    }
    fn enqueue(&mut self, month: u32) -> bool {
        if !(1..=12).contains(&month)
            || self.pending.contains(&month)
            || self
                .retry_after
                .get(&month)
                .is_some_and(|until| *until > Instant::now())
        {
            return false;
        }
        self.pending.push_back(month);
        self.pending.len() == 1
    }
    fn apply(&mut self, month: u32, data: Month) {
        self.revision = self.revision.wrapping_add(1);
        let ttl = if data.is_empty() { 300 } else { 86400 };
        self.retry_after
            .insert(month, Instant::now() + Duration::from_secs(ttl));
        self.months.insert(month, data);
        self.pending.pop_front();
    }
}

fn plain_title(raw: &str) -> String {
    let mut tag = false;
    let mut title = String::new();
    for ch in raw.chars() {
        match ch {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag && !ch.is_control() => title.push(ch),
            _ => (),
        }
    }
    title
        .trim()
        .replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse(value: &serde_json::Value, month: u32) -> Month {
    let mut days = Month::new();
    let key = format!("{month:02}");
    for day in 1..=31 {
        let Some(events) = value[&key][format!("{key}{day:02}")].as_array() else {
            continue;
        };
        let mut entries: Vec<_> = events
            .iter()
            .filter_map(|event| {
                let year = event["year"].as_str()?.parse::<u16>().ok()?;
                let title = plain_title(event["title"].as_str()?);
                if year == 0 || title.is_empty() || title.chars().count() > 100 {
                    return None;
                }
                Some((event["type"] != "event", year, title))
            })
            .collect();
        entries.sort_by_key(|(person, year, _)| (*person, std::cmp::Reverse(*year)));
        entries.dedup();
        let entries: Vec<_> = entries
            .into_iter()
            .take(3)
            .map(|(_, year, title)| Entry {
                year: year.to_string(),
                title,
            })
            .collect();
        if !entries.is_empty() {
            days.insert(day, entries);
        }
    }
    days
}

fn load(dir: &Path, month: u32, download: impl FnOnce(&str) -> Option<serde_json::Value>) -> Month {
    let path = dir.join(format!("{month:02}.json"));
    let cached: Month = fs::read(&path)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    let fresh = fs::metadata(&path)
        .and_then(|info| info.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(30 * 86400));
    if fresh && !cached.is_empty() {
        return cached;
    }
    let url = format!("https://baike.baidu.com/cms/home/eventsOnHistory/{month:02}.json");
    let Some(value) = download(&url) else {
        return cached;
    };
    let data = parse(&value, month);
    if data.is_empty() {
        return cached;
    }
    if let Ok(bytes) = serde_json::to_vec(&data) {
        let _ = config::atomic_write(&path, &bytes);
    }
    data
}

fn download(url: &str, proxy: &config::ProxyConfig) -> Option<serde_json::Value> {
    let response = http::Client::with_proxy(8, proxy)
        .ok()?
        .get(url, &[])
        .ok()?;
    (response.status == 200).then_some(response.value)
}

impl App {
    pub(super) unsafe fn request_history(&mut self) {
        unsafe {
            if !panel_layout::Layout::current().has(config::PanelModule::History) {
                return;
            }
            for &hwnd in &self.panel_cache {
                if IsWindowVisible(hwnd) != 0
                    && let Some(calendar) =
                        dashboard::selection(GetDlgItem(hwnd, dashboard::ID as i32))
                    && self.history.borrow_mut().enqueue(calendar.selected.month())
                {
                    self.start_history();
                }
            }
        }
    }
    fn start_history(&self) {
        let Some(month) = self.history.borrow().pending.front().copied() else {
            return;
        };
        let proxy = self.saved.proxy.clone();
        let sender = self.tx.clone();
        let window = self.hwnd as usize;
        thread::spawn(move || {
            let data = load(&config::data_dir().join("history"), month, |url| {
                download(url, &proxy)
            });
            if sender.send(Event::History(month, data)).is_ok() {
                unsafe {
                    PostMessageW(window as HWND, WM_RESULT, 0, 0);
                }
            }
        });
    }
    pub(super) unsafe fn receive_history(&self, month: u32, data: Month) {
        self.history.borrow_mut().apply(month, data);
        unsafe {
            if matches!(self.page, settings::PANEL | appearance_settings::PAGE) {
                self.update_canvas();
            }
            for &panel in &self.panel_cache {
                let view = GetDlgItem(panel, dashboard::ID as i32);
                if IsWindowVisible(panel) != 0
                    && dashboard::selection(view)
                        .is_some_and(|calendar| calendar.selected.month() == month)
                {
                    dashboard::refresh_history(view);
                }
            }
        }
        self.start_history();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_reuses_plain_month_and_coalesces_requests() {
        let dir = std::env::temp_dir().join(format!("LiteTray-history-{}", std::process::id()));
        let path = dir.join("01.json");
        let _ = fs::remove_file(&path);
        let month = load(&dir, 1, |url| {
            assert!(url.ends_with("/01.json"));
            Some(
                serde_json::json!({"01":{"0102":[{"year":"1900","type":"event","title":"<a href='url'>A</a> &amp; B"},{"title":"bad"}]}}),
            )
        });
        assert_eq!(month[&2][0].title, "A & B");
        assert_eq!(load(&dir, 1, |_| panic!("fresh cache"))[&2].len(), 1);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        assert_eq!(load(&dir, 1, |_| None)[&2].len(), 1);
        fs::remove_file(path).unwrap();
        let _ = fs::remove_dir(dir);
        let mut catalog = State::default();
        assert!(catalog.enqueue(1));
        assert!(!catalog.enqueue(1));
        assert!(!catalog.enqueue(2));
        catalog.apply(1, month);
        assert_eq!(catalog.pending.front(), Some(&2));
        assert!(!catalog.enqueue(1));
        assert!(
            catalog
                .entries(NaiveDate::from_ymd_opt(2026, 2, 2).unwrap())
                .is_none()
        );
    }
    #[test]
    #[ignore = "requires network access"]
    fn live_public_history() {
        for month in [1, 2, 12] {
            let url = format!("https://baike.baidu.com/cms/home/eventsOnHistory/{month:02}.json");
            let value = download(&url, &Config::default().proxy).unwrap();
            let data = parse(&value, month);
            assert!(data.len() >= 28);
            assert!(data[&17].iter().all(|e| !e.title.contains('<')));
        }
    }
}
