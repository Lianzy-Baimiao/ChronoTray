mod about;
mod agenda;
mod almanac_tip;
mod appearance_settings;
mod calendar;
mod cloud_settings;
mod compatibility;
mod confirm;
mod dashboard;
mod design;
mod desktop_clock;
mod forecast;
mod history;
mod holiday_data;
mod icons;
mod interface;
#[cfg(test)]
mod interface_checks;
#[cfg(test)]
mod navigation_timing;
mod page;
mod panel;
mod panel_layout;
mod panel_settings;
#[cfg(test)]
mod proxy_checks;
mod proxy_settings;
mod quick_agenda;
mod settings;
mod settings_open;
#[cfg(test)]
mod startup_checks;
mod time_sync_settings;
mod typography;
#[cfg(test)]
mod update_checks;
#[cfg(test)]
mod visual_checks;
mod volume_tip;
mod weather_icons;
mod weather_location;
mod weather_refresh;
mod widgets;
use chrono::{Local, Utc};
use chronotray::{
    clock,
    config::{self, Appearance, ClickAction, Config, MonitorScope, Provider},
    festivals, holidays, http,
    i18n::{self, Language, tr},
    location, monitors, organizer,
    platform::{
        app_icon, clock_preview, credentials, diagnostics, displays, lunar, startup, taskbar_clock,
        wide,
    },
    popup, solar_terms,
    update::{self, UpdateStatus},
    weather,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use weather_refresh::Feedback;
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{LibraryLoader::*, Threading::*},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const CLASS: &str = "LiteTray.Settings.1";
const UI_REVISION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const SS_LEFT: i32 = 0;
const SS_ICON: i32 = 3;
const SS_RIGHT: i32 = 2;
const PANEL_CLASS: &str = "LiteTray.Calendar.1";
#[derive(Clone, Copy)]
enum PanelOrigin {
    TaskbarClock,
    Other,
}
const WM_TRAY: u32 = WM_APP + 1;
const WM_RESULT: u32 = WM_APP + 2;
const WM_SHOW_SETTINGS: u32 = WM_APP + 3;
const WM_SHOW_PANEL: u32 = WM_APP + 4;
const WM_CLOCK_ACTIVATED: u32 = WM_APP + 5;
const WM_PREVIEW_CLOCK: u32 = WM_APP + 6;
const WM_SHOW_SECONDARY: u32 = WM_APP + 7;
const WM_PREPARE_PANELS: u32 = WM_APP + 8;
const WM_APPLY_INTERFACE: u32 = WM_APP + 9;
const WM_TASKBAR_CONFIGURED: u32 = WM_APP + 10;
/// Builds kept settings pages one at a time once the window has been idle.
/// Timer messages arrive only when no input or paint is waiting.
const PREBUILD_TIMER: usize = 75;
const CLASSIC_THEME_TIMER: usize = 79;
const IDLE_TRIM_TIMER: usize = 80;
const PREBUILD_INTERVAL: u32 = 150;
const IDLE_TRIM_DELAY: u32 = 3_000;
const NAV: u16 = 100;
const SAVE: u16 = 20;
const STATUS: u16 = 900;
/// Minimize, maximize or restore, close: drawn by the settings window.
const CAPTION: u16 = 906;
const REFRESH: u16 = 30;
const UPDATE: u16 = 31;
const OPEN_RELEASE: u16 = 32;
const EXIT: u16 = 33;
const CALENDAR: u16 = 34;
const PAGES: [&str; 16] = [
    "", // Keep existing page IDs stable for navigation commands.
    "时钟显示",
    "交互与多屏",
    "城市与来源",
    "常规设置",
    "关于与更新",
    "闹钟",
    "时钟样式",
    "事项",
    "专注设置",
    "天气格式",
    "兼容性",
    "界面外观",
    "时间弹层",
    "云同步",
    "时间同步",
];
thread_local! {static STATE:RefCell<Option<App>>=const{RefCell::new(None)};}
// Independent of App's modal-dialog borrow. Each native call retains its own
// Rc, so reentrant window teardown cannot unload a module still on the stack.
thread_local! {static PREVIEW:RefCell<Option<Rc<clock_preview::Preview>>>=const{RefCell::new(None)};}
thread_local! {static TASKBAR:RefCell<Option<Rc<taskbar_clock::Service>>>=const{RefCell::new(None)};}
thread_local! {static CLASSIC_HEARTBEAT:RefCell<Option<chronotray::platform::classic_clock::HeartbeatHandle>>=const{RefCell::new(None)};}
thread_local! {static TASKBAR_CREATED:Cell<u32>=const{Cell::new(0)};}
thread_local! {static TRAY_READD:Cell<bool>=const{Cell::new(false)};}
thread_local! {static PANELS_INVALIDATED:Cell<bool>=const{Cell::new(false)};}
#[derive(Clone, Copy)]
struct Palette {
    background: HBRUSH,
    edit: HBRUSH,
    surface: HBRUSH,
    bg: u32,
    edit_bg: u32,
    text: u32,
    dark: bool,
    active: u16,
}
thread_local! {static PALETTE:Cell<Option<Palette>>=const{Cell::new(None)};}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UpdateTrigger {
    Startup,
    Manual,
}

enum Event {
    Cloud(Box<cloud_settings::Response>),
    TimeSync(Box<time_sync_settings::Response>),
    Diagnostics(Result<std::path::PathBuf, String>),
    Compatibility(Result<Box<compatibility::Snapshot>, String>),
    CompatibilityExport(Result<std::path::PathBuf, String>),
    Weather(
        Box<(
            config::WeatherConfig,
            config::ProxyConfig,
            weather::WeatherResult,
        )>,
    ),
    Update(UpdateTrigger, Result<UpdateStatus, String>),
    Holidays(i32, holidays::Outcome),
    History(u32, history::Month),
    Location(u64, Result<Vec<location::Place>, String>),
    ProxyTest(u64, config::ProxyConfig, Result<Duration, String>),
}
struct InputSnapshot {
    edits: Vec<(u16, String)>,
    weather_service: Option<(usize, bool)>,
}

struct App {
    hwnd: HWND,
    page_host: HWND,
    sidebar: HWND,
    shell_layout: Option<(i32, i32, u32)>,
    settings_key: Option<settings::PageKey>,
    settings_cache: Vec<settings::CachedPage>,
    organizer: Rc<RefCell<organizer::Store>>,
    holidays: Rc<RefCell<holidays::Catalog>>,
    history: history::Catalog,
    holiday_queue: std::collections::BTreeSet<i32>,
    holiday_active: Option<i32>,
    agenda_state: HashMap<usize, agenda::Snapshot>,
    notices: std::collections::VecDeque<organizer::Notice>,
    next_notice: Instant,
    panel_cache: Vec<HWND>,
    panel: HWND,
    preview: Option<Rc<clock_preview::Preview>>,
    desktop_clocks: desktop_clock::DesktopClocks,
    desktop_clock_error: Option<String>,
    classic_mode: bool,
    classic_clock_disabled_runtime: bool,
    taskbar: Option<Rc<taskbar_clock::Service>>,
    pending_activation: VecDeque<litetray_adapter_protocol::activation::Activation>,
    children: Vec<HWND>,
    fields: HashMap<u16, HWND>,
    font: HFONT,
    title_font: HFONT,
    background: HBRUSH,
    edit_background: HBRUSH,
    surface_background: HBRUSH,
    dpi: u32,
    page: usize,
    draft: Config,
    saved: Config,
    status: String,
    taskbar_status: Option<String>,
    weather: Option<weather::WeatherResult>,
    location: weather_location::State,
    proxy_test: proxy_settings::State,
    cloud: cloud_settings::State,
    time_sync: time_sync_settings::State,
    update: Option<Result<UpdateStatus, String>>,

    monitor_snapshot: monitors::Snapshot,
    monitor_rows: Vec<monitors::Choice>,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    weather_busy: bool,
    weather_feedback: Feedback,
    update_busy: bool,
    diagnostics_busy: bool,
    compatibility: compatibility::State,
    next_weather: Instant,
    engine: std::sync::Arc<std::sync::Mutex<weather::Engine>>,
    taskbar_created: u32,
    build: u32,
}

fn secondary_page() -> usize {
    match std::env::args().nth(2).as_deref() {
        Some("calendar") => settings::PANEL + 1,
        Some("agenda") => 9,
        Some("alarms") => 7,
        Some("timers") => 10,
        Some("clock") => 2,
        Some("weather-format") => 11,
        Some("appearance" | "interface") => appearance_settings::PAGE + 1,
        Some("cloud" | "sync") => cloud_settings::PAGE + 1,
        Some("time-sync" | "ntp") => time_sync_settings::PAGE + 1,
        Some("proxy") => proxy_settings::PAGE + 1,
        _ => 0,
    }
}
pub fn run(config: Config, mode: &str) -> Result<(), String> {
    i18n::set_language(config.language);
    unsafe {
        let profile_suffix = instance_suffix()?;
        let settings_class = format!("{CLASS}{profile_suffix}");
        let mutex_name = wide(&format!(
            "Local\\LiteTray.{}{profile_suffix}",
            std::env::var("USERNAME").unwrap_or_default(),
        ));
        let mutex = CreateMutexW(null(), 0, mutex_name.as_ptr());
        if mutex.is_null() {
            return Err("无法建立单实例锁".into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if mode == "--background" {
                CloseHandle(mutex);
                return Ok(());
            }
            let other = FindWindowW(wide(&settings_class).as_ptr(), null());
            let result = (|| {
                if other.is_null() {
                    return Err("另一个 ChronoTray 实例正在启动或退出，请稍后再试。".into());
                }
                // Sharing a profile is a single-instance invariant. A copy in
                // another directory must not silently impersonate this build.
                let running = running_executable(other)?;
                let requested = std::env::current_exe().map_err(|e| e.to_string())?;
                if !running.eq_ignore_ascii_case(&requested.to_string_lossy()) {
                    MessageBoxW(
                        null_mut(),
                        wide(&format!(
                            "另一个目录的 ChronoTray 正在运行，本次新版尚未启动。\r\n\r\n正在运行：\r\n{running}\r\n\r\n你刚打开：\r\n{}\r\n\r\n请从旧版的“常规设置 → 退出程序”或托盘菜单退出，再重新打开新版。只点窗口右上角关闭会收至托盘。",
                            requested.display()
                        )).as_ptr(),
                        wide(tr("ChronoTray · 需要先退出旧版")).as_ptr(),
                        MB_OK | MB_ICONINFORMATION,
                    );
                    return Ok(());
                }
                PostMessageW(
                    other,
                    if mode == "--show-secondary" {
                        WM_SHOW_SECONDARY
                    } else if mode == "--clock-preview" {
                        WM_PREVIEW_CLOCK
                    } else if mode == "--calendar" {
                        WM_SHOW_PANEL
                    } else {
                        WM_SHOW_SETTINGS
                    },
                    if mode == "--show-secondary" {
                        secondary_page()
                    } else {
                        0
                    },
                    0,
                );
                Ok(())
            })();
            CloseHandle(mutex);
            return result;
        }
        // An unchanged enabled preference can outlive a portable directory or
        // an installer upgrade. Only the primary, normal profile repairs startup.
        let startup_error =
            if config.start_with_windows && std::env::var_os("LITETRAY_DATA_DIR").is_none() {
                startup::set_enabled(true).err()
            } else {
                None
            };
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
        let controls = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_DATE_CLASSES | ICC_BAR_CLASSES,
        };
        InitCommonControlsEx(&controls);
        let instance = GetModuleHandleW(null());
        let class_name = wide(&settings_class);
        let panel_class = wide(PANEL_CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: app_icon::load(GetDpiForSystem().max(96), true),
            lpszClassName: class_name.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            CloseHandle(mutex);
            return Err("注册窗口失败".into());
        }
        let pwc = WNDCLASSW {
            lpfnWndProc: Some(panel_proc),
            lpszClassName: panel_class.as_ptr(),
            ..wc
        };
        RegisterClassW(&pwc);
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class_name.as_ptr(),
            wide(&format!("{} · {UI_REVISION}", tr("ChronoTray · 托盘日历"))).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1080,
            840,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            CloseHandle(mutex);
            return Err("创建设置窗口失败".into());
        }
        SetPropW(
            hwnd,
            wide("LiteTray.SettingsSurface").as_ptr(),
            1usize as HANDLE,
        );
        let dpi = GetDpiForWindow(hwnd).max(96);
        app_icon::apply(hwnd, dpi);
        let (tx, rx) = mpsc::channel();
        let build = diagnostics::windows_build();
        let classic = diagnostics::active_classic_taskbar(build);
        let mut app = App {
            hwnd,
            page_host: null_mut(),
            sidebar: null_mut(),
            shell_layout: None,
            settings_key: None,
            settings_cache: vec![],
            organizer: Rc::new(RefCell::new(organizer::Store::open(
                &config::data_dir().join("agenda.json"),
            ))),
            agenda_state: HashMap::new(),
            holidays: Rc::new(RefCell::new(holidays::Catalog::default())),
            history: Default::default(),
            holiday_queue: Default::default(),
            holiday_active: None,
            notices: std::collections::VecDeque::new(),
            next_notice: Instant::now(),
            panel_cache: vec![],
            panel: null_mut(),
            preview: None,
            desktop_clocks: desktop_clock::DesktopClocks::new(classic, build),
            desktop_clock_error: None,
            classic_mode: classic,
            classic_clock_disabled_runtime: false,
            // The Windows 10 clock is an ordinary Win32 child. It needs neither
            // the XAML adapter nor the Windows 11 module preflight and retries.
            taskbar: if classic {
                None
            } else {
                Some(Rc::new(taskbar_clock::service(
                    hwnd,
                    config.clone(),
                    taskbar_now(),
                )?))
            },
            pending_activation: VecDeque::new(),
            children: vec![],
            fields: HashMap::new(),
            font: null_mut(),
            title_font: null_mut(),
            background: null_mut(),
            edit_background: null_mut(),
            surface_background: null_mut(),
            dpi,
            page: settings::PANEL,
            saved: config.clone(),
            draft: config,
            status: startup_error
                .map(|error| format!("开机启动项未更新：{error}"))
                .unwrap_or_default(),
            taskbar_status: None,
            weather: None,
            location: Default::default(),
            proxy_test: Default::default(),
            cloud: Default::default(),
            time_sync: Default::default(),
            update: None,

            monitor_snapshot: displays::collect(),
            monitor_rows: Vec::new(),
            tx,
            rx,
            weather_busy: false,
            weather_feedback: Feedback::Idle,
            update_busy: false,
            diagnostics_busy: false,
            compatibility: Default::default(),
            next_weather: Instant::now(),
            engine: Default::default(),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            build,
        };
        TASKBAR.with(|v| *v.borrow_mut() = app.taskbar.clone());
        // Start disk checks alongside view creation. A result is consumed only
        // on the UI thread, after the message loop starts.
        if let Some(service) = &app.taskbar {
            let _ = service.tick(taskbar_now(), Local::now());
        }
        let init = Instant::now();
        app.recreate_resources();
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            app.scale(1100),
            app.scale(840),
            SWP_NOMOVE | SWP_NOZORDER,
        );
        app.weather = weather::load_cache(
            &config::data_dir().join("weather-cache.json"),
            &app.draft.weather,
            Utc::now(),
        )
        .map(|w| weather::WeatherResult {
            weather: Some(w),
            cached: true,
            fallback: false,
            attempts: vec![],
            cache_error: None,
        });
        if let Some(service) = &app.taskbar {
            service.set_weather(app.clock_weather());
        }
        let resources = init.elapsed();
        if mode == "--background" && app.saved.release_settings_cache_on_close {
            app.update_taskbar_views();
        } else {
            app.render();
        }
        let render = init.elapsed();
        app.add_tray();
        let tray = init.elapsed();
        app.start_weather(false);
        app.start_update(UpdateTrigger::Startup);
        if init.elapsed().as_millis() >= 500 {
            chronotray::event_log::record(
                "slow UI startup",
                &format!(
                    "resources {} ms, render {} ms, tray {} ms, workers {} ms",
                    resources.as_millis(),
                    (render - resources).as_millis(),
                    (tray - render).as_millis(),
                    (init.elapsed() - tray).as_millis(),
                ),
            );
        }
        STATE.with(|state| *state.borrow_mut() = Some(app));
        PostMessageW(hwnd, WM_PREPARE_PANELS, 0, 0);
        if mode != "--background" {
            if mode == "--show-secondary" {
                PostMessageW(hwnd, WM_SHOW_SECONDARY, secondary_page(), 0);
            } else if mode == "--clock-preview" {
                PostMessageW(hwnd, WM_PREVIEW_CLOCK, 0, 0);
            } else if mode == "--calendar" {
                PostMessageW(hwnd, WM_SHOW_PANEL, 0, 0);
            } else {
                PostMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
            }
        }
        SetTimer(hwnd, 1, 1000, None);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            let preview = PREVIEW.with(|p| p.borrow().clone());
            if preview.as_ref().is_some_and(|p| p.pretranslate(&message)) {
                continue;
            }
            let root = GetAncestor(message.hwnd, GA_ROOT);
            let panel = panel::owner(root);
            let is_panel = STATE.with(|s| {
                s.borrow()
                    .as_ref()
                    .is_some_and(|a| a.panel_cache.contains(&panel))
            });
            if (is_panel && IsDialogMessageW(root, &message) != 0)
                || ((message.hwnd == hwnd || IsChild(hwnd, message.hwnd) != 0)
                    && IsDialogMessageW(hwnd, &message) != 0)
            {
                continue;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        PREVIEW.with(|p| p.borrow_mut().take());
        TASKBAR.with(|p| p.borrow_mut().take());
        CLASSIC_HEARTBEAT.with(|p| p.borrow_mut().take());
        STATE.with(|s| {
            if let Some(mut app) = s.borrow_mut().take() {
                app.preview.take();
                app.taskbar.take();
                app.desktop_clocks.clear();
                app.remove_tray();
                app.close_panel();
                app.release_resources();
            }
        });
        CloseHandle(mutex);
        RoUninitialize();
        chronotray::platform::sound::stop();
        Ok(())
    }
}

