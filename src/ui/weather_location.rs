//! Location requests run independently of page lifetime. Changing the query
//! or adopting another place makes an outstanding reply obsolete.
use super::*;
pub(super) const QUERY: u16 = 401;
pub(super) const SEARCH: u16 = 417;
pub(super) const NEARBY: u16 = 418;
pub(super) const CHOICE: u16 = 419;
const MESSAGE: u16 = 420;
type Position = (String, f64, f64);
fn position(c: &config::WeatherConfig) -> Position {
    (c.city.clone(), c.latitude, c.longitude)
}
#[derive(Clone)]
pub(super) struct Pending {
    serial: u64,
    nearby: bool,
    query: String,
    position: Position,
}
#[derive(Default)]
pub(super) struct State {
    pub query: String,
    pub results: Vec<location::Place>,
    pub message: String,
    pub active: Option<Pending>,
    serial: u64,
}
impl State {
    fn begin(&mut self, nearby: bool, weather: &config::WeatherConfig) -> Result<Pending, String> {
        if self.active.is_some() {
            return Err("正在查询位置，请稍候".into());
        }
        if !nearby {
            location::validate_query(&self.query)?;
        }
        self.serial = self.serial.wrapping_add(1);
        let pending = Pending {
            serial: self.serial,
            nearby,
            query: self.query.clone(),
            position: position(weather),
        };
        self.active = Some(pending.clone());
        self.message = if nearby {
            "正在获取当地位置…"
        } else {
            "正在搜索位置…"
        }
        .into();
        Ok(pending)
    }
}
impl App {
    pub(super) unsafe fn location_controls(&mut self, x: i32, total: i32) {
        unsafe {
            self.control(
                "EDIT",
                &self.location.query.clone(),
                QUERY,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x,
                142,
                total - 236,
                30,
            );
            SendMessageW(self.field(QUERY), EM_SETLIMITTEXT, 80, 0);
            SendMessageW(
                self.field(QUERY),
                EM_SETCUEBANNER,
                0,
                wide(tr("输入城市名、区县名或拼音")).as_ptr() as isize,
            );
            SetWindowSubclass(self.field(QUERY), Some(search_edit_proc), 23, 0);
            self.button("搜索城市", SEARCH, x + total - 220, 140, 100);
            self.button("获取当地", NEARBY, x + total - 108, 140, 108);
            self.combo(&[""], 0, CHOICE, x, 192, total - 236);
            SendMessageW(
                self.field(CHOICE),
                CB_SETDROPPEDWIDTH,
                self.scale(total) as usize,
                0,
            );
            SendMessageW(self.field(CHOICE), CB_SETMINVISIBLE, 8, 0);
            let message = self.control(
                "STATIC",
                "",
                MESSAGE,
                SS_LEFT as u32,
                x + total - 220,
                190,
                220,
                76,
            );
            SetPropW(message, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
            widgets::caption_font(message, self.dpi);
            self.sync_location_controls();
        }
    }
    pub(super) unsafe fn sync_location_controls(&self) {
        unsafe {
            if self.page != 3 {
                return;
            }
            for id in [SEARCH, NEARBY] {
                EnableWindow(self.field(id), self.location.active.is_none() as i32);
            }
            let combo = self.field(CHOICE);
            SendMessageW(combo, WM_SETREDRAW, 0, 0);
            SendMessageW(combo, CB_RESETCONTENT, 0, 0);
            SendMessageW(
                combo,
                CB_ADDSTRING,
                0,
                wide(&format!("{} · {}", tr("当前城市"), self.draft.weather.city)).as_ptr()
                    as isize,
            );
            let mut selected = 0;
            for (index, place) in self.location.results.iter().enumerate() {
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    0,
                    wide(&place.label()).as_ptr() as isize,
                );
                if place.matches(&self.draft.weather) {
                    selected = index + 1;
                }
            }
            SendMessageW(combo, CB_SETCURSEL, selected, 0);
            SendMessageW(combo, WM_SETREDRAW, 1, 0);
            EnableWindow(combo, i32::from(!self.location.results.is_empty()));
            InvalidateRect(combo, null(), 0);
            set_text(
                self.field(MESSAGE),
                if self.location.message.is_empty() {
                    "可搜索区县，例如“深圳南山”。获取当地使用公网 IP。"
                } else {
                    &self.location.message
                },
            );
        }
    }
    pub(super) unsafe fn start_location(&mut self, nearby: bool) {
        unsafe {
            let client = match http::Client::with_proxy(8, &self.saved.proxy) {
                Ok(client) => client,
                Err(error) => {
                    self.location.message = tr(&error).into();
                    self.sync_location_controls();
                    return;
                }
            };
            self.location.query = self.text(QUERY);
            let pending = match self.location.begin(nearby, &self.draft.weather) {
                Ok(pending) => pending,
                Err(error) => {
                    self.location.message = error;
                    self.sync_location_controls();
                    return;
                }
            };
            self.sync_location_controls();
            let sender = self.tx.clone();
            let window = self.hwnd as usize;
            thread::spawn(move || {
                let result = if nearby {
                    location::nearby_choices(&client)
                } else {
                    location::search(&client, &pending.query)
                };
                let _ = sender.send(Event::Location(pending.serial, result));
                PostMessageW(window as HWND, WM_RESULT, 0, 0);
            });
        }
    }
    pub(super) unsafe fn receive_location(
        &mut self,
        serial: u64,
        result: Result<Vec<location::Place>, String>,
    ) {
        unsafe {
            if self
                .location
                .active
                .as_ref()
                .is_none_or(|p| p.serial != serial)
            {
                return;
            }
            let pending = self.location.active.take().unwrap();
            if pending.query != self.location.query
                || pending.position != position(&self.draft.weather)
            {
                self.location.message = "位置或搜索内容已修改，已忽略旧查询；可重新搜索。".into();
                self.sync_location_controls();
                return;
            }
            let show_choices = result
                .as_ref()
                .is_ok_and(|places| !places.is_empty() && (!pending.nearby || places.len() > 1));
            match result {
                Ok(places) => {
                    self.location.results = places;
                    if self.location.results.is_empty() {
                        self.location.message = "未找到匹配位置，请试试区县名或拼音。".into();
                    } else if pending.nearby {
                        // A city-only IP response should not replace a district already selected there.
                        let selected = self
                            .location
                            .results
                            .iter()
                            .position(|place| place.matches(&self.draft.weather));
                        self.adopt_location(selected.unwrap_or(0));
                    } else {
                        let source = self.location.results[0].source;
                        self.location.message =
                            format!("{} · {}", source, tr("请展开上方列表，选择城市或区县。"));
                    }
                }
                Err(error) => {
                    self.location.message = error;
                }
            }
            self.sync_location_controls();
            if show_choices
                && self.page == 3
                && GetForegroundWindow() == self.hwnd
                && IsIconic(self.hwnd) == 0
                && GetCapture().is_null()
            {
                let combo = self.field(CHOICE);
                SetFocus(combo);
                SendMessageW(combo, CB_SHOWDROPDOWN, 1, 0);
            }
        }
    }
    pub(super) unsafe fn choose_location(&mut self) {
        unsafe {
            let index = SendMessageW(self.field(CHOICE), CB_GETCURSEL, 0, 0);
            if index > 0 {
                self.adopt_location(index as usize - 1);
            }
            self.sync_location_controls();
        }
    }
    unsafe fn adopt_location(&mut self, index: usize) {
        if let Some(place) = self.location.results.get(index) {
            self.draft.weather.city = place.name.clone();
            self.draft.weather.latitude = place.latitude;
            self.draft.weather.longitude = place.longitude;
            unsafe {
                self.sync_draft_actions(false);
            }
            let hint = match place.source {
                "Open-Meteo / GeoNames" | "AreaCity" => "已选择位置，保存后更新天气。",
                _ if self.location.results.len() > 1 => {
                    "IP 近似位置，可能受代理影响。展开列表可选区县。"
                }
                _ => "IP 近似位置，可能受代理影响。可搜索区县校正。",
            };
            self.location.message = format!("{} · {}", place.source, tr(hint));
        }
    }
}
unsafe extern "system" fn search_edit_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_GETDLGCODE && l != 0 && (*(l as *const MSG)).wParam == VK_RETURN as usize {
            return DefSubclassProc(hwnd, msg, w, l) | DLGC_WANTMESSAGE as isize;
        }
        if msg == WM_KEYDOWN && w == VK_RETURN as usize {
            PostMessageW(GetAncestor(hwnd, GA_ROOT), WM_COMMAND, SEARCH as usize, 0);
            return 0;
        }
        if msg == WM_CHAR && w == VK_RETURN as usize {
            return 0;
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(search_edit_proc), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

#[cfg(test)]
pub(super) unsafe fn begin_for_check(app: &mut App, nearby: bool) -> u64 {
    app.location
        .begin(nearby, &app.draft.weather)
        .unwrap()
        .serial
}
