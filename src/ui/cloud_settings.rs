use super::*;
use chronotray::cloud::{self, Provider as Service, Settings};

pub(super) const PAGE: usize = 14;
const SERVICE: u16 = 680;
const ADDRESS: u16 = 681;
const USER: u16 = 682;
const SECRET: u16 = 683;
pub(super) const ENTRIES: u16 = 684;
const PREFERENCES: u16 = 685;
const AUTOMATIC: u16 = 686;
const TEST: u16 = 687;
const SYNC: u16 = 688;
pub(super) const FORGET: u16 = 689;
const MESSAGE: u16 = 690;
const ADDRESS_LABEL: u16 = 691;
const USER_LABEL: u16 = 692;
const SECRET_LABEL: u16 = 693;
const PERIOD: Duration = Duration::from_secs(300);
const NO_SECRET: &str = "请填写应用密码或访问令牌";
const EDITING: &str = "请先完成当前编辑，再同步";

pub(super) struct State {
    secret: String,
    forget: bool,
    busy: bool,
    message: String,
    next: Instant,
}
impl Default for State {
    fn default() -> Self {
        Self {
            secret: String::new(),
            forget: false,
            busy: false,
            message: String::new(),
            next: Instant::now() + Duration::from_secs(12),
        }
    }
}

impl State {
    pub(super) fn has_secret_change(&self) -> bool {
        self.forget || !self.secret.is_empty()
    }
    pub(super) fn discard(&mut self) {
        self.secret.clear();
        self.forget = false;
        if !self.busy {
            self.message.clear();
        }
    }
    pub(super) fn changed(&mut self) {
        self.next = Instant::now() + Duration::from_secs(12);
    }
    pub(super) fn interval(&self, interval: u32, automatic: bool) -> u32 {
        if !automatic || self.busy {
            return interval;
        }
        interval.min(
            self.next
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(500, 60000) as u32,
        )
    }
}
enum Completed {
    Test(bool),
    Sync(Box<cloud::Outcome>),
}
pub(super) struct Response {
    target: Settings,
    result: Result<Completed, String>,
}
fn stored_secret(settings: &Settings) -> Result<String, String> {
    credentials::read(&settings.credential()?)?.ok_or_else(|| NO_SECRET.into())
}
impl App {
    pub(super) unsafe fn cloud_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, w) = settings::content_column(width, 720);
            let dav = c.cloud.provider == Service::WebDav;
            self.section("云端存储", x, 100, w - 236);
            self.combo(
                &["WebDAV", "GitHub", "Gitee"],
                match c.cloud.provider {
                    Service::WebDav => 0,
                    Service::GitHub => 1,
                    Service::Gitee => 2,
                },
                SERVICE,
                x + w - 210,
                94,
                210,
            );
            let split = (w + 16) / 2;
            let secret = self.cloud.secret.clone();
            for (id, label_id, label, value, left, top, width) in [
                (ADDRESS, ADDRESS_LABEL, "", &c.cloud.address, x, 148, w),
                (
                    USER,
                    USER_LABEL,
                    "用户名",
                    &c.cloud.username,
                    x,
                    220,
                    split - 16,
                ),
                (SECRET, SECRET_LABEL, "", &secret, x + split, 220, w - split),
            ] {
                self.control(
                    "STATIC",
                    label,
                    label_id,
                    SS_LEFT as u32,
                    left,
                    top,
                    width,
                    22,
                );
                let mut style = WS_TABSTOP | ES_AUTOHSCROLL as u32;
                if id == SECRET {
                    style |= ES_PASSWORD as u32;
                }
                self.control("EDIT", value, id, style, left, top + 25, width, 30);
            }
            SendMessageW(
                self.field(SECRET),
                EM_SETCUEBANNER,
                0,
                wide(tr("留空沿用已保存的凭据")).as_ptr() as isize,
            );
            self.update_cloud_provider_fields(dav);
            self.button("测试连接", TEST, x, 295, 142);
            self.button("清除凭据", FORGET, x + 154, 295, 180);
            self.divider(x, 346, w);
            self.section("同步内容", x, 362, w);
            self.check(
                "事项、待办、生日、纪念日、倒数日和闹钟",
                c.cloud.entries,
                ENTRIES,
                x,
                396,
                w,
            );
            self.check(
                "界面、时钟、语言、天气位置和专注设置",
                c.cloud.preferences,
                PREFERENCES,
                x,
                430,
                w,
            );
            self.label("首次同步会合并事项，已有的云端设置优先。", x, 468, w, 38);
            self.divider(x, 510, w);
            self.check(
                "自动同步 · 每 5 分钟",
                c.cloud.automatic,
                AUTOMATIC,
                x,
                531,
                w - 192,
            );
            self.button("立即同步", SYNC, x + w - 170, 528, 170);
            self.control("STATIC", "", MESSAGE, SS_LEFT as u32, x, 574, w, 44);
            self.refresh_cloud();
        }
    }
    unsafe fn update_cloud_provider_fields(&self, dav: bool) {
        unsafe {
            set_text(
                self.field(ADDRESS_LABEL),
                if dav { "目录地址" } else { "私有仓库" },
            );
            set_text(
                self.field(SECRET_LABEL),
                if dav { "应用密码" } else { "访问令牌" },
            );
            let example = if dav {
                "https://dav.example.com/ChronoTray/"
            } else {
                "owner/repository"
            };
            SendMessageW(
                self.field(ADDRESS),
                EM_SETCUEBANNER,
                0,
                wide(example).as_ptr() as isize,
            );

            // Use the live field bounds so the credential row follows page scrolling and DPI.
            let bounds = |id| {
                let mut rect = RECT::default();
                GetWindowRect(self.field(id), &mut rect);
                MapWindowPoints(
                    null_mut(),
                    self.page_host,
                    (&mut rect as *mut RECT).cast(),
                    2,
                );
                rect
            };
            let address = bounds(ADDRESS);
            let left = if dav {
                bounds(USER).right + self.scale(16)
            } else {
                address.left
            };
            for (user, secret) in [(USER_LABEL, SECRET_LABEL), (USER, SECRET)] {
                let row = bounds(user);
                ShowWindow(self.field(user), if dav { SW_SHOWNA } else { SW_HIDE });
                SetWindowPos(
                    self.field(secret),
                    null_mut(),
                    left,
                    row.top,
                    address.right - left,
                    row.bottom - row.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
    unsafe fn refresh_cloud(&self) {
        unsafe {
            if self.page != PAGE || self.page_host.is_null() {
                return;
            }
            set_text(self.field(MESSAGE), &self.cloud.message);
            set_text(
                self.field(SYNC),
                if self.draft_matches_saved() {
                    "立即同步"
                } else {
                    "保存并同步"
                },
            );
            for id in SERVICE..=FORGET {
                let field = self.field(id);
                if !field.is_null() {
                    let enabled =
                        !self.cloud.busy && (id != FORGET || self.draft.cloud.credential().is_ok());
                    EnableWindow(field, i32::from(enabled));
                }
            }
        }
    }
    pub(super) fn collect_cloud(&mut self) -> Settings {
        let provider = match self.selected(SERVICE) {
            1 => Service::GitHub,
            2 => Service::Gitee,
            _ => Service::WebDav,
        };
        self.cloud.secret = self.text(SECRET);
        Settings {
            provider,
            address: self.text(ADDRESS).trim().into(),
            username: if provider == Service::WebDav {
                self.text(USER).trim().into()
            } else {
                String::new()
            },
            preferences: self.checked(PREFERENCES),
            entries: self.checked(ENTRIES),
            automatic: self.checked(AUTOMATIC),
        }
    }
    pub(super) unsafe fn cloud_input(&mut self, id: u16) {
        unsafe {
            if id == SERVICE {
                let mut settings = self.collect_cloud();
                if self.draft.cloud.provider != settings.provider {
                    settings.address.clear();
                    settings.username.clear();
                    self.cloud.discard();
                    self.draft.cloud = settings;
                    // CBN_SELCHANGE runs on the combo's native click stack. Rebuilding
                    // the page here would destroy the control before it returns.
                    set_text(self.field(ADDRESS), "");
                    set_text(self.field(USER), "");
                    set_text(self.field(SECRET), "");
                    self.update_cloud_provider_fields(self.draft.cloud.provider == Service::WebDav);
                }
            } else {
                if matches!(id, ADDRESS | USER) {
                    // Never re-use an entered password after the target changes.
                    self.cloud.discard();
                    set_text(self.field(SECRET), "");
                }
                if id == SECRET {
                    self.cloud.forget = false;
                }
                self.draft.cloud = self.collect_cloud();
                if !self.cloud.forget {
                    self.cloud.message.clear();
                }
            }
            self.sync_draft_actions(false);
            self.refresh_cloud();
        }
    }
    pub(super) unsafe fn cloud_command(&mut self, id: u16) {
        unsafe {
            if self.cloud.busy {
                return;
            }
            match id {
                FORGET => {
                    set_text(self.field(SECRET), "");
                    SendMessageW(self.field(AUTOMATIC), BM_SETCHECK, 0, 0);
                    self.cloud.forget = true;
                    self.cloud.message = "保存后清除此目标的本机凭据，并关闭自动同步".into();
                    self.cloud_input(id);
                }
                TEST | SYNC => {
                    if let Err(error) = self.start_cloud(id == TEST) {
                        self.cloud.message = error;
                        self.refresh_cloud();
                    }
                }
                _ => self.cloud_input(id),
            }
        }
    }
    pub(super) fn save_config_and_credentials(&mut self) -> Result<(), String> {
        let settings = &self.draft.cloud;
        let path = config::data_dir().join("config.json");
        if !self.cloud.has_secret_change() {
            if settings.automatic && settings != &self.saved.cloud {
                stored_secret(settings)?;
            }
            return config::save(&path, &self.draft);
        }
        let key = settings.credential()?;
        let previous = credentials::read(&key)?;
        if self.cloud.forget {
            if settings.automatic {
                return Err(NO_SECRET.into());
            }
            credentials::delete(&key)?;
        } else {
            credentials::save(&key, &self.cloud.secret)?;
        }
        if let Err(error) = config::save(&path, &self.draft) {
            if let Some(secret) = previous {
                credentials::save(&key, &secret)?;
            } else {
                credentials::delete(&key)?;
            }
            return Err(error);
        }
        self.cloud.discard();
        Ok(())
    }
    unsafe fn cloud_ready(&self) -> bool {
        unsafe {
            !self
                .panel_cache
                .iter()
                .any(|&panel| dashboard::editing(GetDlgItem(panel, dashboard::ID as i32)))
                && !(self.page == 3 && !self.text(411).is_empty())
        }
    }
    pub(super) unsafe fn cloud_tick(&mut self) {
        if self.cloud.busy || !self.saved.cloud.automatic || Instant::now() < self.cloud.next {
            return;
        }
        unsafe {
            if !self.cloud_ready() || self.collect_page().is_err() || !self.draft_matches_saved() {
                self.cloud.changed();
                return;
            }
            if let Err(error) = self.start_cloud(false) {
                self.cloud.message = error;
                self.cloud.next = Instant::now() + PERIOD;
                self.refresh_cloud();
                self.schedule_tick();
            }
        }
    }
    unsafe fn start_cloud(&mut self, test: bool) -> Result<(), String> {
        self.collect_page()?;
        self.draft.cloud.validate()?;
        self.draft.cloud.credential()?;
        if self.cloud.forget {
            return Err(NO_SECRET.into());
        }
        if !test {
            if !unsafe { self.cloud_ready() } {
                return Err(EDITING.into());
            }
            if let Some(error) = &self.organizer.borrow().error {
                return Err(error.clone());
            }
            if !self.draft_matches_saved() {
                unsafe { self.save()? };
            }
        }
        let config = self.draft.clone();
        let secret = self.cloud.secret.clone();
        let data = (!test).then(|| self.organizer.borrow().data.clone());
        let tx = self.tx.clone();
        let hwnd = self.hwnd as usize;
        thread::Builder::new()
            .name("ChronoTray cloud".into())
            .spawn(move || {
                i18n::set_language(config.language);
                let target = config.cloud.clone();
                let result = (|| {
                    let secret = if secret.is_empty() {
                        stored_secret(&target)?
                    } else {
                        secret
                    };
                    if let Some(data) = data {
                        cloud::sync(&config::data_dir(), config, data, &secret)
                            .map(|value| Completed::Sync(Box::new(value)))
                    } else {
                        cloud::test(&config, &secret).map(Completed::Test)
                    }
                })();
                if tx
                    .send(Event::Cloud(Box::new(Response { target, result })))
                    .is_ok()
                {
                    unsafe {
                        PostMessageW(hwnd as HWND, WM_RESULT, 0, 0);
                    }
                }
            })
            .map_err(|_| "无法启动同步任务")?;
        self.cloud.busy = true;
        self.cloud.message = if test {
            "正在测试…"
        } else {
            "正在同步…"
        }
        .into();
        unsafe {
            self.refresh_cloud();
        }
        Ok(())
    }
    unsafe fn apply_cloud(&mut self, result: cloud::Outcome) -> Result<String, String> {
        unsafe {
            if self.collect_page().is_err() || !self.draft_matches_saved() || !self.cloud_ready() {
                return Err(EDITING.into());
            }
            let conflicts = result.conflicts;
            let mut snapshots = self.agenda_state.clone();
            let mut editors = Vec::new();
            {
                let store = self.organizer.borrow();
                let incoming = result.incoming();
                if store.data.entries != incoming.entries || store.data.focus != incoming.focus {
                    for view in std::iter::once(self.field(agenda::ID))
                        .chain(
                            self.settings_cache
                                .iter()
                                .filter_map(|page| page.fields.get(&agenda::ID).copied()),
                        )
                        .filter(|view| !view.is_null())
                    {
                        let snapshot = agenda::snapshot(view).ok_or(EDITING)?;
                        editors.push((view, snapshot.page));
                        snapshots.insert(snapshot.page, snapshot);
                    }
                    for snapshot in snapshots.values_mut() {
                        snapshot
                            .reconcile(&store.data, incoming)
                            .map_err(|_| EDITING)?;
                    }
                }
            }
            let dir = config::data_dir();
            let changed = result.apply(&dir, &mut self.saved, &mut self.organizer.borrow_mut())?;
            self.agenda_state = snapshots;
            for (view, page) in editors {
                agenda::apply_snapshot(view, &self.agenda_state[&page]);
            }
            self.draft = self.saved.clone();
            if changed {
                self.apply_saved_settings();
            }
            self.update_views();
            let label = if conflicts == 0 {
                "同步完成"
            } else {
                "同步完成，冲突事项已保留，设置冲突采用云端值"
            };
            Ok(format!(
                "{}  ·  {}",
                tr(label),
                Local::now().format("%H:%M:%S")
            ))
        }
    }
    pub(super) unsafe fn receive_cloud(&mut self, response: Response) {
        self.cloud.busy = false;
        self.cloud.next = Instant::now() + PERIOD;
        unsafe {
            self.cloud.message = if response.target != self.draft.cloud {
                String::new()
            } else {
                match response.result {
                    Ok(Completed::Test(true)) => "连接成功，已找到同步文件".into(),
                    Ok(Completed::Test(false)) => "连接成功，首次同步时将创建文件".into(),
                    Ok(Completed::Sync(result)) => {
                        self.apply_cloud(*result).unwrap_or_else(|error| {
                            self.cloud.changed();
                            error
                        })
                    }
                    Err(error) => error,
                }
            };
            self.refresh_cloud();
            self.schedule_tick();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestCredential(String);
    impl Drop for TestCredential {
        fn drop(&mut self) {
            let _ = credentials::delete(&self.0);
        }
    }

    #[test]
    fn cloud_provider_native_dropdown_survives_mouse_selection() {
        visual_checks::on_isolated_desktop(|| unsafe {
            let profile = proxy_checks::Profile::new();
            let mut app =
                visual_checks::app_for_check(true, 120, &profile.directory.join("agenda.json"));
            app.page = PAGE;
            app.render();
            let hwnd = app.hwnd;
            ShowWindow(hwnd, SW_SHOW);
            let combo = app.field(SERVICE);
            let host = app.page_host;
            let address = app.field(ADDRESS);
            let secret = app.field(SECRET);
            STATE.with(|state| *state.borrow_mut() = Some(app));
            SetFocus(combo);
            for (index, expected) in [
                (1, Service::GitHub),
                (2, Service::Gitee),
                (0, Service::WebDav),
            ] {
                set_text(address, "old-target");
                set_text(secret, "draft-only");
                SendMessageW(combo, CB_SHOWDROPDOWN, 1, 0);
                assert_ne!(SendMessageW(combo, CB_GETDROPPEDSTATE, 0, 0), 0);
                let mut info: COMBOBOXINFO = std::mem::zeroed();
                info.cbSize = size_of::<COMBOBOXINFO>() as u32;
                assert_ne!(GetComboBoxInfo(combo, &mut info), 0);
                let mut row = RECT::default();
                assert_ne!(
                    SendMessageW(
                        info.hwndList,
                        LB_GETITEMRECT,
                        index,
                        &mut row as *mut _ as isize
                    ),
                    LB_ERR as isize
                );
                let point = ((row.top + row.bottom) as isize / 2) << 16 | 12;
                SendMessageW(info.hwndList, WM_LBUTTONDOWN, 1, point);
                SendMessageW(info.hwndList, WM_LBUTTONUP, 0, point);
                STATE.with(|state| {
                    let state = state.borrow();
                    let app = state.as_ref().unwrap();
                    assert_eq!(app.draft.cloud.provider, expected);
                    assert_eq!(app.page_host, host);
                    assert_eq!(app.field(SERVICE), combo);
                    assert_ne!(IsWindow(combo), 0);
                    assert_eq!(GetFocus(), combo);
                    assert_eq!(app.field(SECRET), secret);
                    assert!(!app.cloud.has_secret_change());
                    assert!(app.draft.cloud.preferences && app.draft.cloud.entries);
                    let mut full = RECT::default();
                    let mut input = RECT::default();
                    GetWindowRect(address, &mut full);
                    GetWindowRect(secret, &mut input);
                    assert_eq!(input.right, full.right);
                    assert_eq!(input.left > full.left, expected == Service::WebDav);
                    assert_eq!(
                        GetWindowLongW(app.field(USER), GWL_STYLE) as u32 & WS_VISIBLE != 0,
                        expected == Service::WebDav
                    );
                    assert_eq!(app.text(SECRET), "");
                    assert_eq!(app.text(ADDRESS), "");
                });
            }
            let mut app = STATE.with(|state| state.borrow_mut().take().unwrap());
            DestroyWindow(hwnd);
            app.release_resources();
        });
    }

    #[test]
    fn cloud_page_preserves_drafts_and_scopes_credentials_to_saved_destination() {
        visual_checks::on_isolated_desktop(|| unsafe {
            let profile = proxy_checks::Profile::new();
            let path = profile.directory.join("config.json");
            let mut app =
                visual_checks::app_for_check(false, 96, &profile.directory.join("agenda.json"));
            app.page = PAGE;
            app.render();
            assert_ne!(
                GetWindowLongW(app.field(SECRET), GWL_STYLE) as u32 & ES_PASSWORD as u32,
                0
            );
            let target = format!(
                "https://cloud-{}.invalid/example/",
                Utc::now().timestamp_nanos_opt().unwrap()
            );
            set_text(app.field(ADDRESS), &target);
            set_text(app.field(USER), "test");
            app.cloud_input(USER);
            set_text(app.field(SECRET), "local-test-password");
            app.cloud_input(SECRET);
            assert!(!app.draft_matches_saved());
            let key = app.draft.cloud.credential().unwrap();
            assert!(credentials::read(&key).unwrap().is_none());
            let cleanup = TestCredential(key.clone());
            app.command(NAV + 4);
            app.command(NAV + PAGE as u16);
            assert_eq!(app.text(SECRET), "local-test-password");
            app.save_with_startup(|_| Ok(())).unwrap();
            assert_eq!(app.text(SECRET), "");
            assert_eq!(
                stored_secret(&app.saved.cloud).unwrap(),
                "local-test-password"
            );
            assert!(
                !std::fs::read_to_string(&path)
                    .unwrap()
                    .contains("local-test-password")
            );
            set_text(app.field(SECRET), "draft");
            app.cloud_input(SECRET);
            SendMessageW(app.field(SERVICE), CB_SETCURSEL, 1, 0);
            app.cloud_input(SERVICE);
            assert_eq!(app.text(SECRET), "");
            assert_eq!(app.text(ADDRESS), "");
            assert_eq!(app.draft.cloud.provider, Service::GitHub);
            app.discard_settings_draft();
            app.cloud_command(FORGET);
            assert!(app.cloud.forget);
            assert!(credentials::read(&key).unwrap().is_some());
            app.save_with_startup(|_| Ok(())).unwrap();
            assert!(credentials::read(&key).unwrap().is_none());
            assert!(!app.saved.cloud.automatic);
            drop(cleanup);
            DestroyWindow(app.hwnd);
            app.release_resources();
        });
    }
}