impl App {
    fn scale(&self, value: i32) -> i32 {
        value * interface::layout_dpi(self.dpi) as i32 / 96
    }
    fn dark(&self) -> bool {
        match self.draft.appearance {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => system_dark(),
        }
    }
    fn bg_color(&self) -> u32 {
        design::Theme::new(self.dark()).bg
    }
    fn edit_color(&self) -> u32 {
        design::Theme::new(self.dark()).field
    }
    fn text_color(&self) -> u32 {
        design::Theme::new(self.dark()).text
    }
    unsafe fn recreate_resources(&mut self) {
        unsafe {
            self.clear_attached_panels();
            self.refresh_resources();
        }
    }
    unsafe fn refresh_resources(&mut self) {
        i18n::set_language(self.saved.language);
        let previous_interface = interface::current();
        interface::configure(&self.draft.interface);
        unsafe {
            SetWindowTextW(
                self.hwnd,
                wide(&format!("{} · {UI_REVISION}", tr("ChronoTray · 托盘日历"))).as_ptr(),
            );
            self.shell_layout = None;
            self.release_resources();
            let face = design::font_face();
            self.font = make_font(interface::text_pixels(14, self.dpi), 400, &face);
            self.title_font = make_font(interface::text_pixels(18, self.dpi), 600, &face);
            self.background = CreateSolidBrush(self.bg_color());
            self.edit_background = CreateSolidBrush(self.edit_color());
            self.surface_background = CreateSolidBrush(design::Theme::new(self.dark()).surface);
            self.publish_palette();
            interface::apply_window(self.hwnd, self.build, self.dark(), false);
            for &panel in &self.panel_cache {
                if previous_interface.font_size != self.draft.interface.font_size
                    || previous_interface.calendar_layout != self.draft.interface.calendar_layout
                    || previous_interface.panel_content != self.draft.interface.panel_content
                {
                    panel::scale_for_interface(panel);
                }
                interface::apply_window(panel, self.build, self.dark(), true);
                dashboard::refresh_theme(GetDlgItem(panel, dashboard::ID as i32), self.dark());
                agenda::resize_timer(panel::card(panel, agenda::ID), Some(self.dark()));
            }
        }
    }
    fn publish_palette(&self) {
        PALETTE.with(|p| {
            p.set(Some(Palette {
                background: self.background,
                edit: self.edit_background,
                surface: self.surface_background,
                bg: self.bg_color(),
                edit_bg: self.edit_color(),
                text: self.text_color(),
                dark: self.dark(),
                active: NAV + self.page as u16,
            }))
        });
    }
    unsafe fn release_resources(&mut self) {
        unsafe {
            for page in self.settings_cache.drain(..) {
                DestroyWindow(page.window);
            }
            self.settings_key = None;
            PALETTE.with(|p| p.set(None));
            for object in [
                self.font,
                self.title_font,
                self.background,
                self.edit_background,
                self.surface_background,
            ] {
                if !object.is_null() {
                    DeleteObject(object);
                }
            }
            self.font = null_mut();
            self.title_font = null_mut();
            self.background = null_mut();
            self.edit_background = null_mut();
            self.surface_background = null_mut();
        }
    }
    unsafe fn close_panel(&mut self) {
        unsafe {
            for panel in self.panel_cache.drain(..) {
                DestroyWindow(panel);
            }
            self.panel = null_mut();
        }
    }
    unsafe fn hide_panel(&self) {
        unsafe {
            if !self.panel.is_null() && !panel::detached(self.panel) {
                panel::hide(self.panel);
            }
        }
    }
    unsafe fn clear_attached_panels(&mut self) {
        unsafe {
            self.panel_cache.retain(|&hwnd| {
                // Moving settings to the flyout's monitor can synchronously
                // rebuild DPI resources before the focus handoff completes.
                if settings_open::activating_from(hwnd)
                    || panel::detached(hwnd)
                    || !panel::card(hwnd, agenda::ID).is_null()
                    || dashboard::editing(GetDlgItem(hwnd, dashboard::ID as i32))
                {
                    true
                } else {
                    DestroyWindow(hwnd);
                    false
                }
            });
            self.panel = null_mut();
        }
    }
    unsafe fn prewarm_panels(&mut self) {
        unsafe {
            // A clock click may have opened the flyout before this queued
            // prewarm runs. Preparing another monitor would hide it.
            if !self.panel.is_null() && IsWindowVisible(self.panel) != 0 {
                return;
            }
            let mut areas: Vec<RECT> = vec![];
            unsafe extern "system" fn collect(
                monitor: HMONITOR,
                _: HDC,
                _: *mut RECT,
                data: LPARAM,
            ) -> i32 {
                unsafe {
                    let mut info: MONITORINFO = std::mem::zeroed();
                    info.cbSize = size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(monitor, &mut info) != 0 {
                        (&mut *(data as *mut Vec<RECT>)).push(info.rcWork);
                    }
                    1
                }
            }
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(collect),
                &mut areas as *mut _ as isize,
            );
            for area in areas {
                self.prepare_panel_at(
                    popup::Rect {
                        left: area.right - 80,
                        top: area.bottom,
                        right: area.right,
                        bottom: area.bottom + 1,
                    },
                    PanelOrigin::TaskbarClock,
                );
            }
        }
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Thin Win32 control factory with position and size"
    )]
    unsafe fn control(
        &mut self,
        class: &str,
        text: &str,
        id: u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> HWND {
        #[cfg(test)]
        let _timing = navigation_timing::scope(navigation_timing::Phase::ControlCreateAndStyle);
        unsafe {
            let text = if class == "EDIT" { text } else { tr(text) };
            let sidebar = settings::main_icon(id).is_some();
            let tab = settings::is_tab(id);
            let content = !sidebar
                && !tab
                && x >= 224
                && y >= 80
                && !matches!(
                    id,
                    STATUS | SAVE | settings::DISCARD | settings::HOME_CLOCK_ACTION | 901
                );
            let style = if class == "STATIC" {
                style | 0x80 // SS_NOPREFIX: display literal '&' in translated headings.
            } else if class == "COMBOBOX" {
                style | CBS_OWNERDRAWFIXED as u32 | CBS_HASSTRINGS as u32
            } else if class == "LISTBOX" {
                (style & !WS_BORDER)
                    | LBS_OWNERDRAWFIXED as u32
                    | LBS_HASSTRINGS as u32
                    | LBS_NOINTEGRALHEIGHT as u32
            } else {
                style
            };
            let x = if sidebar || tab || matches!(id, STATUS | 901) {
                x
            } else if content {
                x - 224 + 20
            } else if x >= 224 {
                x + 24
            } else {
                x
            };
            let y = if content { y - 80 + 20 } else { y };
            let hwnd = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD
                    | WS_VISIBLE
                    | (if class == "EDIT" {
                        style & !WS_BORDER
                    } else {
                        style
                    }),
                self.scale(x),
                self.scale(y),
                self.scale(w),
                self.scale(h),
                if content {
                    self.page_host
                } else if sidebar {
                    self.sidebar
                } else {
                    self.hwnd
                },
                id as usize as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            SendMessageW(hwnd, WM_SETFONT, self.font as usize, 1);
            if content {
                SetPropW(hwnd, wide("LiteTray.Surface").as_ptr(), 1usize as HANDLE);
            }
            if class == "EDIT" {
                SetPropW(hwnd, wide("LiteTray.Field").as_ptr(), 1usize as HANDLE);
                SendMessageW(
                    hwnd,
                    EM_SETMARGINS,
                    (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                    (10 << 16) | 10,
                );
            }
            if class == "COMBOBOX" {
                design::style_combo(hwnd, self.dark(), interface::layout_dpi(self.dpi));
            }
            if class == "LISTBOX" {
                SetPropW(hwnd, wide("LiteTray.Field").as_ptr(), 1usize as HANDLE);
                SendMessageW(hwnd, LB_SETITEMHEIGHT, 0, self.scale(32) as isize);
                SetWindowTheme(
                    hwnd,
                    wide(if self.dark() {
                        "DarkMode_Explorer"
                    } else {
                        "Explorer"
                    })
                    .as_ptr(),
                    null(),
                );
            }
            if class == "BUTTON" && style & 0xf == BS_AUTOCHECKBOX as u32 {
                SetWindowTheme(
                    hwnd,
                    wide(if self.dark() {
                        "DarkMode_Explorer"
                    } else {
                        "Explorer"
                    })
                    .as_ptr(),
                    null(),
                );
            }
            if class == "BUTTON" && style & 0xf == BS_OWNERDRAW as u32 {
                SetWindowSubclass(hwnd, Some(design::hover_proc), 2, 0);
            }
            if class == "EDIT" {
                SendMessageW(hwnd, EM_SETLIMITTEXT, 2048, 0);
                widgets::style_edit(hwnd, self.dark(), interface::layout_dpi(self.dpi));
                widgets::center_edit(hwnd);
            }
            if class == "STATIC" {
                widgets::style_static(hwnd);
            } else if class == "LISTBOX"
                || class == "BUTTON" && style & 0xf == BS_AUTOCHECKBOX as u32
            {
                widgets::glass_control(hwnd);
            }
            self.children.push(hwnd);
            if id != 0 {
                self.fields.insert(id, hwnd);
            }
            hwnd
        }
    }
    unsafe fn label(&mut self, text: &str, x: i32, y: i32, w: i32, h: i32) -> HWND {
        unsafe { self.control("STATIC", text, 0, SS_LEFT as u32, x, y, w, h) }
    }
    unsafe fn button(&mut self, text: &str, id: u16, x: i32, y: i32, w: i32) -> HWND {
        unsafe {
            self.control(
                "BUTTON",
                text,
                id,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                x,
                y,
                w,
                34,
            )
        }
    }
    unsafe fn check(&mut self, label: &str, checked: bool, id: u16, x: i32, y: i32, w: i32) {
        unsafe {
            let hwnd = self.control(
                "BUTTON",
                label,
                id,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                x,
                y,
                w,
                28,
            );
            SendMessageW(
                hwnd,
                BM_SETCHECK,
                if checked { BST_CHECKED as usize } else { 0 },
                0,
            );
        }
    }
    unsafe fn combo(&mut self, items: &[&str], index: usize, id: u16, x: i32, y: i32, w: i32) {
        unsafe {
            // Keep the requested dropdown height while inserting rows. Automatic
            // integral-height sizing repeats native layout for each added item.
            let hwnd = self.control(
                "COMBOBOX",
                "",
                id,
                WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32 | CBS_NOINTEGRALHEIGHT as u32,
                x,
                y,
                w,
                220,
            );
            #[cfg(test)]
            let _timing = navigation_timing::scope(navigation_timing::Phase::ComboPopulation);
            // Native comboboxes redraw and recalculate for every inserted row,
            // even while their parent page is being prepared offscreen.
            SendMessageW(hwnd, WM_SETREDRAW, 0, 0);
            let bytes = items
                .iter()
                .map(|item| (item.encode_utf16().count() + 1) * 2)
                .sum::<usize>();
            SendMessageW(hwnd, CB_INITSTORAGE, items.len(), bytes as isize);
            for item in items {
                SendMessageW(hwnd, CB_ADDSTRING, 0, wide(tr(item)).as_ptr() as isize);
            }
            SendMessageW(hwnd, CB_SETCURSEL, index, 0);
            SendMessageW(hwnd, WM_SETREDRAW, 1, 0);
            InvalidateRect(hwnd, null(), 0);
        }
    }
    /// An installed-font picker: an optional `head` entry, then the fonts.
    /// Inserting every installed name costs more than the rest of a page,
    /// so only the current choice is added here; `widgets::font_list` adds
    /// the names when the picker is first used.
    unsafe fn font_combo(
        &mut self,
        head: Option<&str>,
        value: Option<&str>,
        id: u16,
        x: i32,
        y: i32,
        w: i32,
    ) {
        unsafe {
            let items = head.into_iter().chain(value).collect::<Vec<_>>();
            if items.is_empty() {
                // Nothing chosen and no head entry: the first installed font
                // is the selection, so the names are needed at once.
                let names = widgets::fonts();
                self.combo(
                    &names.iter().map(String::as_str).collect::<Vec<_>>(),
                    0,
                    id,
                    x,
                    y,
                    w,
                );
                return;
            }
            self.combo(&items, items.len() - 1, id, x, y, w);
            widgets::font_list(self.field(id), head.is_some());
        }
    }
    fn field(&self, id: u16) -> HWND {
        self.fields.get(&id).copied().unwrap_or(null_mut())
    }
    fn text(&self, id: u16) -> String {
        unsafe { window_text(self.field(id)) }
    }
    fn checked(&self, id: u16) -> bool {
        unsafe { SendMessageW(self.field(id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
    }
    fn selected(&self, id: u16) -> usize {
        unsafe { SendMessageW(self.field(id), CB_GETCURSEL, 0, 0).max(0) as usize }
    }
    fn input_snapshot(&self) -> InputSnapshot {
        let edits = self
            .fields
            .iter()
            .filter_map(|(&id, &hwnd)| unsafe {
                let mut name = [0u16; 32];
                let count = GetClassNameW(hwnd, name.as_mut_ptr(), 32).max(0) as usize;
                String::from_utf16_lossy(&name[..count])
                    .eq_ignore_ascii_case("Edit")
                    .then(|| (id, window_text(hwnd)))
            })
            .collect();
        let weather_service = (self.page == 3 && !self.field(410).is_null()).then(|| unsafe {
            (
                self.selected(410),
                GetWindowLongW(self.field(410), GWL_STYLE) as u32 & WS_VISIBLE != 0,
            )
        });
        InputSnapshot {
            edits,
            weather_service,
        }
    }
    unsafe fn restore_inputs(&mut self, fields: InputSnapshot) {
        unsafe {
            if fields.edits.is_empty() {
                return;
            }
            if let Some((service, expanded)) = fields.weather_service {
                SendMessageW(self.field(410), CB_SETCURSEL, service, 0);
                self.show_weather_credentials(expanded);
                page::finish(self.page_host);
            }
            for (id, value) in fields.edits {
                set_text(self.field(id), &value);
            }
            let invalid = self.collect_page().is_err();
            self.sync_draft_actions(invalid);
        }
    }
    unsafe fn set_status(&mut self, text: impl Into<String>) {
        unsafe {
            self.status = text.into();
            SetWindowTextW(self.field(STATUS), wide(&self.status).as_ptr());
        }
    }

    unsafe fn render(&mut self) {
        #[cfg(test)]
        let _timing = navigation_timing::scope(navigation_timing::Phase::Render);
        unsafe {
            let previous = PALETTE.with(Cell::get);
            self.publish_palette();
            if let Some(snapshot) = agenda::snapshot(self.field(agenda::ID)) {
                self.agenda_state.insert(snapshot.page, snapshot);
            }
            let mut rect = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rect);
            let layout_dpi = interface::layout_dpi(self.dpi);
            let width = rect.right * 96 / layout_dpi as i32 - 56;
            let height = rect.bottom * 96 / layout_dpi as i32;
            let layout = (rect.right, rect.bottom, layout_dpi);
            let rebuild_shell = self.shell_layout != Some(layout);
            let old_page = self.page_host;
            let dark = self.dark();
            // Navigation collects a page before leaving it, so its controls
            // now show the draft. Key it by those values, not by the ones it
            // was built from: a page's own edits must not discard it.
            let old_key = self
                .settings_key
                .take()
                .and_then(|key| key.collected(&self.draft));
            let next_key = settings::PageKey::new(self.page, layout, dark, &self.draft);
            if rebuild_shell {
                for page in self.settings_cache.drain(..) {
                    DestroyWindow(page.window);
                }
            }
            let cached = next_key
                .as_ref()
                .and_then(|key| self.settings_cache.iter().position(|page| &page.key == key))
                .map(|index| self.settings_cache.remove(index));
            // Keep at most one inactive instance of each kept page.
            self.settings_cache.retain(|page| {
                if page.key.page == self.page {
                    DestroyWindow(page.window);
                    false
                } else {
                    true
                }
            });
            let mut old_children = vec![];
            let mut old_fields = HashMap::new();
            // Keep the old page painted while constructing the replacement
            // under a hidden parent. Navigation/header/footer survive switches.
            self.children.retain(|&child| {
                let content = child == old_page || IsChild(old_page, child) != 0;
                if content {
                    old_children.push(child);
                }
                if rebuild_shell && !content {
                    DestroyWindow(child);
                }
                !content && !rebuild_shell
            });
            self.fields.retain(|&id, child| {
                if *child == old_page || IsChild(old_page, *child) != 0 {
                    old_fields.insert(id, *child);
                }
                !rebuild_shell
                    && IsWindow(*child) != 0
                    && *child != old_page
                    && IsChild(old_page, *child) == 0
            });
            let reused = cached.is_some();
            if let Some(cached) = cached {
                self.page_host = cached.window;
                self.children.extend(cached.children);
                self.fields.extend(cached.fields);
            } else {
                self.page_host = self.create_page_host(rect);
                self.children.push(self.page_host);
            }
            if rebuild_shell {
                let top = interface::top_navigation();
                let left = settings::page_left();
                let bounds = if top {
                    design::rect(
                        self.scale(156),
                        self.scale(32),
                        self.scale(684),
                        self.scale(38),
                    )
                } else {
                    design::rect(
                        0,
                        self.scale(settings::page_top()),
                        self.scale(settings::RAIL),
                        rect.bottom - self.scale(settings::page_top() + 16),
                    )
                };
                self.sidebar = page::create(self.hwnd, bounds);
                SetPropW(
                    self.sidebar,
                    wide("LiteTray.Sidebar").as_ptr(),
                    1usize as HANDLE,
                );
                self.children.push(self.sidebar);
                let brand = self.control(
                    "STATIC",
                    "托盘日历",
                    901,
                    SS_LEFT as u32,
                    if top { 48 } else { 46 },
                    if top { 38 } else { 12 },
                    106,
                    28,
                );
                let font = if top && i18n::english() {
                    self.font
                } else {
                    self.title_font
                };
                SendMessageW(brand, WM_SETFONT, font as usize, 1);
                self.create_navigation(width);
                ShowWindow(self.sidebar, SW_SHOWNA);
                let status = self.control(
                    "STATIC",
                    "",
                    STATUS,
                    SS_LEFT as u32,
                    left,
                    height - settings::FOOTER + 2,
                    width - left - 258,
                    settings::FOOTER - 4,
                );
                SetPropW(status, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
                let actions_y = height - (settings::FOOTER + 34) / 2;
                self.button("放弃更改", settings::DISCARD, width - 258, actions_y, 124);
                self.button("保存设置", SAVE, width - 121, actions_y, 125);
                if interface::owns_frame(self.hwnd) {
                    for index in 0..3 {
                        let button = self.control(
                            "BUTTON",
                            "",
                            CAPTION + index,
                            BS_OWNERDRAW as u32,
                            // `control` adds the content margin of 24 on this side.
                            width + 32 - 46 * (3 - i32::from(index)),
                            0,
                            46,
                            interface::CAPTION_HEIGHT,
                        );
                        SetWindowTextW(
                            button,
                            wide(tr(["最小化", "最大化", "关闭"][usize::from(index)])).as_ptr(),
                        );
                    }
                }
                self.shell_layout = Some(layout);
            }
            self.select_navigation();
            if reused {
                self.refresh_kept_page();
            } else {
                let c = self.draft.clone();
                self.build_page(&c, width + 248 - settings::page_left());
            }
            set_text(
                self.field(STATUS),
                &if matches!(self.page, 6 | 8 | 9) {
                    String::new()
                } else if self.page == compatibility::PAGE {
                    self.compatibility.footer()
                } else {
                    self.status.clone()
                },
            );
            self.sync_draft_actions(false);
            self.update_views();
            #[cfg(test)]
            let show_timing = navigation_timing::scope(navigation_timing::Phase::ShowPage);
            let swap_count = if old_page.is_null() || old_page == self.page_host {
                1
            } else {
                2
            };
            let mut hdwp = BeginDeferWindowPos(swap_count);
            if !hdwp.is_null() {
                hdwp = DeferWindowPos(
                    hdwp,
                    self.page_host,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            if !hdwp.is_null() && swap_count == 2 {
                hdwp = DeferWindowPos(
                    hdwp,
                    old_page,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW,
                );
            }
            if hdwp.is_null() || EndDeferWindowPos(hdwp) == 0 {
                SetWindowPos(
                    self.page_host,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                if swap_count == 2 {
                    ShowWindow(old_page, SW_HIDE);
                }
            }
            if !old_page.is_null() && old_page != self.page_host {
                if let Some(key) = old_key.filter(|key| key.page != self.page && !rebuild_shell) {
                    self.settings_cache.push(settings::CachedPage {
                        key,
                        window: old_page,
                        children: old_children,
                        fields: old_fields,
                    });
                } else {
                    DestroyWindow(old_page);
                }
            }
            #[cfg(test)]
            drop(show_timing);
            self.settings_key = next_key;
            let active = NAV + self.page as u16;
            if rebuild_shell || previous.is_none_or(|palette| palette.dark != dark) {
                RedrawWindow(
                    self.hwnd,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ALLCHILDREN,
                );
            } else if let Some(previous) = previous.filter(|palette| palette.active != active) {
                let from = settings::main_id((previous.active - NAV) as usize);
                let to = settings::main_id(self.page);
                if from != to {
                    InvalidateRect(self.field(from), null(), 0);
                    InvalidateRect(self.field(to), null(), 0);
                }
                for tab in [previous.active, active] {
                    if settings::is_tab(tab) {
                        InvalidateRect(self.field(tab), null(), 0);
                    }
                }
            }
            if IsWindowVisible(self.hwnd) != 0 {
                schedule_prebuild(self.hwnd);
            }
            if self.page == compatibility::PAGE && !self.compatibility.attempted {
                self.start_compatibility_check();
            }
        }
    }

    unsafe fn create_page_host(&self, client: RECT) -> HWND {
        unsafe {
            let host = page::create(
                self.hwnd,
                design::rect(
                    self.scale(settings::page_left()),
                    self.scale(settings::page_top()),
                    client.right - self.scale(settings::page_left() + 28),
                    client.bottom - self.scale(settings::page_top() + settings::FOOTER),
                ),
            );
            // Everything inside the page lies on its card.
            SetPropW(host, wide("LiteTray.Surface").as_ptr(), 1usize as HANDLE);
            host
        }
    }

    /// Fills the hidden `page_host` with the controls of `self.page`.
    unsafe fn build_page(&mut self, c: &Config, width: i32) {
        unsafe {
            match self.page {
                1 => self.clock_settings(c, width),
                settings::PANEL => self.panel_settings(c, width),
                10 => self.weather_format_settings(c, width),
                11 => self.compatibility_settings(width),
                appearance_settings::PAGE => self.interface_settings(c, width),
                2 => self.tray_settings(c, width),
                3 => self.weather_settings(c, width),
                4 => self.general_settings(c, width),
                cloud_settings::PAGE => self.cloud_settings(c, width),
                time_sync_settings::PAGE => self.time_sync_settings(c, width),
                5 => self.about_settings(c, width),

                7 => self.style_settings(c, width),
                6 | 8 | 9 => {
                    ShowScrollBar(self.page_host, SB_VERT, 0);
                    let mut bounds: RECT = std::mem::zeroed();
                    GetClientRect(self.page_host, &mut bounds);
                    let view = agenda::create(
                        self.page_host,
                        bounds,
                        self.dark(),
                        self.organizer.clone(),
                        self.page,
                        self.agenda_state.get(&self.page),
                    );
                    self.children.push(view);
                    self.fields.insert(agenda::ID, view);
                }
                _ => {}
            }
            if matches!(self.page, 1..=5 | 7 | 10..=time_sync_settings::PAGE) {
                page::finish(self.page_host);
            }
        }
    }

    /// The key of a kept page that is neither shown nor ready to be shown.
    unsafe fn pending_kept_page(&self) -> Option<settings::PageKey> {
        unsafe {
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut client);
            let layout = (client.right, client.bottom, interface::layout_dpi(self.dpi));
            if self.shell_layout != Some(layout) || self.page_host.is_null() {
                // The shell is about to be rebuilt; that render asks again.
                return None;
            }
            let dark = self.dark();
            settings::KEPT_PAGES
                .into_iter()
                .filter(|&page| page != self.page)
                .filter_map(|page| settings::PageKey::new(page, layout, dark, &self.draft))
                .find(|key| !self.settings_cache.iter().any(|kept| &kept.key == key))
        }
    }

    /// Builds one kept page that is missing or out of date, under a hidden
    /// host and off the click path; visiting it then only shows it. Returns
    /// whether the idle timer should keep running.
    unsafe fn prebuild_settings_page(&mut self) -> bool {
        unsafe {
            if IsWindowVisible(self.hwnd) == 0 || IsIconic(self.hwnd) != 0 {
                return false;
            }
            // A drag, an open list or a size loop holds the pointer; building
            // a page now would stall it. Try again on the next tick.
            if !GetCapture().is_null() {
                return true;
            }
            let Some(key) = self.pending_kept_page() else {
                return false;
            };
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut client);
            let layout_dpi = interface::layout_dpi(self.dpi);
            self.settings_cache.retain(|kept| {
                if kept.key.page == key.page {
                    DestroyWindow(kept.window);
                    false
                } else {
                    true
                }
            });
            // Builders address `page_host` and register into `children` and
            // `fields`. Lend them to the hidden page, then put the shown
            // page back: several pages reuse the same control identifiers.
            let shown = (self.page, self.page_host);
            let children = std::mem::take(&mut self.children);
            let fields = std::mem::take(&mut self.fields);
            self.page = key.page;
            self.page_host = self.create_page_host(client);
            self.children.push(self.page_host);
            let draft = self.draft.clone();
            self.build_page(
                &draft,
                client.right * 96 / layout_dpi as i32 - 56 + 248 - settings::page_left(),
            );
            let window = self.page_host;
            if matches!(self.page, settings::PANEL | appearance_settings::PAGE) {
                self.prewarm_canvas();
            }
            (self.page, self.page_host) = shown;
            self.settings_cache.push(settings::CachedPage {
                key,
                window,
                children: std::mem::replace(&mut self.children, children),
                fields: std::mem::replace(&mut self.fields, fields),
            });
            true
        }
    }

    unsafe fn trim_working_set_now() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetProcessWorkingSetSize(process: HANDLE, min_size: usize, max_size: usize) -> i32;
        }
        unsafe {
            SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }

    unsafe fn trim_idle_working_set(&self) {
        unsafe {
            if IsWindowVisible(self.hwnd) != 0
                || self.panel_cache.iter().any(|&p| IsWindowVisible(p) != 0)
                || self.preview.is_some()
            {
                return;
            }
            typography::invalidate();
            Self::trim_working_set_now();
        }
    }

    unsafe fn schedule_idle_trim(&self) {
        unsafe {
            if self.saved.release_settings_cache_on_close && IsWindowVisible(self.hwnd) == 0 {
                SetTimer(self.hwnd, IDLE_TRIM_TIMER, IDLE_TRIM_DELAY, None);
            }
        }
    }

    unsafe fn release_settings_cache(&mut self) {
        unsafe {
            KillTimer(self.hwnd, PREBUILD_TIMER);
            KillTimer(self.hwnd, IDLE_TRIM_TIMER);
            for page in self.settings_cache.drain(..) {
                DestroyWindow(page.window);
            }
            let old_page = self.page_host;
            if !old_page.is_null() {
                self.children
                    .retain(|&child| child != old_page && IsChild(old_page, child) == 0);
                self.fields
                    .retain(|_, child| *child != old_page && IsChild(old_page, *child) == 0);
                DestroyWindow(old_page);
                self.page_host = null_mut();
            }
            self.settings_key = None;
            typography::invalidate();
            if self.panel_cache.iter().all(|&p| IsWindowVisible(p) == 0)
                && self.preview.is_none()
            {
                Self::trim_working_set_now();
            }
        }
    }

    fn collect_page(&mut self) -> Result<(), String> {
        #[cfg(test)]
        let _timing = navigation_timing::scope(navigation_timing::Phase::CollectPage);
        if self.page_host.is_null() || unsafe { IsWindow(self.page_host) == 0 } {
            return Ok(());
        }
        let mut c = self.draft.clone();
        match self.page {
            cloud_settings::PAGE => c.cloud = self.collect_cloud(),
            time_sync_settings::PAGE => c.time_sync = self.collect_time_sync(),
            1 => {
                c.clock.top_line = self.text(201);
                c.clock.bottom_line = self.text(202);
                c.clock.date_format = self.text(214);
                let pattern = self.text(215);
                if pattern != clock::effective_time_pattern(&c.clock) {
                    c.clock.time_format = pattern;
                    c.clock.show_seconds = false;
                }
                c.clock.compact_two_lines = self.selected(settings::COMPACT_LAYOUT) == 1;
                c.clock.width = if self.text(207).trim().is_empty() {
                    0
                } else {
                    self.text(207)
                        .parse()
                        .map_err(|_| "宽度留空自动，或填写 80–600")?
                };
            }
            settings::PANEL => {
                self.collect_panel(&mut c);
            }
            10 => c.clock.weather_format = self.text(settings::WEATHER_FORMAT),
            2 => {
                c.clock.volume_scroll = self.checked(settings::VOLUME_SCROLL);
                c.clock.volume_mute = self.checked(settings::VOLUME_MUTE);
                c.clock.click_action = if self.selected(208) == 0 {
                    ClickAction::CalendarWeather
                } else {
                    ClickAction::SystemCalendar
                };
                c.tray.scope = match self.selected(301) {
                    0 => MonitorScope::All,
                    1 => MonitorScope::Primary,
                    _ => MonitorScope::Selected,
                };
                let copy_icons = self.checked(308);
                // The checkbox represents two legacy flags. Merely viewing
                // their combined state must not rewrite either saved flag.
                if copy_icons != (c.tray.enabled && c.tray.show_icons) {
                    c.tray.enabled = copy_icons;
                    c.tray.show_icons = copy_icons;
                }
                let selected = (0..self.monitor_rows.len())
                    .map(|i| unsafe { SendMessageW(self.field(305), LB_GETSEL, i, 0) > 0 })
                    .collect::<Vec<_>>();
                c.tray.selected_devices = monitors::collect_choices(
                    &self.monitor_rows,
                    &selected,
                    &c.tray.selected_devices,
                )?;
            }
            3 => {
                c.weather.enabled = self.checked(400);
                self.location.query = self.text(weather_location::QUERY);
                c.weather.refresh_minutes =
                    self.text(414).parse().map_err(|_| "刷新间隔必须是整数")?;
                c.weather.timeout_seconds = self.text(415).parse().map_err(|_| "超时必须是整数")?;
                c.weather.qweather_host = self.text(416).trim().into();
            }
            4 => {
                c.proxy = self.collect_proxy()?;
                c.start_with_windows = self.checked(502);
                c.release_settings_cache_on_close = self.checked(settings::RELEASE_SETTINGS_CACHE);
                c.language = match self.selected(settings::LANGUAGE) {
                    1 => Language::ZhCn,
                    2 => Language::En,
                    _ => Language::System,
                };
            }
            appearance_settings::PAGE => {
                c.interface = self.collect_interface()?;
                c.appearance = match self.selected(501) {
                    0 => Appearance::System,
                    1 => Appearance::Light,
                    _ => Appearance::Dark,
                };
            }
            5 => {
                c.updates.include_prerelease = self.checked(602);
                c.updates.check_on_startup = self.checked(603);
            }
            7 => {
                use litetray_adapter_protocol::clock::Alignment;
                c.clock.font_family = self.text(205);
                c.clock.font_size = self.text(206).parse().map_err(|_| "字号必须是整数")?;
                c.clock.top_color = self.text(801).trim().into();
                c.clock.bottom_color = self.text(802).trim().into();
                c.clock.alignment = match self.selected(803) {
                    1 => Alignment::Left,
                    2 => Alignment::Center,
                    3 => Alignment::Right,
                    _ => Alignment::Native,
                };
                c.clock.tooltip_line = self.text(804).replace("\r\n", "\n");
                for (line, id, label) in [
                    (&mut c.clock.top_style, 806, "第一行"),
                    (&mut c.clock.bottom_style, 809, "第二行"),
                ] {
                    let family = self.text(id).trim().to_owned();
                    line.font_family =
                        (!family.is_empty() && family != tr("沿用公共字体")).then_some(family);
                    let size = self.text(id + 1);
                    line.font_size = if size.trim().is_empty() || size == tr("沿用") {
                        None
                    } else {
                        Some(
                            size.trim()
                                .parse()
                                .map_err(|_| format!("{label}字号应为整数或留空"))?,
                        )
                    };
                    line.alignment = match self.selected(id + 2) {
                        0 => None,
                        2 => Some(Alignment::Left),
                        3 => Some(Alignment::Center),
                        4 => Some(Alignment::Right),
                        _ => Some(Alignment::Native),
                    };
                }
            }
            _ => {}
        }
        // Full validation belongs to Save; adding a keyed provider is possible before entering its Host.
        self.draft = c;
        Ok(())
    }
    fn draft_matches_saved(&self) -> bool {
        !self.cloud.has_secret_change()
            && serde_json::to_value(&self.draft).ok() == serde_json::to_value(&self.saved).ok()
    }
    unsafe fn sync_draft_actions(&self, invalid: bool) {
        let show = !matches!(self.page, 6 | 8 | 9 | 11) && (invalid || !self.draft_matches_saved());
        unsafe {
            for id in [SAVE, settings::DISCARD] {
                let button = self.field(id);
                if (GetWindowLongW(button, GWL_STYLE) as u32 & WS_VISIBLE != 0) != show {
                    ShowWindow(button, if show { SW_SHOWNA } else { SW_HIDE });
                }
            }
        }
    }
    unsafe fn finish_settings(&mut self, exiting: bool) -> bool {
        unsafe {
            let collected = self.collect_page();
            if collected.is_ok() && self.draft_matches_saved() {
                return true;
            }
            let prompt = if exiting {
                confirm::Prompt::Exit
            } else {
                confirm::Prompt::Close
            };
            match confirm::show(self, prompt) {
                IDYES => match self.save() {
                    Ok(()) => true,
                    Err(error) => {
                        self.set_status(error);
                        false
                    }
                },
                IDNO => {
                    self.discard_settings_draft();
                    true
                }
                _ => false,
            }
        }
    }
    fn monitor_summary(&self) -> String {
        let result = monitors::resolve(&self.draft.tray, &self.monitor_snapshot);
        let mut text = if i18n::english() {
            format!("{} displays selected", result.devices.len())
        } else {
            format!("已选 {} 个显示器", result.devices.len())
        };
        if !result.pending.is_empty() {
            text.push_str(&if i18n::english() {
                format!(
                    "\r\n{} unavailable selections are kept for disconnected displays.",
                    result.pending.len()
                )
            } else {
                format!(
                    "\r\n{} 项尚未匹配；未连接的选择会保留。",
                    result.pending.len()
                )
            });
        }
        if let Some(warning) = result.warnings.first() {
            text.push_str(&format!("\r\n{warning}"));
        }
        text
    }
    unsafe fn refresh_displays(&mut self) -> bool {
        unsafe {
            let snapshot = displays::collect();
            let layout_changed = !monitors::same_panel_layout(&self.monitor_snapshot, &snapshot);
            if self.page == 2 {
                // An unidentified row cannot be persisted. Clear only those
                // temporary selections so Refresh can recover a missing ID.
                for (index, row) in self.monitor_rows.iter().enumerate() {
                    if row.id.is_none() {
                        SendMessageW(self.field(305), LB_SETSEL, 0, index as isize);
                    }
                }
            }
            if self.page == 2
                && let Err(error) = self.collect_page()
            {
                self.set_status(error);
                return layout_changed;
            }
            self.monitor_snapshot = snapshot;
            self.sync_desktop_clocks();
            if self.page == 2 {
                self.render();
            }
            self.schedule_tick();
            layout_changed
        }
    }
    unsafe fn save(&mut self) -> Result<(), String> {
        unsafe {
            self.save_with_hooks(
                startup::set_enabled,
                chronotray::platform::time_sync::configure_task,
            )
        }
    }
    #[cfg(test)]
    unsafe fn save_with_startup(
        &mut self,
        set_startup: impl FnMut(bool) -> Result<(), String>,
    ) -> Result<(), String> {
        unsafe { self.save_with_hooks(set_startup, |_| Ok(())) }
    }
    unsafe fn save_with_hooks(
        &mut self,
        mut set_startup: impl FnMut(bool) -> Result<(), String>,
        mut set_time_sync_task: impl FnMut(
            chronotray::platform::time_sync::TaskChange,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        use chronotray::platform::time_sync::TaskChange;
        unsafe {
            self.collect_page()?;
            self.draft.validate()?;

            let old = self.saved.clone();
            if self.draft.start_with_windows
                || old.start_with_windows != self.draft.start_with_windows
            {
                set_startup(self.draft.start_with_windows)?;
            }
            let time_sync_task_changed = old.time_sync.automatic != self.draft.time_sync.automatic
                || (self.draft.time_sync.automatic
                    && old.time_sync.interval != self.draft.time_sync.interval);
            if time_sync_task_changed {
                let change = if self.draft.time_sync.automatic {
                    TaskChange::Enable(self.draft.time_sync.interval)
                } else {
                    TaskChange::Disable
                };
                if let Err(error) = set_time_sync_task(change) {
                    if old.start_with_windows != self.draft.start_with_windows {
                        let _ = set_startup(old.start_with_windows);
                    }
                    return Err(error);
                }
            }
            if let Err(error) = self.save_config_and_credentials() {
                if old.start_with_windows != self.draft.start_with_windows {
                    set_startup(old.start_with_windows)
                        .map_err(|rollback| format!("{error}；恢复开机启动设置失败：{rollback}"))?;
                }
                if time_sync_task_changed {
                    let rollback = if old.time_sync.automatic {
                        TaskChange::Enable(old.time_sync.interval)
                    } else {
                        TaskChange::Disable
                    };
                    let _ = set_time_sync_task(rollback);
                }
                return Err(error);
            }
            self.saved = self.draft.clone();
            self.cloud.changed();
            self.time_sync.invalidate_cached_status();
            self.apply_saved_settings();
            Ok(())
        }
    }
    unsafe fn sync_taskbar_mode(&mut self) -> bool {
        let classic = diagnostics::active_classic_taskbar(self.build);
        if classic == self.classic_mode {
            return false;
        }
        chronotray::event_log::record(
            "taskbar mode",
            if classic {
                "switched to classic taskbar"
            } else {
                "switched to Windows 11 taskbar"
            },
        );
        self.classic_mode = classic;
        self.classic_clock_disabled_runtime = false;
        self.taskbar_status = None;
        self.desktop_clock_error = None;
        if classic {
            if let Some(service) = self.taskbar.take() {
                let mut disabled = self.saved.clone();
                disabled.tray.clock_enabled = false;
                disabled.tray.enabled = false;
                let _ = service.configure(disabled, taskbar_now());
            }
            TASKBAR.with(|slot| *slot.borrow_mut() = None);
            self.desktop_clocks.clear();
            CLASSIC_HEARTBEAT.with(|slot| *slot.borrow_mut() = None);
            self.desktop_clocks = desktop_clock::DesktopClocks::new(true, self.build);
        } else {
            self.desktop_clocks.clear();
            CLASSIC_HEARTBEAT.with(|slot| *slot.borrow_mut() = None);
            self.desktop_clocks = desktop_clock::DesktopClocks::new(false, self.build);
            if let Ok(service) =
                taskbar_clock::service(self.hwnd, self.saved.clone(), taskbar_now())
            {
                let service = Rc::new(service);
                TASKBAR.with(|slot| *slot.borrow_mut() = Some(service.clone()));
                self.taskbar = Some(service);
            }
        }
        unsafe {
            for page in self.settings_cache.drain(..) {
                DestroyWindow(page.window);
            }
            self.start_compatibility_check();
            self.update_taskbar_views();
            self.schedule_tick();
            if matches!(self.page, 1 | 2 | 7 | compatibility::PAGE) {
                self.render();
            }
        }
        true
    }

    unsafe fn apply_saved_settings(&mut self) {
        unsafe {
            self.classic_clock_disabled_runtime = false;
            if self.classic_mode {
                self.desktop_clocks.reset_retry(false);
            }
            self.clear_weather_feedback();
            if self.location.active.is_none()
                && self
                    .location
                    .results
                    .iter()
                    .any(|place| place.matches(&self.saved.weather))
            {
                self.location.message = "位置已保存。".into();
            }
            self.status = match self
                .taskbar
                .as_ref()
                .map(|s| s.configure(self.saved.clone(), taskbar_now()))
                .transpose()
            {
                Ok(_) => "设置已保存".into(),
                Err(error) => format!("设置已保存；任务栏恢复尚未完成：{error}"),
            };
            PostMessageW(self.hwnd, WM_TASKBAR_CONFIGURED, 0, 0);
            self.engine = Default::default();
            {
                // Saving rebuilds every control; show only the finished frame.
                let _cover = interface::FrameCover::show(self.hwnd);
                self.recreate_resources();
                self.render();
                RedrawWindow(
                    self.hwnd,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
                );
            }
            self.next_weather = Instant::now();
            self.start_weather(true);
            self.schedule_tick();
        }
    }
    fn clock_weather(&self) -> Option<&weather::WeatherResult> {
        self.weather_for(&self.saved)
    }

    fn weather_for(&self, config: &Config) -> Option<&weather::WeatherResult> {
        self.weather.as_ref().filter(|result| {
            config.weather.enabled
                && result.weather.as_ref().is_none_or(|w| {
                    w.city == config.weather.city
                        && w.latitude == config.weather.latitude
                        && w.longitude == config.weather.longitude
                })
        })
    }

    fn clock_enabled(&self) -> bool {
        if self.classic_mode {
            return self.saved.tray.clock_enabled && !self.classic_clock_disabled_runtime;
        }
        self.taskbar
            .as_ref()
            .map(|service| service.snapshot())
            .filter(|state| state.status != chronotray::taskbar_service::Status::Busy)
            .map_or(self.saved.tray.clock_enabled, |state| state.clock_enabled)
    }

    unsafe fn sync_desktop_clocks(&mut self) {
        use chronotray::taskbar_service::Status;
        let snapshot = self.taskbar.as_ref().map(|service| service.snapshot());
        if snapshot
            .as_ref()
            .is_some_and(|state| state.status == Status::Busy)
        {
            return;
        }
        // Runtime disable still applies if persisting the preference failed.
        let classic = self.classic_mode;
        let clock_active = self.clock_enabled();
        let enabled = if classic {
            clock_active || (self.saved.tray.enabled && self.saved.tray.show_icons)
        } else {
            snapshot.is_some_and(|state| state.clock_enabled && state.status == Status::Unsupported)
        };
        if !enabled {
            self.desktop_clocks.clear();
            CLASSIC_HEARTBEAT.with(|slot| *slot.borrow_mut() = None);
            self.desktop_clock_error = None;
            return;
        }
        let now = Local::now();
        let frame = clock::frame_with_weather(&self.saved.clock, self.clock_weather(), now);
        let effective;
        let config_ref = if classic && self.classic_clock_disabled_runtime {
            let mut copy = self.saved.clone();
            copy.tray.clock_enabled = false;
            effective = copy;
            &effective
        } else {
            &self.saved
        };
        self.desktop_clock_error = unsafe {
            self.desktop_clocks.sync(
                self.hwnd,
                config_ref,
                &self.monitor_snapshot,
                &frame,
                now,
                if classic {
                    dark_preference("SystemUsesLightTheme")
                } else {
                    self.dark()
                },
            )
        }
        .err();
        if classic {
            let handle = self.desktop_clocks.heartbeat_handle();
            CLASSIC_HEARTBEAT.with(|slot| *slot.borrow_mut() = handle);
        }
    }

    fn desktop_clock_message(&self) -> &'static str {
        if self.desktop_clock_error.is_some() {
            "独立时钟显示失败，请在时钟设置中查看详情。"
        } else if self.desktop_clocks.is_empty() {
            "所选屏幕当前不可用，可在交互与多屏中更改显示范围。"
        } else {
            "独立时钟显示在所选屏幕的任务栏上方，点击可打开 ChronoTray 日历。"
        }
    }

    unsafe fn update_views(&mut self) {
        #[cfg(test)]
        let _timing = navigation_timing::scope(navigation_timing::Phase::UpdateViews);
        unsafe {
            if !self.page_host.is_null() {
                agenda::tick(self.field(agenda::ID));
                if matches!(self.page, settings::PANEL | appearance_settings::PAGE) {
                    self.update_canvas();
                }
                self.update_clock_samples();
                self.update_tooltip_sample();
                if matches!(self.page, 1 | 7 | 10) && IsWindowVisible(self.hwnd) != 0 {
                    let preview = self.field(widgets::PREVIEW);
                    if !preview.is_null() {
                        widgets::refresh_preview_tooltip(preview);
                        InvalidateRect(preview, null(), 0);
                    }
                }
            }
            self.update_taskbar_views();
            if let Some(preview) = &self.preview {
                let _ = preview.update(&clock::frame_with_weather(
                    &self.draft.clock,
                    self.clock_weather(),
                    Local::now(),
                ));
            }
            for &panel in &self.panel_cache {
                self.update_panel(GetDlgItem(panel, dashboard::ID as i32));
                let timer = panel::timer(panel);
                if !timer.is_null() && IsWindowVisible(panel) != 0 {
                    agenda::tick(timer);
                }
            }
        }
    }
    unsafe fn update_taskbar_views(&mut self) {
        unsafe {
            self.sync_desktop_clocks();
            self.refresh_compatibility_status();
            self.update_home_clock_controls();
            if self.page == 1 && self.classic_mode {
                let enabled = self.clock_enabled();
                set_text(
                    self.field(212),
                    if enabled {
                        "重新应用"
                    } else {
                        "启用任务栏时钟"
                    },
                );
                EnableWindow(self.field(213), i32::from(enabled));
                let status = self
                    .desktop_clock_error
                    .clone()
                    .unwrap_or_else(|| tr(self.desktop_clocks.classic_status(enabled)).to_owned());
                if self.taskbar_status.as_ref() != Some(&status) {
                    self.taskbar_status = Some(status.clone());
                    self.set_status(status);
                }
            }
            if let Some(taskbar) = &self.taskbar {
                taskbar.set_weather(self.clock_weather());
                if self.page == 1 {
                    let state = taskbar.snapshot();
                    set_text(
                        self.field(212),
                        if self.saved.tray.clock_enabled {
                            "重新应用"
                        } else {
                            "启用任务栏时钟"
                        },
                    );
                    EnableWindow(
                        self.field(212),
                        i32::from(!matches!(
                            state.status,
                            chronotray::taskbar_service::Status::Preparing
                                | chronotray::taskbar_service::Status::Busy
                        )),
                    );
                    set_text(
                        self.field(213),
                        if state.status == chronotray::taskbar_service::Status::Unsupported
                            && state.clock_enabled
                        {
                            "关闭独立时钟"
                        } else {
                            "恢复系统时钟"
                        },
                    );
                    EnableWindow(self.field(213), i32::from(state.clock_enabled));
                    let status = if state.status == chronotray::taskbar_service::Status::Unsupported
                        && state.clock_enabled
                    {
                        let message = tr(self.desktop_clock_message());
                        match self.desktop_clock_error.as_ref().or(state.reason.as_ref()) {
                            Some(reason) => format!("{message}\r\n{reason}"),
                            None => message.to_owned(),
                        }
                    } else {
                        state.text()
                    };
                    if self.taskbar_status.as_ref() != Some(&status) {
                        self.taskbar_status = Some(status.clone());
                        self.set_status(status);
                    }
                }
            }
        }
    }
    unsafe fn start_weather(&mut self, force: bool) {
        unsafe {
            if self.weather_busy || !self.saved.weather.enabled {
                return;
            }
            let config = self.saved.weather.clone();
            let proxy = self.saved.proxy.clone();
            let client = match http::Client::with_proxy(config.timeout_seconds, &proxy) {
                Ok(client) => client,
                Err(error) => {
                    if self.weather_feedback.is_refreshing() {
                        self.finish_weather_feedback(None);
                    } else {
                        self.set_status(tr(&error));
                    }
                    return;
                }
            };
            self.weather_busy = true;
            self.next_weather = Instant::now()
                + Duration::from_secs(self.saved.weather.refresh_minutes as u64 * 60);
            let sender = self.tx.clone();
            let window = self.hwnd as usize;
            let engine = self.engine.clone();
            thread::spawn(move || {
                let result = engine.lock().unwrap_or_else(|p| p.into_inner()).refresh(
                    &client,
                    &credentials::WindowsSecrets,
                    &config,
                    &config::data_dir().join("weather-cache.json"),
                    Utc::now(),
                    force,
                );
                let _ = sender.send(Event::Weather(Box::new((config, proxy, result))));
                PostMessageW(window as HWND, WM_RESULT, 0, 0);
            });
        }
    }
    fn update_message(&self) -> String {
        if self.update_busy {
            return tr("正在连接 GitHub 检查更新…").into();
        }
        match &self.update {
            Some(Ok(status)) => status.text(),
            Some(Err(error)) => tr(error).into(),
            None => String::new(),
        }
    }
    unsafe fn start_update(&mut self, trigger: UpdateTrigger) {
        unsafe {
            let startup = trigger == UpdateTrigger::Startup;
            if self.update_busy
                || (startup && (!self.saved.updates.check_on_startup || self.update.is_some()))
            {
                return;
            }
            if !startup && let Err(e) = self.collect_page() {
                self.set_status(e);
                return;
            }
            self.update_busy = true;
            if !startup && self.page != 5 {
                self.set_status(self.update_message());
            }
            set_text(self.field(608), &self.update_message());
            let config = self.draft.updates.clone();
            let proxy = self.saved.proxy.clone();
            let sender = self.tx.clone();
            let window = self.hwnd as usize;
            thread::spawn(move || {
                let result =
                    http::Client::with_proxy(15, &proxy).and_then(|client| match trigger {
                        UpdateTrigger::Startup => update::check_on_startup(&client, &config),
                        UpdateTrigger::Manual => update::check_current(&client, &config),
                    });
                let _ = sender.send(Event::Update(trigger, result));
                PostMessageW(window as HWND, WM_RESULT, 0, 0);
            });
        }
    }
    unsafe fn receive(&mut self) {
        unsafe {
            while let Ok(event) = self.rx.try_recv() {
                match event {
                    Event::Compatibility(result) => self.receive_compatibility(result),
                    Event::CompatibilityExport(result) => self.receive_compatibility_export(result),
                    Event::Diagnostics(result) => {
                        self.diagnostics_busy = false;
                        match result {
                            Ok(path) => self.set_status(if i18n::english() {
                                format!("Diagnostics saved: {}", path.display())
                            } else {
                                format!("诊断已保存：{}", path.display())
                            }),
                            Err(error) => self.set_status(error),
                        }
                    }
                    Event::Cloud(response) => self.receive_cloud(*response),
                    Event::TimeSync(response) => self.receive_time_sync(*response),
                    Event::Location(serial, result) => self.receive_location(serial, result),
                    Event::ProxyTest(serial, proxy, result) => {
                        self.receive_proxy_test(serial, proxy, result)
                    }
                    Event::History(month, data) => self.receive_history(month, data),
                    Event::Holidays(year, result) => {
                        self.holiday_active = None;
                        self.holidays.borrow_mut().apply(year, result);
                        self.update_views();
                        self.start_next_holiday();
                    }
                    Event::Weather(response) => {
                        let (request_config, request_proxy, result) = *response;
                        self.weather_busy = false;
                        if serde_json::to_value(&request_config).ok()
                            != serde_json::to_value(&self.saved.weather).ok()
                            || request_proxy != self.saved.proxy
                        {
                            self.start_weather(true);
                            continue;
                        }
                        if self.page == 3 {
                            self.set_status(result.status());
                        }
                        self.finish_weather_feedback(Some(&result));
                        self.weather = Some(result);
                        self.update_views();
                        if !self.update_busy {
                            self.schedule_idle_trim();
                        }
                    }
                    Event::Update(trigger, result) => {
                        let showing_progress = trigger == UpdateTrigger::Manual
                            && self.status == self.update_message();
                        self.update_busy = false;
                        let available = matches!(result, Ok(UpdateStatus::Available(_)));
                        self.update = Some(result);
                        let message = self.update_message();
                        set_text(self.field(608), &message);
                        if available || showing_progress {
                            self.set_status(message);
                        }
                        if !self.weather_busy {
                            self.schedule_idle_trim();
                        }
                    }
                }
            }
        }
    }
    unsafe fn schedule_tick(&self) {
        unsafe {
            let visible = IsWindowVisible(self.hwnd) != 0
                || self.panel_cache.iter().any(|&p| IsWindowVisible(p) != 0)
                || !self.desktop_clocks.is_empty()
                || self.preview.as_ref().is_some_and(|p| p.visible());
            let now = Local::now();
            let interval = if visible {
                clock::next_tick_millis(
                    clock::needs_second_ticks(&self.draft.clock)
                        || clock::needs_second_ticks(&self.saved.clock),
                    now,
                )
            } else {
                60_000
            };
            // An existing native preview owns a leased clock session even
            // while hidden; keep updates within its heartbeat budget.
            let interval = if let Some(preview) = &self.preview {
                interval.min(preview.tick_millis())
            } else {
                interval
            };
            let interval = if let Some(service) = &self.taskbar {
                interval.min(service.tick_millis(now))
            } else {
                interval
            };
            let interval = if !self.notices.is_empty()
                || self
                    .organizer
                    .borrow()
                    .data
                    .timers
                    .iter()
                    .any(|t| t.due.is_some())
                || self
                    .organizer
                    .borrow()
                    .data
                    .entries
                    .iter()
                    .any(|e| e.enabled && !e.done && e.remind_minutes.is_some())
            {
                interval.min(1000)
            } else {
                interval
            };
            let interval = if self.classic_mode
                && (self.clock_enabled() || self.saved.tray.enabled && self.saved.tray.show_icons)
            {
                // Also rediscover clocks when Explorer recreated just a child window.
                interval.min(2000)
            } else if self.saved.tray.enabled && self.saved.tray.show_icons {
                interval.min(10000)
            } else {
                interval
            };
            let interval = self.cloud.interval(interval, self.saved.cloud.automatic);
            SetTimer(self.hwnd, 1, interval, None);
        }
    }
    unsafe fn organizer_tick(&mut self) {
        unsafe {
            let result = self.organizer.borrow_mut().tick(Utc::now());
            match result {
                Ok(notices) => {
                    if !notices.is_empty() {
                        self.notices.extend(notices);
                        agenda::refresh(self.field(agenda::ID));
                    }
                }
                Err(error) => self.set_status(format!("提醒暂未发送，保存失败：{error}")),
            }
            if Instant::now() < self.next_notice {
                return;
            }
            let Some(notice) = self.notices.pop_front() else {
                return;
            };
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.hwnd;
            data.uID = 1;
            data.uFlags = NIF_INFO;
            data.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME | NIIF_NOSOUND;
            let sound = self.organizer.borrow().data.sound.clone();
            if let Err(error) = chronotray::platform::sound::play(&sound, false) {
                self.set_status(error);
            }
            for (target, source) in data
                .szInfoTitle
                .iter_mut()
                .take(63)
                .zip(notice.title.encode_utf16())
            {
                *target = source;
            }
            for (target, source) in data
                .szInfo
                .iter_mut()
                .take(255)
                .zip(notice.body.encode_utf16())
            {
                *target = source;
            }
            if Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
                self.set_status("Windows 通知暂不可用，请在“闹钟”中查看提醒记录");
            }
            self.next_notice = Instant::now() + Duration::from_secs(8);
        }
    }
    unsafe fn add_tray(&self) {
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.hwnd;
            data.uID = 1;
            data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            data.uCallbackMessage = WM_TRAY;
            data.hIcon = app_icon::load(self.dpi, false);
            let tip = wide(tr("ChronoTray · 托盘日历\n左键展开面板，右键打开菜单"));
            for (dest, src) in data.szTip.iter_mut().zip(tip) {
                *dest = src;
            }
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 && Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
                TRAY_READD.with(|pending| pending.set(true));
                SetTimer(self.hwnd, 2, 2000, None);
            }
        }
    }
    unsafe fn remove_tray(&self) {
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.hwnd;
            data.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }
    unsafe fn tray_menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(
                menu,
                MF_STRING,
                CALENDAR as usize,
                wide(tr("日历与天气")).as_ptr(),
            );
            AppendMenuW(menu, MF_STRING, 40, wide(tr("设置")).as_ptr());
            AppendMenuW(
                menu,
                MF_STRING,
                UPDATE as usize,
                wide(tr("检查更新")).as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, EXIT as usize, wide(tr("退出")).as_ptr());
            let mut point = std::mem::zeroed();
            GetCursorPos(&mut point);
            SetForegroundWindow(self.hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);
            if command != 0 {
                PostMessageW(self.hwnd, WM_COMMAND, command as usize, 0);
            }
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
        }
    }
    unsafe fn update_panel(&self, view: HWND) {
        // The layout editor can preview its two calendar switches. Match the
        // current weather to the city for which it was actually fetched.
        let clock = if self.page == settings::PANEL {
            &self.draft.clock
        } else {
            &self.saved.clock
        };
        unsafe {
            dashboard::update_with_calendar(
                view,
                &self.saved,
                self.clock_weather(),
                self.weather_busy,
                self.weather_feedback,
                clock.show_lunar,
                clock.show_almanac,
            )
        }
    }
    unsafe fn show_panel(&mut self) {
        unsafe {
            // Prefer the actual tray icon bounds for keyboard activation too.
            let id = NOTIFYICONIDENTIFIER {
                cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                guidItem: std::mem::zeroed(),
            };
            let mut rect: RECT = std::mem::zeroed();
            if Shell_NotifyIconGetRect(&id, &mut rect) < 0 {
                let mut point = POINT { x: 0, y: 0 };
                GetCursorPos(&mut point);
                rect = RECT {
                    left: point.x,
                    top: point.y,
                    right: point.x.saturating_add(1),
                    bottom: point.y.saturating_add(1),
                };
            }
            self.show_panel_at(
                popup::Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                },
                PanelOrigin::Other,
            );
        }
    }
    unsafe fn show_panel_at(&mut self, anchor: popup::Rect, origin: PanelOrigin) {
        unsafe { self.show_panel_at_edge(anchor, origin, None) }
    }
    unsafe fn show_panel_at_edge(
        &mut self,
        anchor: popup::Rect,
        origin: PanelOrigin,
        edge: Option<popup::Edge>,
    ) {
        unsafe {
            let started = Instant::now();
            let Some(hwnd) = self.prepare_panel_at_edge(anchor, origin, edge) else {
                return;
            };
            if IsWindowVisible(hwnd) != 0 {
                panel::hide(hwnd);
                return;
            }
            let view = GetDlgItem(hwnd, dashboard::ID as i32);
            self.update_panel(view);
            let timer = panel::timer(hwnd);
            if !timer.is_null() {
                agenda::refresh(timer);
            }
            panel::open(hwnd, anchor, true);
            PostMessageW(self.hwnd, history::REQUEST, 0, 0);
            self.schedule_tick();
            // Integer window property is inspectable without disk I/O on the click path.
            SetPropW(
                hwnd,
                wide("LiteTray.OpenMicros").as_ptr(),
                started.elapsed().as_micros().max(1) as usize as HANDLE,
            );
        }
    }
    unsafe fn prepare_panel_at(
        &mut self,
        anchor: popup::Rect,
        origin: PanelOrigin,
    ) -> Option<HWND> {
        unsafe { self.prepare_panel_at_edge(anchor, origin, None) }
    }
    unsafe fn prepare_panel_at_edge(
        &mut self,
        anchor: popup::Rect,
        origin: PanelOrigin,
        edge: Option<popup::Edge>,
    ) -> Option<HWND> {
        unsafe {
            if anchor.validate().is_err() {
                return None;
            }
            let rect = RECT {
                left: anchor.left,
                top: anchor.top,
                right: anchor.right,
                bottom: anchor.bottom,
            };
            let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return None;
            }
            let work = popup::Rect {
                left: info.rcWork.left,
                top: info.rcWork.top,
                right: info.rcWork.right,
                bottom: info.rcWork.bottom,
            };
            let place = |dpi, size: (i32, i32)| {
                popup::place_sized_with_edge(
                    anchor,
                    work,
                    dpi,
                    size.0 + 2,
                    size.1 + 2,
                    matches!(origin, PanelOrigin::TaskbarClock),
                    edge,
                )
            };
            if let Some(&panel) = self.panel_cache.iter().find(|&&p| {
                IsWindow(p) != 0
                    && !panel::detached(p)
                    && MonitorFromWindow(p, MONITOR_DEFAULTTONEAREST) == monitor
            }) {
                if self.panel != panel {
                    self.hide_panel();
                }
                let geo = panel::content_size();
                if let Ok(position) =
                    place(interface::layout_dpi(GetDpiForWindow(panel).max(96)), geo)
                {
                    SetWindowPos(
                        panel,
                        null_mut(),
                        position.rect.left,
                        position.rect.top,
                        position.rect.right - position.rect.left,
                        position.rect.bottom - position.rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                self.panel = panel;
                return Some(panel);
            }
            self.hide_panel();
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT | WS_EX_TOPMOST | WS_EX_COMPOSITED,
                wide(PANEL_CLASS).as_ptr(),
                wide(tr("ChronoTray 日历与天气")).as_ptr(),
                WS_POPUP | WS_BORDER | WS_CLIPCHILDREN,
                anchor.left,
                anchor.top,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                self.set_status("无法创建日历天气面板");
                return None;
            }
            if !panel::init(hwnd, self.hwnd, anchor) {
                DestroyWindow(hwnd);
                self.set_status("无法连接日历天气面板");
                return None;
            }
            self.panel = hwnd;
            self.panel_cache.push(hwnd);
            // Derive scale from the popup's actual monitor. Settings can be on
            // a completely different display with a different effective DPI.
            let dpi = interface::layout_dpi(GetDpiForWindow(hwnd).max(96)) as i32;
            let placement = match place(dpi as u32, panel::content_size()) {
                Ok(p) => p,
                Err(e) => {
                    self.clear_attached_panels();
                    self.set_status(e);
                    return None;
                }
            };
            let width = placement.rect.right - placement.rect.left;
            let height = placement.rect.bottom - placement.rect.top;
            let x = placement.rect.left;
            let y = placement.rect.top;
            SetWindowPos(
                hwnd,
                null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            let view = dashboard::create(hwnd, client, self.dark(), true);
            dashboard::bind_store(view, self.organizer.clone());
            dashboard::bind_holidays(view, self.holidays.clone());
            dashboard::bind_history(view, self.history.clone());
            app_icon::apply(hwnd, GetDpiForWindow(hwnd).max(96));
            interface::apply_window(hwnd, self.build, self.dark(), true);
            self.update_panel(view);
            Some(hwnd)
        }
    }
    unsafe fn choose_color(&self, initial: u32) -> Option<u32> {
        use windows_sys::Win32::UI::Controls::Dialogs::*;
        unsafe {
            let mut custom = [0u32; 16];
            let mut choice: CHOOSECOLORW = std::mem::zeroed();
            choice.lStructSize = size_of::<CHOOSECOLORW>() as u32;
            choice.hwndOwner = self.hwnd;
            choice.lpCustColors = custom.as_mut_ptr();
            choice.Flags = CC_FULLOPEN | CC_RGBINIT;
            choice.rgbResult = initial;
            (ChooseColorW(&mut choice) != 0).then_some(choice.rgbResult)
        }
    }

    unsafe fn settings_input(&mut self, id: u16, notification: u32) {
        unsafe {
            match self.page {
                cloud_settings::PAGE => self.cloud_input(id),
                time_sync_settings::PAGE => self.time_sync_input(id),
                settings::PANEL if id == panel_settings::LAYOUT => {
                    self.edit_panel(id);
                    self.sync_draft_actions(false);
                }
                appearance_settings::PAGE => {
                    self.interface_input_changed(false);
                    self.sync_draft_actions(false);
                }
                10 if notification == CBN_SELCHANGE => {
                    self.choose_weather_format(id);
                    self.sync_draft_actions(false);
                }
                3 if id == weather_location::QUERY => {
                    self.location.query = self.text(id);
                }
                3 if id == weather_location::CHOICE => self.choose_location(),
                // Service selection and the password box do not belong to Config.
                3 if id == 410 => {
                    set_text(self.field(411), "");
                    self.toggle_weather_credentials(true);
                }
                3 if id == 404 => self.update_provider_actions(),
                3 if matches!(id, 405 | 411) => {}
                _ => {
                    if (self.page == 1 && matches!(id, settings::TOP_TOKEN | settings::BOTTOM_TOKEN))
                        || (self.page == 7 && id == settings::TOOLTIP_TOKEN)
                    {
                        self.insert_clock_field(id);
                    }
                    if self.page == proxy_settings::PAGE
                        && matches!(id, proxy_settings::MODE..=proxy_settings::PORT)
                    {
                        self.proxy_input_changed();
                    }
                    let result = self.collect_page();
                    self.sync_draft_actions(result.is_err());
                    match self.page {
                        1 | 7 | 10 if result.is_ok() => self.refresh_kept_page(),
                        2 => match result {
                            Ok(()) => {
                                self.sync_monitor_list();
                                page::finish(self.page_host);
                            }
                            Err(error) => self.set_status(error),
                        },
                        _ => {}
                    }
                }
            }
        }
    }

    unsafe fn command(&mut self, id: u16) -> bool {
        unsafe {
            if (CAPTION..CAPTION + 3).contains(&id) {
                let command = match id - CAPTION {
                    0 => SC_MINIMIZE,
                    1 if IsZoomed(self.hwnd) != 0 => SC_RESTORE,
                    1 => SC_MAXIMIZE,
                    _ => SC_CLOSE,
                };
                PostMessageW(self.hwnd, WM_SYSCOMMAND, command as usize, 0);
                return false;
            }
            if id >= settings::GROUP && settings::main_icon(id).is_some() {
                if settings::main_id(self.page) == id {
                    return false;
                }
                return self.command(NAV + id - settings::GROUP);
            }
            if id == NAV {
                return self.command(NAV + settings::PANEL as u16);
            }
            if settings::is_tab(id) {
                if self.page == (id - NAV) as usize {
                    return false;
                }
                if let Err(e) = self.collect_page() {
                    self.set_status(e);
                    return false;
                }
                self.page = (id - NAV) as usize;
                self.status.clear();
                self.taskbar_status = None;
                self.render();
                return false;
            }
            match id {
                204 | 220 | panel_settings::CHECK..=panel_settings::RESET
                    if self.page == settings::PANEL =>
                {
                    self.edit_panel(id);
                    return false;
                }
                settings::CREDENTIALS if self.page == 3 => {
                    let expanded =
                        GetWindowLongW(self.field(410), GWL_STYLE) as u32 & WS_VISIBLE != 0;
                    self.toggle_weather_credentials(!expanded);
                    return false;
                }
                settings::FORMAT_HELP if self.page == 1 => {
                    let show = !self.format_help_visible();
                    self.show_format_help(show);
                    return false;
                }
                appearance_settings::PREVIEW => {
                    if let Err(error) = self.collect_page() {
                        self.set_status(error);
                        return false;
                    }
                    self.apply_interface_preview();
                    self.show_panel();
                    return false;
                }
                appearance_settings::FOREGROUND | appearance_settings::BACKGROUND
                    if self.page == appearance_settings::PAGE =>
                {
                    self.choose_interface_color(id);
                    return false;
                }
                appearance_settings::RESET if self.page == appearance_settings::PAGE => {
                    self.draft.interface = config::InterfaceConfig {
                        panel_content: self.draft.interface.panel_content,
                        calendar_layout: self.draft.interface.calendar_layout,
                        ..Default::default()
                    };
                    self.draft.appearance = Appearance::System;
                    // Applying the preview may collect the page again.
                    self.show_interface_draft();
                    self.apply_interface_preview();
                    return false;
                }
                appearance_settings::STANDARD | appearance_settings::CODE
                    if self.page == appearance_settings::PAGE =>
                {
                    if let Err(error) = self.collect_page() {
                        self.set_status(error);
                    } else {
                        self.draft.interface.skin = if id == appearance_settings::CODE {
                            config::Skin::Code
                        } else {
                            config::Skin::Standard
                        };
                        PostMessageW(self.hwnd, WM_APPLY_INTERFACE, 0, 0);
                    }
                    return false;
                }
                id if (appearance_settings::FIRST_STYLE..appearance_settings::FIRST_STYLE + 3)
                    .contains(&id)
                    && self.page == appearance_settings::PAGE =>
                {
                    if let Err(error) = self.collect_page() {
                        self.set_status(error);
                    } else {
                        self.draft.interface.style = config::InterfaceStyle::ALL
                            [(id - appearance_settings::FIRST_STYLE) as usize];
                        PostMessageW(self.hwnd, WM_APPLY_INTERFACE, 0, 0);
                    }
                    return false;
                }
                cloud_settings::ENTRIES..=cloud_settings::FORGET
                    if self.page == cloud_settings::PAGE =>
                {
                    self.cloud_command(id)
                }
                time_sync_settings::TEST..=time_sync_settings::AUTOMATIC
                    if self.page == time_sync_settings::PAGE =>
                {
                    self.time_sync_command(id)
                }
                proxy_settings::TEST if self.page == proxy_settings::PAGE => {
                    self.start_proxy_test();
                }
                settings::HOME_CLOCK_ACTION if self.page == settings::PANEL => {
                    let state = self
                        .taskbar
                        .as_ref()
                        .map(|service| service.snapshot().status);
                    match settings::home_clock_action(self.clock_enabled(), state) {
                        settings::HomeClockAction::Enable => self.enable_home_clock(),
                        settings::HomeClockAction::RetryRestore => {
                            self.command(213);
                            // Tray replication may keep the service enabled;
                            // unchanged config alone does not retry a blocked restore.
                            if let Some(service) = &self.taskbar
                                && let Err(error) = service.retry(taskbar_now())
                            {
                                self.set_status(error);
                            }
                            self.update_views();
                            self.schedule_tick();
                        }
                        settings::HomeClockAction::Wait | settings::HomeClockAction::Hidden => {}
                    }
                }
                compatibility::CHECK if self.page == compatibility::PAGE => {
                    self.start_compatibility_check();
                }
                compatibility::EXPORT if self.page == compatibility::PAGE => {
                    self.export_compatibility();
                }
                compatibility::DETAILS if self.page == compatibility::PAGE => {
                    self.compatibility.details_open = !self.compatibility.details_open;
                    self.sync_compatibility_controls();
                    if self.compatibility.details_open {
                        SendMessageW(self.page_host, WM_VSCROLL, SB_BOTTOM as usize, 0);
                    }
                }
                compatibility::CLOCK_SETTINGS if self.page == compatibility::PAGE => {
                    self.command(NAV + 1);
                }
                compatibility::TRAY_SETTINGS if self.page == compatibility::PAGE => {
                    self.command(NAV + 2);
                }
                compatibility::OPEN_REPORT if self.page == compatibility::PAGE => {
                    if let Some(directory) = self
                        .compatibility
                        .export_path
                        .as_deref()
                        .and_then(std::path::Path::parent)
                    {
                        open_target(&directory.to_string_lossy());
                    }
                }
                settings::OPEN_WEATHER_FORMAT => {
                    self.command(NAV + 10);
                }
                weather_location::SEARCH | weather_location::NEARBY if self.page == 3 => {
                    self.start_location(id == weather_location::NEARBY);
                }
                settings::PRESET..=833 => {
                    if let Err(error) = self.collect_page() {
                        self.set_status(error);
                        return false;
                    }
                    let (name, top, bottom) = settings::PRESETS[(id - settings::PRESET) as usize];
                    self.draft.clock.top_line = top.into();
                    self.draft.clock.bottom_line = bottom.into();
                    self.draft.clock.width = 0;
                    self.draft.clock.show_seconds = false;
                    self.draft.clock.time_format = "HH:mm".into();
                    self.draft.clock.date_format =
                        settings::preset_date((id - settings::PRESET) as usize).into();
                    self.draft.clock.font_family = design::font_face();
                    self.draft.clock.font_size = 12;
                    self.draft.clock.top_color.clear();
                    self.draft.clock.bottom_color.clear();
                    self.draft.clock.top_style = Default::default();
                    self.draft.clock.bottom_style = Default::default();
                    if id != settings::PRESET {
                        self.draft.clock.top_style.font_size = Some(14);
                    }
                    self.draft.clock.alignment = if id == settings::PRESET + 3 {
                        litetray_adapter_protocol::clock::Alignment::Center
                    } else {
                        litetray_adapter_protocol::clock::Alignment::Right
                    };
                    self.status = format!("已选择“{name}” · 保存设置后应用到任务栏");
                    self.render();
                }
                812 | 813 => {
                    let field = if id == 812 { 801 } else { 802 };
                    if let Some(c) = self.choose_color(self.text_color()) {
                        set_text(
                            self.field(field),
                            &format!("#{:02X}{:02X}{:02X}", c & 255, c >> 8 & 255, c >> 16 & 255),
                        );
                        if self.collect_page().is_ok() {
                            widgets::update_preview(
                                self.field(widgets::PREVIEW),
                                &self.draft.clock,
                            );
                        }
                    }
                    self.receive();
                }
                212 => {
                    self.sync_taskbar_mode();
                    self.draft.tray.clock_enabled = true;
                    self.classic_clock_disabled_runtime = false;
                    if self.classic_mode {
                        self.desktop_clocks.reset_retry(true);
                    }
                    match self.save() {
                        Ok(()) => {
                            if let Some(service) = &self.taskbar {
                                let _ = service.retry(taskbar_now());
                            }
                        }
                        Err(error) => self.set_status(error),
                    }
                    self.update_views();
                    self.schedule_tick();
                }
                213 => {
                    // Disable first, even when another unsaved field is invalid.
                    // Never mutate `self.saved` before persisting succeeds.
                    let classic = self.classic_mode;
                    if classic {
                        self.classic_clock_disabled_runtime = true;
                        self.draft.tray.clock_enabled = false;
                        self.sync_desktop_clocks();
                    }
                    let mut saved = self.saved.clone();
                    saved.tray.clock_enabled = false;
                    let restored = self
                        .taskbar
                        .as_ref()
                        .map(|s| s.configure(saved.clone(), taskbar_now()))
                        .transpose();
                    PostMessageW(self.hwnd, WM_TASKBAR_CONFIGURED, 0, 0);
                    let feedback =
                        match config::save(&config::data_dir().join("config.json"), &saved) {
                            Ok(()) => {
                                self.saved = saved;
                                self.draft.tray.clock_enabled = false;
                                self.classic_clock_disabled_runtime = false;
                                match restored {
                                    Ok(_)
                                        if classic
                                            && !(self.saved.tray.enabled
                                                && self.saved.tray.show_icons) =>
                                    {
                                        tr("已恢复系统时钟").into()
                                    }
                                    Ok(_) => {
                                        tr("已停用自定义时钟；图标复制按已保存设置运行").into()
                                    }
                                    Err(error) => {
                                        format!("{}{error}", tr("已保存停用；当前恢复待确认："))
                                    }
                                }
                            }
                            Err(error) => {
                                format!("{}{error}", tr("本次运行已请求停用；停用偏好未保存："))
                            }
                        };
                    self.update_views();
                    self.taskbar_status = Some(feedback.clone());
                    self.set_status(feedback);
                    self.schedule_tick();
                }
                805 => {
                    self.draft.clock.top_color.clear();
                    self.draft.clock.bottom_color.clear();
                    self.draft.clock.alignment = Default::default();
                    self.draft.clock.tooltip_line.clear();
                    self.draft.clock.top_style = Default::default();
                    self.draft.clock.bottom_style = Default::default();
                    self.status = "本页已重置；字体和字号沿用公共设置，点击保存后保留".into();
                    self.render();
                }
                307 => {
                    self.refresh_displays();
                }
                settings::DISCARD => {
                    if self.collect_page().is_ok() && self.draft_matches_saved() {
                        self.set_status(tr("设置已是最新"));
                    } else if confirm::show(self, confirm::Prompt::Discard) == IDNO {
                        self.status = tr("已恢复已保存的设置").into();
                        self.discard_settings_draft();
                    }
                    return false;
                }
                SAVE => {
                    if let Err(e) = self.save() {
                        self.set_status(format!("{}{}", tr("保存失败："), tr(&e)));
                    }
                }
                REFRESH => self.refresh_weather(),
                UPDATE => self.start_update(UpdateTrigger::Manual),
                CALENDAR => self.show_panel(),
                209 if !self.classic_mode => {
                    if let Err(e) = self.collect_page().and_then(|_| self.draft.validate()) {
                        self.set_status(e);
                        return false;
                    }
                    let weather = self
                        .saved
                        .weather
                        .enabled
                        .then_some(self.weather.as_ref())
                        .flatten();
                    if let Some(preview) = &self.preview {
                        preview.show();
                    } else {
                        match clock_preview::Preview::open(
                            self.hwnd,
                            clock::frame_with_weather(&self.draft.clock, weather, Local::now()),
                        ) {
                            Ok(preview) => {
                                let preview = Rc::new(preview);
                                PREVIEW.with(|p| *p.borrow_mut() = Some(preview.clone()));
                                self.preview = Some(preview);
                            }
                            Err(e) => self.set_status(e),
                        }
                    }
                    self.update_views();
                    self.schedule_tick();
                }
                211 => {
                    if let Some(preview) = &self.preview {
                        preview.retry();
                    }
                    self.update_views();
                    self.schedule_tick();
                }
                40 => {
                    PostMessageW(self.hwnd, WM_SHOW_SETTINGS, 0, 0);
                }
                EXIT => {
                    if !self.finish_settings(true) {
                        return false;
                    }
                    if let Err(error) = self.stop_taskbar() {
                        self.set_status(format!("退出前恢复未完成：{error}"));
                        return false;
                    }
                    return true;
                }
                406..=409 => {
                    if let Err(e) = self.collect_page() {
                        self.set_status(e);
                        return false;
                    }
                    let row = SendMessageW(self.field(404), LB_GETCURSEL, 0, 0) as usize;
                    let count = self.draft.weather.providers.len();
                    let next = match id {
                        406 => {
                            let candidate = self.available_providers().nth(self.selected(405));
                            let Some(provider) = candidate else {
                                return false;
                            };
                            self.draft.weather.providers.push(provider);
                            count
                        }
                        407 if row < count && (count > 1 || !self.draft.weather.enabled) => {
                            self.draft.weather.providers.remove(row);
                            row
                        }
                        408 if row > 0 && row < count => {
                            self.draft.weather.providers.swap(row, row - 1);
                            row - 1
                        }
                        409 if row < count.saturating_sub(1) => {
                            self.draft.weather.providers.swap(row, row + 1);
                            row + 1
                        }
                        _ => return false,
                    };
                    // Only the lists change. Keep any unsaved service key in its edit box.
                    self.refresh_providers(next);
                    self.sync_draft_actions(false);
                }
                412 | 413 => {
                    let (target, field) = (
                        if self.selected(410) == 0 {
                            "LiteTray/weather/qweather"
                        } else {
                            "LiteTray/weather/openweather"
                        },
                        411,
                    );
                    let result = if id == 413 {
                        credentials::delete(target)
                    } else {
                        credentials::save(target, &self.text(field))
                    };
                    match result {
                        Ok(()) => {
                            SetWindowTextW(self.field(field), wide("").as_ptr());
                            self.set_status(if id == 413 {
                                "凭据已删除"
                            } else {
                                "凭据已保存到 Windows 凭据管理器"
                            });
                        }
                        Err(e) => self.set_status(e),
                    }
                }
                503 => {
                    let _ = std::fs::create_dir_all(config::data_dir());
                    open_target(&config::data_dir().to_string_lossy());
                }
                504 if !self.diagnostics_busy => {
                    self.diagnostics_busy = true;
                    self.set_status(if i18n::english() {
                        "Exporting compatibility diagnostics…"
                    } else {
                        "正在导出兼容性诊断…"
                    });
                    let path = config::data_dir().join("diagnostics.json");
                    let tray = self.saved.tray.clone();
                    let sender = self.tx.clone();
                    let window = self.hwnd as usize;
                    thread::spawn(move || {
                        let result = diagnostics::export(&tray)
                            .and_then(|report| {
                                serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())
                            })
                            .and_then(|bytes| config::atomic_write(&path, &bytes))
                            .map(|_| path);
                        let _ = sender.send(Event::Diagnostics(result));
                        PostMessageW(window as HWND, WM_RESULT, 0, 0);
                    });
                }
                OPEN_RELEASE => {
                    let link = if let Some(Ok(UpdateStatus::Available(r))) = &self.update {
                        r.url.clone()
                    } else {
                        format!(
                            "https://github.com/{}/releases",
                            self.saved.updates.repository
                        )
                    };
                    open_target(&link);
                }
                607 => open_target("https://github.com/Lianzy-Baimiao/ChronoTray"),
                _ if self.page == 5 => {
                    if let Some(url) = about::destination(id) {
                        open_target(url);
                    }
                }
                _ => {}
            }
            false
        }
    }
}
impl App {
    fn stop_taskbar(&mut self) -> Result<(), String> {
        if let Some(service) = &self.taskbar {
            service.stop(taskbar_now())?;
        }
        Ok(())
    }
}
fn taskbar_now() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}
unsafe fn schedule_environment_check(hwnd: HWND, devices_only: bool) {
    let delay = TASKBAR.with(|p| {
        let service = p.borrow();
        let Some(service) = service.as_ref() else {
            return 500;
        };
        if devices_only {
            service.devices_changed();
        } else {
            service.invalidate();
        }
        // Allow for GetTickCount64's coarse resolution on early WM_TIMER delivery.
        service.defer_environment_check(taskbar_now()) + 16
    });
    unsafe { SetTimer(hwnd, 2, delay, None) };
}
/// Inspect only the owner of our profile-specific settings window. This uses
/// limited process metadata access, never shell injection or process memory.
unsafe fn running_executable(window: HWND) -> Result<String, String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0 {
            return Err("无法识别正在运行的 ChronoTray，请退出旧实例后重试。".into());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err("无法核对已运行的 ChronoTray 版本，请退出旧实例后重试。".into());
        }
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        let success = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) != 0;
        CloseHandle(process);
        if !success {
            return Err("无法读取已运行的 ChronoTray 路径，请退出旧实例后重试。".into());
        }
        Ok(String::from_utf16_lossy(&path[..length as usize]))
    }
}
fn instance_suffix() -> Result<String, String> {
    use sha2::{Digest, Sha256};
    // Keep the default profile compatible with earlier versions. Explicit
    // developer/portable data directories each get their own instance lock.
    if std::env::var_os("LITETRAY_DATA_DIR").is_none() {
        return Ok(String::new());
    }
    let directory = config::data_dir();
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let resolved = std::fs::canonicalize(directory).map_err(|e| e.to_string())?;
    let normal = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .map(|p| p.join("LiteTray"));
    if normal
        .and_then(|p| std::fs::canonicalize(p).ok())
        .is_some_and(|p| p == resolved)
    {
        return Ok(String::new());
    }
    let key = resolved.to_string_lossy().to_lowercase();
    Ok(format!(".{:x}", Sha256::digest(key.as_bytes())))
}
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if let Some(result) = interface::frame_message(hwnd, msg, w, l) {
            return result;
        }
        if msg == WM_LBUTTONDOWN {
            return interface::drag_background(hwnd, l);
        }
        if let Some(result) = volume_tip::message(hwnd, msg) {
            return result;
        }
        if let Some(result) = settings_open::message(hwnd, msg, w, l) {
            return result;
        }
        let created = TASKBAR_CREATED.with(|id| {
            if id.get() == 0 {
                id.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            }
            id.get() != 0 && msg == id.get()
        });
        if created {
            chronotray::event_log::record("invalidate", "TaskbarCreated");
            TRAY_READD.with(|pending| pending.set(true));
            PANELS_INVALIDATED.with(|pending| pending.set(true));
            schedule_environment_check(hwnd, false);
        }
        if msg == WM_POWERBROADCAST
            && matches!(
                w as u32,
                PBT_APMSUSPEND
                    | PBT_APMRESUMEAUTOMATIC
                    | PBT_APMRESUMESUSPEND
                    | PBT_APMRESUMECRITICAL
            )
        {
            chronotray::event_log::record("invalidate", &format!("power resume 0x{w:x}"));
            PANELS_INVALIDATED.with(|pending| pending.set(true));
            schedule_environment_check(hwnd, false);
        }
        if msg == WM_DISPLAYCHANGE
            || msg == WM_DEVICECHANGE
                && matches!(
                    w as u32,
                    DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE
                )
        {
            if msg == WM_DISPLAYCHANGE {
                PANELS_INVALIDATED.with(|pending| pending.set(true));
            }
            chronotray::event_log::record(
                if msg == WM_DISPLAYCHANGE {
                    "invalidate"
                } else {
                    "devices changed"
                },
                &if msg == WM_DISPLAYCHANGE {
                    "WM_DISPLAYCHANGE".to_string()
                } else {
                    format!("WM_DEVICECHANGE 0x{w:x}")
                },
            );
            // Debounce bursts; a modal settings borrow leaves this timer alive
            // so the next dispatch can refresh without dropping draft choices.
            schedule_environment_check(hwnd, msg == WM_DEVICECHANGE);
            return 0;
        }
        if msg == WM_SHOWWINDOW && w != 0 {
            KillTimer(hwnd, IDLE_TRIM_TIMER);
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut()
                    && let Some(app) = state.as_mut()
                    && app.page_host.is_null()
                {
                    app.render();
                }
            });
            schedule_prebuild(hwnd);
        }
        let taskbar_wakeup = matches!(msg, taskbar_clock::WM_PREPARED | WM_TASKBAR_CONFIGURED);
        let mut taskbar_changed = false;
        if (taskbar_wakeup || msg == WM_TIMER && matches!(w, 1 | 2))
            && let Some(service) = TASKBAR.with(|p| p.borrow().clone())
        {
            let due = match msg {
                taskbar_clock::WM_PREPARED => service.preparation_pending(),
                WM_TASKBAR_CONFIGURED => matches!(
                    service.snapshot().status,
                    chronotray::taskbar_service::Status::Waiting
                        | chronotray::taskbar_service::Status::Restoring
                ),
                _ => w == 1 || service.environment_pending(),
            };
            if due {
                taskbar_changed = service.tick(taskbar_now(), Local::now()).is_ok();
            }
        }
        if msg == WM_TIMER && w == 1 {
            let preview = PREVIEW.with(|p| p.borrow().clone());
            if let Some(preview) = preview {
                let _ = preview.heartbeat();
            }
            let classic = CLASSIC_HEARTBEAT.with(|p| p.borrow().clone());
            if let Some(classic) = classic {
                let _ = classic.keep_alive();
            }
        }
        if matches!(msg, taskbar_clock::WM_ACTIVATED | WM_CLOCK_ACTIVATED) {
            SetTimer(hwnd, 3, 16, None);
        }
        if let Some(result) = paint_message(hwnd, msg, w, l) {
            return result;
        }
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        if msg == WM_GETMINMAXINFO {
            let info = &mut *(l as *mut MINMAXINFO);
            let dpi = interface::layout_dpi(GetDpiForWindow(hwnd).max(96)) as i32;
            let mut monitor: MONITORINFO = std::mem::zeroed();
            monitor.cbSize = size_of::<MONITORINFO>() as u32;
            let work = if GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) != 0
            {
                (
                    monitor.rcWork.right - monitor.rcWork.left,
                    monitor.rcWork.bottom - monitor.rcWork.top,
                )
            } else {
                (i32::MAX, i32::MAX)
            };
            info.ptMinTrackSize = POINT {
                x: (1060 * dpi / 96).min(work.0),
                y: (820 * dpi / 96).min(work.1),
            };
            return 0;
        }
        let mut quit = false;
        let handled = STATE.with(|state| {
            let Ok(mut state) = state.try_borrow_mut() else {
                // A nested modal loop can dispatch a click or the worker's only
                // wake-up while the main loop is still using App.
                if msg == WM_RESULT {
                    SetTimer(hwnd, weather_refresh::RESULT_RETRY, 16, None);
                } else if msg == WM_COMMAND && w == REFRESH as usize {
                    SetTimer(hwnd, weather_refresh::CLICK_RETRY, 16, None);
                }
                return None;
            };
            let app = state.as_mut()?;
            if taskbar_changed && (taskbar_wakeup || w == 2) {
                app.update_taskbar_views();
                app.schedule_tick();
            }
            if taskbar_wakeup {
                return Some(0);
            }
            if msg == app.taskbar_created {
                TRAY_READD.with(|pending| pending.set(false));
                app.add_tray();
                return Some(0);
            }
            match msg {
                history::REQUEST => {
                    app.request_history();
                    Some(0)
                }
                holiday_data::REQUEST => {
                    if let Some(month) = chrono::NaiveDate::from_ymd_opt(w as i32, l as u32, 1) {
                        app.request_holidays(month);
                    }
                    Some(0)
                }
                agenda::CHANGED => {
                    app.cloud.changed();
                    app.organizer_tick();
                    app.update_views();
                    app.schedule_tick();
                    Some(0)
                }
                taskbar_clock::WM_ACTIVATED | WM_CLOCK_ACTIVATED | WM_TIMER
                    if msg != WM_TIMER || w == 3 =>
                {
                    // A modal borrow can defer several posted activations to
                    // one timer tick. Drain all of them before retiring it.
                    while let Some(event) = app.taskbar.as_ref().and_then(|t| t.take_activation()) {
                        app.show_panel_at(event.anchor, PanelOrigin::TaskbarClock);
                    }
                    while let Some(event) = app.pending_activation.pop_front() {
                        if app
                            .preview
                            .as_ref()
                            .is_some_and(|p| p.owns_activation(&event))
                        {
                            app.show_panel_at(event.anchor, PanelOrigin::Other);
                        }
                    }
                    let busy = app.taskbar.as_ref().is_some_and(|service| {
                        service.snapshot().status == chronotray::taskbar_service::Status::Busy
                    });
                    if !busy {
                        KillTimer(hwnd, 3);
                    }
                    Some(0)
                }
                WM_PREPARE_PANELS => {
                    app.prewarm_panels();
                    app.schedule_idle_trim();
                    Some(0)
                }
                WM_PREVIEW_CLOCK => {
                    if app.classic_mode {
                        app.command(NAV + 1);
                        PostMessageW(hwnd, WM_SHOW_SETTINGS, 0, 0);
                    } else {
                        app.command(209);
                    }
                    Some(0)
                }
                desktop_clock::PREPARED => {
                    app.update_taskbar_views();
                    Some(0)
                }
                desktop_clock::ACTIVATE => {
                    if let Some((anchor, edge)) = app.desktop_clocks.anchor_with_edge(w as HWND) {
                        let origin = if app.classic_mode {
                            PanelOrigin::TaskbarClock
                        } else {
                            PanelOrigin::Other
                        };
                        app.show_panel_at_edge(anchor, origin, edge);
                    }
                    Some(0)
                }
                WM_COPYDATA => {
                    use litetray_adapter_protocol::activation::{EVENT_TAG, MAX_EVENT};
                    if l == 0 {
                        return Some(0);
                    }
                    let copy =
                        &*(l as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT);
                    if copy.dwData != EVENT_TAG
                        || copy.cbData == 0
                        || copy.cbData as usize > MAX_EVENT
                        || copy.lpData.is_null()
                    {
                        return Some(0);
                    }
                    let Some(preview) = &mut app.preview else {
                        return Some(0);
                    };
                    let bytes =
                        std::slice::from_raw_parts(copy.lpData.cast::<u8>(), copy.cbData as usize);
                    let Ok(event) = preview.accept(w as HWND, bytes) else {
                        return Some(0);
                    };
                    if PostMessageW(hwnd, WM_CLOCK_ACTIVATED, 0, 0) == 0 {
                        return Some(0);
                    }
                    app.pending_activation.push_back(event);
                    Some(1)
                }
                panel_settings::MOVE_MODULE if app.page == settings::PANEL => {
                    app.drag_module(w as u16, l as u16);
                    app.sync_draft_actions(false);
                    Some(0)
                }
                WM_COMMAND => {
                    let id = (w & 0xffff) as u16;
                    let notification = (w >> 16) as u32;
                    let from_page =
                        l != 0 && !app.page_host.is_null() && GetParent(l as HWND) == app.page_host;
                    if from_page && matches!(notification, EN_CHANGE | CBN_SELCHANGE) {
                        app.settings_input(id, notification);
                    } else if notification == BN_CLICKED {
                        quit = app.command(id);
                        if from_page
                            && matches!(app.page, 2..=5)
                            && matches!(
                                id,
                                308 | 400
                                    | 502
                                    | settings::RELEASE_SETTINGS_CACHE
                                    | 602
                                    | 603
                                    | settings::VOLUME_SCROLL
                                    | settings::VOLUME_MUTE
                            )
                        {
                            let invalid = app.collect_page().is_err();
                            app.sync_draft_actions(invalid);
                            if id == 400 {
                                app.update_provider_actions();
                            }
                        } else if from_page
                            && matches!(app.page, settings::PANEL | appearance_settings::PAGE)
                        {
                            app.sync_draft_actions(false);
                        } else if from_page && matches!(id, 212 | 213 | 812 | 813) {
                            let invalid = app.collect_page().is_err();
                            app.sync_draft_actions(invalid);
                        }
                    }
                    Some(0)
                }
                WM_CLOSE => {
                    if app.finish_settings(false) {
                        ShowWindow(hwnd, SW_HIDE);
                        if app.saved.release_settings_cache_on_close {
                            app.release_settings_cache();
                        }
                    }
                    app.schedule_tick();
                    Some(0)
                }
                WM_HSCROLL
                    if app.page == appearance_settings::PAGE
                        && matches!(
                            GetDlgCtrlID(l as HWND) as u16,
                            appearance_settings::TRANSPARENCY | appearance_settings::CLARITY
                        ) =>
                {
                    app.interface_input_changed(true);
                    app.sync_draft_actions(false);
                    Some(0)
                }
                WM_APPLY_INTERFACE => {
                    app.apply_interface_preview();
                    Some(0)
                }
                WM_TIMER if w == weather_refresh::TIMER => {
                    app.tick_weather_feedback();
                    Some(0)
                }
                WM_TIMER if w == weather_refresh::CLICK_RETRY => {
                    KillTimer(hwnd, w);
                    app.refresh_weather();
                    Some(0)
                }
                WM_TIMER if w == weather_refresh::RESULT_RETRY => {
                    KillTimer(hwnd, w);
                    app.receive();
                    Some(0)
                }
                WM_TIMER if w == appearance_settings::PREVIEW_TIMER => {
                    app.apply_interface_preview();
                    Some(0)
                }
                WM_TIMER if w == PREBUILD_TIMER => {
                    if !app.prebuild_settings_page() {
                        KillTimer(hwnd, PREBUILD_TIMER);
                    }
                    Some(0)
                }
                WM_TIMER if w == IDLE_TRIM_TIMER => {
                    KillTimer(hwnd, IDLE_TRIM_TIMER);
                    if app.saved.release_settings_cache_on_close
                        && !app.weather_busy
                        && !app.update_busy
                    {
                        app.trim_idle_working_set();
                    }
                    Some(0)
                }
                WM_TIMER if w == 2 => {
                    KillTimer(hwnd, 2);
                    let invalidated = PANELS_INVALIDATED.with(|pending| pending.replace(false));
                    if TRAY_READD.with(|pending| pending.replace(false)) {
                        app.add_tray();
                    }
                    let mode_changed = app.sync_taskbar_mode();
                    let layout_changed = app.refresh_displays();
                    if invalidated || layout_changed || mode_changed {
                        app.clear_attached_panels();
                        for &panel in &app.panel_cache {
                            panel::clamp_to_workarea(panel);
                        }
                        PostMessageW(hwnd, WM_PREPARE_PANELS, 0, 0);
                    }
                    Some(0)
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED
                    if app.classic_mode && SetTimer(hwnd, CLASSIC_THEME_TIMER, 150, None) != 0 =>
                {
                    // Explorer broadcasts several changes in one theme transition. Return
                    // promptly so it can finish repainting both bars before we sample them.
                    if msg == WM_SETTINGCHANGE && w as u32 == SPI_SETWORKAREA {
                        SetTimer(hwnd, 2, 500, None);
                    }
                    Some(0)
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED | WM_TIMER
                    if msg != WM_TIMER || w == CLASSIC_THEME_TIMER =>
                {
                    design::invalidate_theme();
                    if msg == WM_TIMER {
                        KillTimer(hwnd, CLASSIC_THEME_TIMER);
                        app.sync_desktop_clocks();
                        app.desktop_clocks.force_repaint();
                    }
                    if msg == WM_SETTINGCHANGE && w as u32 == SPI_SETWORKAREA {
                        SetTimer(hwnd, 2, 500, None);
                    }
                    let fields = app.input_snapshot();
                    let _ = app.collect_page();
                    // A broadcast between clock press and release must not
                    // destroy the flyout the release is about to toggle.
                    app.refresh_resources();
                    if IsWindowVisible(hwnd) != 0
                        || !app.saved.release_settings_cache_on_close
                        || !app.page_host.is_null()
                    {
                        app.render();
                        app.restore_inputs(fields);
                    }
                    Some(0)
                }

                WM_TIMECHANGE => {
                    app.update_views();
                    app.sync_desktop_clocks();
                    app.schedule_tick();
                    if app.page == time_sync_settings::PAGE && !app.page_host.is_null() {
                        app.render();
                    }
                    Some(0)
                }
                WM_TIMER => {
                    app.refresh_visible_holidays();
                    app.organizer_tick();
                    app.cloud_tick();
                    if IsWindowVisible(hwnd) != 0
                        || app.panel_cache.iter().any(|&p| IsWindowVisible(p) != 0)
                        || app.preview.is_some()
                    {
                        app.update_views();
                    } else {
                        // The disk check can finish while every UI surface is hidden.
                        app.sync_desktop_clocks();
                    }
                    if Instant::now() >= app.next_weather {
                        app.start_weather(false);
                    }
                    app.schedule_tick();
                    Some(0)
                }
                WM_RESULT => {
                    app.receive();
                    Some(0)
                }
                WM_SHOW_SECONDARY => {
                    let _ = app.collect_page();
                    if (1..=PAGES.len()).contains(&w) {
                        app.page = if w == 1 { settings::PANEL } else { w - 1 };
                    }
                    let snapshot = displays::collect();
                    if let Some(display) = snapshot.displays.iter().find(|d| !d.primary) {
                        let area = display.work;
                        let dpi = GetDpiForWindow(hwnd).max(96);
                        let margin = (32 * dpi / 96) as i32;
                        let width = app.scale(1120).min(area[2] - area[0] - margin * 2);
                        let height = app.scale(920).min(area[3] - area[1] - margin * 2);
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            area[0] + margin,
                            area[1] + margin,
                            width,
                            height,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                        let dpi = GetDpiForWindow(hwnd).max(96);
                        if dpi != app.dpi {
                            app.dpi = dpi;
                            app.recreate_resources();
                        }
                        app.render();
                        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    }
                    Some(0)
                }
                WM_SHOW_PANEL => {
                    app.show_panel();
                    Some(0)
                }
                WM_TRAY => {
                    match l as u32 {
                        WM_LBUTTONUP => app.show_panel(),
                        WM_RBUTTONUP | WM_CONTEXTMENU => app.tray_menu(),
                        _ => {}
                    }
                    Some(0)
                }
                WM_SIZE => {
                    if w != SIZE_MINIMIZED as usize {
                        let visible = IsWindowVisible(hwnd) != 0;
                        if !visible
                            && app.saved.release_settings_cache_on_close
                            && app.page_host.is_null()
                        {
                            return Some(0);
                        }
                        let fields = app.input_snapshot();
                        let _ = app.collect_page();
                        // The new size rebuilds every control. Paint once,
                        // when all of them are in place.
                        if visible {
                            SendMessageW(hwnd, WM_SETREDRAW, 0, 0);
                        }
                        app.render();
                        app.restore_inputs(fields);
                        if visible {
                            SendMessageW(hwnd, WM_SETREDRAW, 1, 0);
                            RedrawWindow(
                                hwnd,
                                null(),
                                null_mut(),
                                RDW_INVALIDATE
                                    | RDW_ERASE
                                    | RDW_FRAME
                                    | RDW_ALLCHILDREN
                                    | RDW_UPDATENOW,
                            );
                        }
                    }
                    Some(0)
                }
                WM_DPICHANGED => {
                    let fields = app.input_snapshot();
                    let _ = app.collect_page();
                    app.dpi = (w & 0xffff) as u32;
                    app_icon::apply(hwnd, app.dpi);
                    app.recreate_resources();
                    let rect = &*(l as *const RECT);
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER,
                    );
                    if IsWindowVisible(hwnd) != 0
                        || !app.saved.release_settings_cache_on_close
                        || !app.page_host.is_null()
                    {
                        app.render();
                        app.restore_inputs(fields);
                    }
                    PostMessageW(hwnd, WM_PREPARE_PANELS, 0, 0);
                    Some(0)
                }
                WM_ERASEBKGND => {
                    let mut rect = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(w as HDC, &rect, app.background);
                    Some(1)
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                    let field = !GetPropW(l as HWND, wide("LiteTray.Field").as_ptr()).is_null();
                    let t = design::Theme::new(app.dark());
                    let muted = field && IsWindowEnabled(l as HWND) == 0;
                    SetTextColor(w as HDC, if muted { t.muted } else { app.text_color() });
                    SetBkColor(
                        w as HDC,
                        if field {
                            app.edit_color()
                        } else {
                            app.bg_color()
                        },
                    );
                    Some(
                        if field {
                            app.edit_background
                        } else {
                            app.background
                        } as isize,
                    )
                }
                WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                    SetTextColor(w as HDC, app.text_color());
                    SetBkColor(w as HDC, app.edit_color());
                    Some(app.edit_background as isize)
                }
                _ => None,
            }
        });
        if quit {
            TASKBAR.with(|p| p.borrow_mut().take());
            PREVIEW.with(|p| p.borrow_mut().take());
            CLASSIC_HEARTBEAT.with(|p| p.borrow_mut().take());
            STATE.with(|s| {
                if let Some(app) = s.borrow_mut().as_mut() {
                    app.preview.take();
                    app.taskbar.take();
                    app.desktop_clocks.clear();
                }
            });
            DestroyWindow(hwnd);
            return 0;
        }
        handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, w, l))
    }
}
unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if let Some(result) = interface::frame_message(hwnd, msg, w, l) {
            return result;
        }
        if let Some(result) = panel::message(hwnd, msg, w, l) {
            return result;
        }
        if msg == WM_SHOWWINDOW && w == 0 {
            let main = panel::host(hwnd);
            if !main.is_null() && main != hwnd && IsWindowVisible(main) == 0 {
                SetTimer(main, IDLE_TRIM_TIMER, IDLE_TRIM_DELAY, None);
            }
        }
        // A display scale change invalidates the popup's control layout. The
        // next invocation recreates it on the current monitor with fresh fonts.
        if msg == WM_DPICHANGED || msg == WM_DISPLAYCHANGE {
            ShowWindow(hwnd, SW_HIDE);
            SetTimer(panel::host(hwnd), 2, 500, None);
            return 0;
        }
        if let Some(result) = paint_message(hwnd, msg, w, l) {
            return result;
        }
        if msg == WM_COMMAND {
            let main = panel::host(hwnd);
            if main != hwnd {
                PostMessageW(main, WM_COMMAND, w, l);
            }
            return 0;
        }
        let handled = STATE.with(|state| {
            let Ok(state) = state.try_borrow() else {
                return None;
            };
            let app = state.as_ref()?;
            match msg {
                WM_ERASEBKGND => {
                    let mut rect = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(w as HDC, &rect, app.background);
                    Some(1)
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                    let field = !GetPropW(l as HWND, wide("LiteTray.Field").as_ptr()).is_null();
                    let t = design::Theme::new(app.dark());
                    let muted = field && IsWindowEnabled(l as HWND) == 0;
                    SetTextColor(w as HDC, if muted { t.muted } else { app.text_color() });
                    SetBkColor(
                        w as HDC,
                        if field {
                            app.edit_color()
                        } else {
                            app.bg_color()
                        },
                    );
                    Some(
                        if field {
                            app.edit_background
                        } else {
                            app.background
                        } as isize,
                    )
                }
                _ => None,
            }
        });
        handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, w, l))
    }
}
/// (Re)starts the idle countdown after which kept settings pages are built.
/// Every navigation restarts it, so a build never competes with one.
unsafe fn schedule_prebuild(hwnd: HWND) {
    unsafe {
        widgets::prewarm_fonts();
        SetTimer(hwnd, PREBUILD_TIMER, PREBUILD_INTERVAL, None);
    }
}
unsafe fn set_text(hwnd: HWND, text: &str) {
    unsafe {
        let mut class = [0u16; 32];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..len.max(0) as usize]);
        // Edit values and editable combo selections are user data. Translate
        // only presentation labels, never text that will be persisted.
        let text = if matches!(class.as_str(), "Edit" | "EDIT" | "ComboBox" | "COMBOBOX") {
            text
        } else {
            tr(text)
        };
        if !hwnd.is_null() && window_text(hwnd) != text {
            SetWindowTextW(hwnd, wide(text).as_ptr());
        }
    }
}
// Painting can re-enter synchronously while a page is being built. Keep its
// immutable data outside the mutably borrowed application state.
unsafe fn paint_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    unsafe {
        let p = PALETTE.with(Cell::get)?;
        match msg {
            WM_ERASEBKGND => Some(1),
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = if msg == WM_PRINTCLIENT {
                    w as HDC
                } else {
                    BeginPaint(hwnd, &mut ps)
                };
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                let t = design::Theme::new(p.dark);
                let buffer = design::PaintBuffer::new(dc, r);
                let dc = buffer.as_ref().map_or(dc, |buffer| buffer.dc);
                design::fill(dc, r, t.bg);
                if !GetPropW(hwnd, wide("LiteTray.SettingsSurface").as_ptr()).is_null() {
                    let dpi = interface::layout_dpi(GetDpiForWindow(hwnd).max(96)) as i32;
                    let s = |n: i32| n * dpi / 96;
                    let left = s(settings::page_left());
                    let top = s(settings::page_top());
                    let top_nav = interface::top_navigation();
                    let icon = app_icon::load((dpi * 3 / 2) as u32, false);
                    design::draw_icon(
                        dc,
                        s(if top_nav { 18 } else { 16 }),
                        s(if top_nav { 38 } else { 12 }),
                        icon,
                        s(24),
                        s(24),
                    );
                    if !interface::glass_active(hwnd) {
                        design::rounded(
                            dc,
                            design::rect(
                                left - 1,
                                top - 1,
                                r.right - left - s(28) + 2,
                                r.bottom - top - s(settings::FOOTER) + 2,
                            ),
                            t.surface,
                            if interface::code() || t.high_contrast {
                                t.border
                            } else {
                                t.surface
                            },
                            s(18),
                        );
                    }
                    let mut child = GetWindow(hwnd, GW_CHILD);
                    while !child.is_null() {
                        if !GetPropW(child, wide("LiteTray.Field").as_ptr()).is_null() {
                            let mut bounds = widgets::field_box(child, hwnd);
                            InflateRect(&mut bounds, s(2), s(2));
                            design::rounded(dc, bounds, t.field, t.border, s(8));
                            if GetFocus() == child {
                                design::fill(
                                    dc,
                                    design::rect(
                                        bounds.left + s(3),
                                        bounds.bottom - s(2),
                                        bounds.right - bounds.left - s(6),
                                        s(2),
                                    ),
                                    t.accent,
                                );
                            }
                        }
                        child = GetWindow(child, GW_HWNDNEXT);
                    }
                }
                drop(buffer);
                if msg != WM_PRINTCLIENT {
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let t = design::Theme::new(p.dark);
                let field = !GetPropW(l as HWND, wide("LiteTray.Field").as_ptr()).is_null();
                let surface = !GetPropW(l as HWND, wide("LiteTray.Surface").as_ptr()).is_null();
                let muted = (field && IsWindowEnabled(l as HWND) == 0)
                    || !GetPropW(l as HWND, wide("LiteTray.Muted").as_ptr()).is_null();
                SetTextColor(w as HDC, if muted { t.muted } else { p.text });
                SetBkColor(
                    w as HDC,
                    if field {
                        p.edit_bg
                    } else if surface {
                        t.surface
                    } else {
                        p.bg
                    },
                );
                Some(
                    if field {
                        p.edit
                    } else if surface {
                        p.surface
                    } else {
                        p.background
                    } as isize,
                )
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                SetTextColor(w as HDC, p.text);
                SetBkColor(w as HDC, p.edit_bg);
                Some(p.edit as isize)
            }
            WM_DRAWITEM if l != 0 => {
                let original = &*(l as *const DRAWITEMSTRUCT);
                if !matches!(original.CtlType, ODT_BUTTON | ODT_COMBOBOX | ODT_LISTBOX) {
                    return None;
                }
                let (_buffer, buffered) = design::PaintBuffer::item(original);
                let item = &buffered;
                if item.CtlType == ODT_COMBOBOX {
                    design::draw_combo(item, p.dark);
                    return Some(1);
                }
                if item.CtlType == ODT_LISTBOX {
                    widgets::draw_list(item, p.dark);
                    return Some(1);
                }
                if item.CtlType != ODT_BUTTON {
                    return None;
                }
                let t = design::Theme::new(p.dark);
                if (CAPTION as u32..CAPTION as u32 + 3).contains(&item.CtlID) {
                    let close = item.CtlID == CAPTION as u32 + 2;
                    let lit = item.itemState & ODS_SELECTED != 0
                        || !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
                    let fill = match (lit, close) {
                        (false, _) => t.bg,
                        (true, true) => rgb(196, 43, 28),
                        (true, false) => t.selection,
                    };
                    design::fill(item.hDC, item.rcItem, fill);
                    let dpi = interface::layout_dpi(GetDpiForWindow(hwnd).max(96)) as i32;
                    let font = make_font(10 * dpi / 96, 400, "Segoe MDL2 Assets");
                    design::text(
                        item.hDC,
                        match item.CtlID - CAPTION as u32 {
                            0 => "\u{e921}",
                            1 if IsZoomed(hwnd) != 0 => "\u{e923}",
                            1 => "\u{e922}",
                            _ => "\u{e8bb}",
                        },
                        item.rcItem,
                        font,
                        if lit && close {
                            rgb(255, 255, 255)
                        } else {
                            t.text
                        },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    DeleteObject(font);
                    return Some(1);
                }
                if (p.active == NAV + settings::PANEL as u16
                    || p.active == NAV + appearance_settings::PAGE as u16
                        && item.CtlID == appearance_settings::PREVIEW as u32)
                    && panel_settings::draw(item, p.dark)
                {
                    return Some(1);
                }
                if p.active == NAV + appearance_settings::PAGE as u16
                    && appearance_settings::draw_style_card(item, p.dark)
                {
                    return Some(1);
                }
                let id = item.CtlID as u16;
                let icon = settings::main_icon(id);
                let tab = settings::is_tab(id);
                let nav = icon.is_some() || tab;
                let selected = id == p.active
                    || id == settings::main_id((p.active - NAV) as usize)
                    || !GetPropW(item.hwndItem, wide("LiteTray.Selected").as_ptr()).is_null();
                let primary = item.CtlID == SAVE as u32
                    || (p.active == NAV + 1 && id == 212 && item.itemState & ODS_DISABLED == 0)
                    || (p.active == NAV + time_sync_settings::PAGE as u16
                        && id == time_sync_settings::SYNC
                        && item.itemState & ODS_DISABLED == 0)
                    || id == settings::HOME_CLOCK_ACTION
                    || (matches!(
                        item.CtlID as u16,
                        compatibility::CHECK
                            | compatibility::CLOCK_SETTINGS
                            | compatibility::TRAY_SETTINGS
                            | compatibility::DETAILS
                    ) && !GetPropW(item.hwndItem, wide("LiteTray.Primary").as_ptr()).is_null());
                let pressed = item.itemState & ODS_SELECTED != 0;
                let keyboard_focus = item.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
                let hover = !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
                let dpi = interface::layout_dpi(GetDpiForWindow(hwnd).max(96)) as i32;
                let s = |n: i32| n * dpi / 96;
                let on_surface =
                    !GetPropW(item.hwndItem, wide("LiteTray.Surface").as_ptr()).is_null();
                let base = if on_surface { t.surface } else { t.bg };
                design::fill(item.hDC, item.rcItem, base);
                if p.active == NAV + 1
                    && settings::draw_preset(item, t, selected, hover, keyboard_focus)
                {
                    return Some(1);
                }
                if p.active == NAV + 4 && settings::draw_action(item, t, hover, keyboard_focus) {
                    return Some(1);
                }
                if p.active == NAV + 5 && about::draw_link(item, t, p.dark, hover, keyboard_focus) {
                    return Some(1);
                }
                let quiet = matches!(
                    id,
                    settings::DISCARD
                        | settings::CREDENTIALS
                        | settings::FORMAT_HELP
                        | settings::OPEN_WEATHER_FORMAT
                        | 805
                ) || (p.active == NAV + settings::PANEL as u16
                    && id == panel_settings::RESET)
                    || (p.active == NAV + appearance_settings::PAGE as u16
                        && id == appearance_settings::RESET);
                let color = if primary && (pressed || hover) && !t.high_contrast {
                    design::blend(t.accent, t.text, if pressed { 16 } else { 8 })
                } else if primary {
                    t.accent
                } else if (quiet || tab)
                    && !pressed
                    && !hover
                    && !keyboard_focus
                    && !t.high_contrast
                {
                    base
                } else if selected || pressed || hover || nav && keyboard_focus {
                    t.tint
                } else if nav {
                    t.bg
                } else {
                    t.control
                };
                if nav || quiet && !t.high_contrast {
                    if color != base {
                        design::rounded(item.hDC, item.rcItem, color, color, s(14));
                    }
                } else {
                    design::button_surface(
                        item.hDC,
                        item.rcItem,
                        color,
                        if primary {
                            color
                        } else if selected {
                            t.accent
                        } else {
                            t.control_border
                        },
                        s(10),
                        pressed,
                    );
                }
                let mut rect = item.rcItem;
                if tab && selected {
                    let length = s(32);
                    design::rounded(
                        item.hDC,
                        design::rect((rect.right - length) / 2, rect.bottom - s(2), length, s(2)),
                        t.accent,
                        t.accent,
                        s(2),
                    );
                }
                if let Some(icon) = icon {
                    let top = interface::top_navigation();
                    let size = s(if top { 18 } else { 23 });
                    let center_x = if top { s(21) } else { rect.right / 2 };
                    let center_y = if top { rect.bottom / 2 } else { s(23) };
                    let ink = if selected || keyboard_focus {
                        t.accent
                    } else if hover {
                        t.text
                    } else {
                        t.muted
                    };
                    icons::draw(
                        item.hDC,
                        icon,
                        design::rect(center_x - size / 2, center_y - size / 2, size, size),
                        ink,
                        color,
                    );
                    if top {
                        rect.left += s(27);
                    } else {
                        rect.top += s(32);
                    }
                }
                let disclosure = match id {
                    settings::FORMAT_HELP => Some(settings::TEMPLATE_HINT),
                    settings::CREDENTIALS => Some(410),
                    _ => None,
                };
                let align = if let Some(field) = disclosure {
                    let child = GetDlgItem(GetParent(item.hwndItem), field as i32);
                    let expanded = GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0;
                    rect = widgets::disclosure_label(item, expanded, t.accent, dpi);
                    DT_LEFT
                } else {
                    DT_CENTER
                };
                let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
                design::text(
                    item.hDC,
                    &if tab {
                        settings::tab_label(id).to_owned()
                    } else {
                        window_text(item.hwndItem)
                    },
                    rect,
                    font,
                    if item.itemState & ODS_DISABLED != 0 {
                        t.muted
                    } else if primary {
                        t.on_accent
                    } else if disclosure.is_some() || selected || nav && keyboard_focus {
                        t.accent
                    } else if quiet && !hover && !keyboard_focus {
                        t.muted
                    } else if nav && !hover {
                        design::blend(t.muted, t.text, 52)
                    } else {
                        t.text
                    },
                    align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                // Navigation uses its fill and text color for keyboard focus.
                // DrawFocusRect XORs a dotted outline, which becomes a colored
                // hairline after a mouse click and fights the selected state.
                if !nav && keyboard_focus {
                    let mut focus = item.rcItem;
                    InflateRect(&mut focus, -s(3), -s(3));
                    DrawFocusRect(item.hDC, &focus);
                }
                Some(1)
            }
            _ => None,
        }
    }
}
const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
unsafe fn make_font(height: i32, weight: i32, family: &str) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            // Subpixel RGB smoothing assumes a fixed opaque background.
            // On glass use neutral glyph edges like the DirectWrite renderer.
            if interface::style() == config::InterfaceStyle::LiquidGlass {
                ANTIALIASED_QUALITY as u32
            } else {
                DEFAULT_QUALITY as u32
            },
            DEFAULT_PITCH as u32,
            wide(family).as_ptr(),
        )
    }
}
unsafe fn window_text(hwnd: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buffer = vec![0; n + 1];
        let actual = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
        String::from_utf16_lossy(&buffer[..actual])
    }
}
unsafe fn open_target(target: &str) {
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(target).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
fn system_dark() -> bool {
    dark_preference("AppsUseLightTheme")
}
fn dark_preference(name: &str) -> bool {
    unsafe {
        use windows_sys::Win32::System::Registry::*;
        let mut value = 1u32;
        let mut size = 4;
        let result = RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut value as *mut _ as _,
            &mut size,
        );
        result == ERROR_SUCCESS && value == 0
    }
}
