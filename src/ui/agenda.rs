//! Agenda editor and timer controls, backed by the same durable store as the
//! calendar and background notification pump.
use super::*;
use chrono::{NaiveDate, NaiveTime};
use litetray::organizer::{Entry, FocusSettings, Kind, Phase, Repeat, Store};
pub(super) const ID: u16 = 960;
pub(super) const HISTORY_TAB: usize = 2;
pub(super) const CHANGED: u32 = WM_APP + 84;
pub(super) const OPEN_DATE: u32 = WM_APP + 85;
pub(super) const OPEN_ENTRY: u32 = WM_APP + 86;
pub(super) const OPEN_ALARMS: u32 = WM_APP + 87;
const CLASS: &str = "LiteTray.Organizer.1";
const SS_CENTER: u32 = 1;
const LIST: u16 = 4000;
const NEW: u16 = 4001;
const ALL_DATES: u16 = 4003;
const SCOPE: u16 = 4004;
const EMPTY: u16 = 4005;
const TITLE: u16 = 4010;
const DATE: u16 = 4012;
const TIME: u16 = 4013;
const REPEAT: u16 = 4014;
const REMIND: u16 = 4015;
const NOTES: u16 = 4016;
const DONE: u16 = 4017;
pub(super) const ENABLED: u16 = 4018;
const COMMIT: u16 = 4020;
const DELETE: u16 = 4021;
const MESSAGE: u16 = 4022;
const ALL_DAY_HINT: u16 = 4024;
const FOCUS_TIME: u16 = 4100;
const FOCUS_PHASE: u16 = 4101;
const FOCUS_TOGGLE: u16 = 4102;
const FOCUS_RESET: u16 = 4103;
const FOCUS_SAVE: u16 = 4104;
const FOCUS_ADJUST: u16 = 4105;
const FOCUS_SUMMARY: u16 = 4106;
const FOCUS_WORK: u16 = 4110;
const FOCUS_SHORT: u16 = 4111;
const FOCUS_LONG: u16 = 4112;
const FOCUS_ROUNDS: u16 = 4113;
const TIMER_TITLE: u16 = 4120;
const TIMER_MINUTES: u16 = 4121;
const TIMER_START: u16 = 4122;
const TIMER_TOGGLE: u16 = 4123;
const TIMER_DELETE: u16 = 4124;
const HISTORY: u16 = 4130;
const EMPTY_TIMERS: u16 = 4131;
const EMPTY_HISTORY: u16 = 4132;
const KIND: u16 = 4200;
const DETAILS: u16 = 4201;
const EDIT_HEADING: u16 = 4023;
const SOUND_DURATION_LABEL: u16 = 4408;
const PRESET: u16 = 4140;
const MINUTES: [u32; 4] = [5, 10, 15, 30];
const TIMER_TAB: u16 = 4300;
const SOUND_CHOICE: u16 = 4400;
const SOUND_PATH: u16 = 4401;
const SOUND_SECONDS: u16 = 4402;
const SOUND_BROWSE: u16 = 4403;
const SOUND_PREVIEW: u16 = 4404;
const SOUND_SAVE: u16 = 4405;
const SOUND_STOP: u16 = 4406;
const SOUND_FILE_LABEL: u16 = 4407;
const SOUND_POLL: usize = 1;
const PREVIEW_MESSAGE: &str = "试听中 · 5 秒后自动停止";
const LEADS: [Option<u32>; 8] = [
    None,
    Some(0),
    Some(5),
    Some(15),
    Some(30),
    Some(60),
    Some(1440),
    Some(10080),
];

#[derive(Clone)]
struct Draft {
    selected: u64,
    expanded: bool,
    text: HashMap<u16, String>,
    choices: HashMap<u16, usize>,
    checks: HashMap<u16, bool>,
}
#[derive(Clone)]
pub(super) struct Snapshot {
    pub(super) page: usize,
    selected: u64,
    kind_index: usize,
    scope: Option<NaiveDate>,
    text: HashMap<u16, String>,
    choices: HashMap<u16, usize>,
    checks: HashMap<u16, bool>,
    drafts: HashMap<usize, Draft>,
    tab: usize,
    expanded: bool,
}
impl Draft {
    fn from_entry(entry: &Entry, alarm: bool) -> Self {
        Self {
            selected: entry.id,
            expanded: !entry.notes.is_empty()
                || (!alarm && !entry.enabled)
                || (alarm
                    && (entry.repeat == Repeat::Once
                        || entry.remind_minutes != Some(0)
                        || entry.date > Local::now().date_naive())),
            text: HashMap::from([
                (TITLE, entry.title.clone()),
                (DATE, entry.date.to_string()),
                (
                    TIME,
                    entry
                        .time
                        .map(|t| t.format("%H:%M").to_string())
                        .unwrap_or_default(),
                ),
                (NOTES, entry.notes.clone()),
            ]),
            choices: HashMap::from([
                (
                    REPEAT,
                    Repeat::ALL.iter().position(|r| *r == entry.repeat).unwrap(),
                ),
                (
                    REMIND,
                    LEADS
                        .iter()
                        .position(|m| *m == entry.remind_minutes)
                        .unwrap_or(1)
                        .saturating_sub(usize::from(alarm)),
                ),
            ]),
            checks: HashMap::from([(DONE, entry.done), (ENABLED, entry.enabled)]),
        }
    }
    fn reconcile(
        &mut self,
        before: &organizer::Organizer,
        after: &organizer::Organizer,
        scope: Option<NaiveDate>,
    ) -> Result<(), ()> {
        let Some(old) = before
            .entries
            .iter()
            .find(|entry| entry.id == self.selected)
        else {
            return Ok(());
        };
        let new = after.entries.iter().find(|entry| entry.id == self.selected);
        if new == Some(old) {
            return Ok(());
        }
        let alarm = old.kind == Kind::Alarm;
        let original = Self::from_entry(old, alarm);
        // A selected, unmodified item can follow the remote copy. Delay the
        // update if a user is typing, including on a hidden editor tab.
        if original.text.iter().any(|(id, value)| {
            self.text
                .get(id)
                .is_some_and(|v| v.replace("\r\n", "\n") != value.replace("\r\n", "\n"))
        }) || original
            .choices
            .iter()
            .any(|(id, value)| self.choices.get(id).is_some_and(|v| v != value))
            || original
                .checks
                .iter()
                .any(|(id, value)| self.checks.get(id).is_some_and(|v| v != value))
        {
            return Err(());
        }
        let fallback = blank_entry(old.kind, scope);
        let updated = Self::from_entry(
            new.filter(|entry| entry.kind == old.kind)
                .unwrap_or(&fallback),
            alarm,
        );
        self.selected = updated.selected;
        self.expanded = updated.expanded;
        self.text.extend(updated.text);
        self.choices.extend(updated.choices);
        self.checks.extend(updated.checks);
        Ok(())
    }
}
fn blank_entry(kind: Kind, scope: Option<NaiveDate>) -> Entry {
    let mut entry = Entry::new(kind, scope.unwrap_or_else(|| Local::now().date_naive()));
    if kind == Kind::Alarm {
        entry.time = NaiveTime::from_hms_opt(8, 0, 0);
        entry.repeat = Repeat::Daily;
    }
    entry
}
impl Snapshot {
    pub(super) fn reconcile(
        &mut self,
        before: &organizer::Organizer,
        after: &organizer::Organizer,
    ) -> Result<(), ()> {
        if self.page == 9 {
            let old = &before.focus;
            let new = &after.focus;
            for (id, previous, next) in [
                (FOCUS_WORK, old.work, new.work),
                (FOCUS_SHORT, old.short_break, new.short_break),
                (FOCUS_LONG, old.long_break, new.long_break),
                (FOCUS_ROUNDS, old.rounds, new.rounds),
            ] {
                if previous != next
                    && let Some(field) = self.text.get_mut(&id)
                {
                    if *field != previous.to_string() {
                        return Err(());
                    }
                    *field = next.to_string();
                }
            }
            return Ok(());
        }
        let mut active = Draft {
            selected: self.selected,
            expanded: self.expanded,
            text: self.text.clone(),
            choices: self.choices.clone(),
            checks: self.checks.clone(),
        };
        active.reconcile(before, after, self.scope)?;
        self.selected = active.selected;
        self.expanded = active.expanded;
        self.text = active.text;
        self.choices = active.choices;
        self.checks = active.checks;
        for draft in self.drafts.values_mut() {
            draft.reconcile(before, after, self.scope)?;
        }
        Ok(())
    }
}
struct View {
    hwnd: HWND,
    root: HWND,
    dark: bool,
    store: Rc<RefCell<Store>>,
    controls: HashMap<u16, HWND>,
    children: Vec<HWND>,
    fonts: [HFONT; 4],
    dpi: u32,
    page: usize,
    selected: u64,
    scope: Option<NaiveDate>,
    kind_index: usize,
    ids: Vec<u64>,
    message: String,
    brush: HBRUSH,
    field_brush: HBRUSH,
    drafts: HashMap<usize, Draft>,
    tab: usize,
    groups: Vec<(usize, Vec<HWND>)>,
    details: Vec<HWND>,
    expanded: bool,
    focus_fields: Vec<HWND>,
    tips: Option<icons::Tips>,
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
            DeleteObject(self.brush);
            DeleteObject(self.field_brush);
        }
    }
}
pub(super) unsafe fn create(
    parent: HWND,
    bounds: RECT,
    dark: bool,
    store: Rc<RefCell<Store>>,
    page: usize,
    saved: Option<&Snapshot>,
) -> HWND {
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
            wide(tr(PAGES[page])).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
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
        let device_dpi = GetDpiForWindow(hwnd).max(96);
        let dpi = interface::layout_dpi(device_dpi);
        let scale = |n| interface::text_pixels(n, device_dpi);
        let face = design::font_face();
        let t = design::Theme::new(dark);
        let error = store.borrow().error.clone().unwrap_or_default();
        let mut view = View {
            hwnd,
            root: GetAncestor(parent, GA_ROOT),
            dark,
            store,
            controls: HashMap::new(),
            children: vec![],
            fonts: [
                make_font(scale(14), 400, &face),
                make_font(scale(12), 400, &face),
                make_font(scale(80), 500, &face),
                make_font(scale(26), 600, &face),
            ],
            dpi,
            page,
            selected: 0,
            scope: None,
            kind_index: if page == 6 { 6 } else { 2 },
            ids: vec![],
            message: error,
            brush: CreateSolidBrush(t.surface),
            field_brush: CreateSolidBrush(t.field),
            drafts: HashMap::new(),
            tab: 0,
            groups: vec![],
            details: vec![],
            expanded: false,
            focus_fields: vec![],
            tips: None,
        };
        if let Some(saved) = saved.filter(|s| s.page == page) {
            view.selected = saved.selected;
            view.scope = saved.scope;
            view.kind_index = saved.kind_index;
            view.drafts = saved.drafts.clone();
            view.tab = saved.tab;
            view.expanded = saved.expanded;
        }
        // Build before installing state: synchronous native control messages
        // during construction cannot reenter a partially built editor.
        view.layout();
        if page != 9 && saved.is_none() {
            view.new_entry();
        }
        view.populate();
        if let Some(saved) = saved.filter(|s| s.page == page) {
            view.restore(saved);
            view.update_tabs();
        }
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            Box::into_raw(Box::new(RefCell::new(view))) as isize,
        );
        hwnd
    }
}
pub(super) unsafe fn snapshot(hwnd: HWND) -> Option<Snapshot> {
    unsafe {
        (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>)
            .as_ref()?
            .try_borrow()
            .ok()
            .map(|v| v.snapshot())
    }
}
pub(super) unsafe fn tick(hwnd: HWND) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            if view.page == 6 {
                view.sync_sound_button();
            }
            view.update_timer_labels();
            if view.page == 9 && view.tab == 1 {
                // Only running countdown rows change each second.
                InvalidateRect(view.field(LIST), null(), 0);
            }
        }
    }
}
pub(super) unsafe fn apply_snapshot(hwnd: HWND, snapshot: &Snapshot) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            view.selected = snapshot.selected;
            view.expanded = snapshot.expanded;
            view.drafts = snapshot.drafts.clone();
            view.restore(snapshot);
            view.populate();
        }
    }
}
pub(super) unsafe fn refresh(hwnd: HWND) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            view.populate();
        }
    }
}
/// Shows a view that was kept while hidden as a newly created one would
/// appear: with the current store contents and without an old notice.
pub(super) unsafe fn resume(hwnd: HWND) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            let error = view.store.borrow().error.clone();
            view.message = error.unwrap_or_default();
            set_text(view.field(MESSAGE), &view.message);
            view.populate();
        }
    }
}
pub(super) unsafe fn open_date(hwnd: HWND, date: NaiveDate) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            view.scope = Some(date);
            view.selected = 0;
            view.kind_index = 2;
            view.load_entry(&Entry::new(Kind::Event, date));
            set_text(
                view.field(SCOPE),
                &date.format(tr("%Y年%m月%d日")).to_string(),
            );
            view.populate();
        }
    }
}
pub(super) unsafe fn open_entry(hwnd: HWND, id: u64) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            let entry = view
                .store
                .borrow()
                .data
                .entries
                .iter()
                .find(|e| e.id == id)
                .cloned();
            if let Some(entry) = entry {
                view.selected = id;
                view.scope = None;
                view.tab = 0;
                view.load_entry(&entry);
                view.populate();
            }
        }
    }
}
pub(super) unsafe fn open_tab(hwnd: HWND, tab: usize) {
    unsafe {
        if let Some(cell) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            view.select_tab(tab);
        }
    }
}
impl View {
    unsafe fn select_tab(&mut self, tab: usize) {
        unsafe {
            self.tab = tab;
            self.message.clear();
            set_text(self.field(MESSAGE), "");
            self.update_tabs();
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    fn kind(&self) -> Kind {
        Kind::ALL[self.kind_index.saturating_sub(1).min(5)]
    }
    unsafe fn switch_kind(&mut self, index: usize) {
        unsafe {
            if index == self.kind_index {
                return;
            }
            let old = self.snapshot();
            self.drafts.insert(
                self.kind_index,
                Draft {
                    selected: self.selected,
                    expanded: self.expanded,
                    text: old.text,
                    choices: old.choices,
                    checks: old.checks,
                },
            );
            self.kind_index = index;
            if let Some(draft) = self.drafts.remove(&index) {
                self.selected = draft.selected;
                self.expanded = draft.expanded;
                for (id, text) in draft.text {
                    set_text(self.field(id), &text);
                }
                for (id, choice) in draft.choices {
                    SendMessageW(self.field(id), CB_SETCURSEL, choice, 0);
                }
                for (id, check) in draft.checks {
                    SendMessageW(self.field(id), BM_SETCHECK, usize::from(check), 0);
                }
            } else {
                self.new_entry();
            }
            self.populate();
        }
    }
    unsafe fn new_entry(&mut self) {
        unsafe {
            self.selected = 0;
            let entry = blank_entry(self.kind(), self.scope);
            self.load_entry(&entry);
        }
    }
    fn read_sound(&self) -> Result<organizer::SoundSettings, String> {
        let tone = self.choice(SOUND_CHOICE) as u8;
        let settings = organizer::SoundSettings {
            tone,
            custom_file: self.value(SOUND_PATH).trim().into(),
            seconds: if tone == 0 {
                self.store.borrow().data.sound.seconds
            } else {
                self.value(SOUND_SECONDS)
                    .trim()
                    .parse()
                    .map_err(|_| "响铃时长请填写整数")?
            },
        };
        settings.validate()?;
        if settings.tone != 0 && settings.path().is_none_or(|p| !p.is_file()) {
            return Err("铃声文件不存在，请重新选择".into());
        }
        Ok(settings)
    }
    fn s(&self, n: i32) -> i32 {
        n * self.dpi as i32 / 96
    }
    fn field(&self, id: u16) -> HWND {
        self.controls.get(&id).copied().unwrap_or(null_mut())
    }
    fn value(&self, id: u16) -> String {
        unsafe { window_text(self.field(id)) }
    }
    fn choice(&self, id: u16) -> usize {
        unsafe { SendMessageW(self.field(id), CB_GETCURSEL, 0, 0).max(0) as usize }
    }
    fn checked(&self, id: u16) -> bool {
        unsafe { SendMessageW(self.field(id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Native control rectangle and identity"
    )]
    unsafe fn control(
        &mut self,
        class: &str,
        label: &str,
        id: u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> HWND {
        unsafe {
            let style = if class == "STATIC" {
                style | 0x80 // SS_NOPREFIX
            } else if class == "COMBOBOX" {
                style | CBS_OWNERDRAWFIXED as u32 | CBS_HASSTRINGS as u32
            } else {
                style
            };
            let hwnd = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(if class == "EDIT" { label } else { tr(label) }).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                self.s(x),
                self.s(y),
                self.s(w.max(30)),
                self.s(h),
                self.hwnd,
                id as usize as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            SendMessageW(hwnd, WM_SETFONT, self.fonts[0] as usize, 0);
            if class == "EDIT" {
                SetPropW(hwnd, wide("LiteTray.Field").as_ptr(), 1usize as HANDLE);
                SendMessageW(
                    hwnd,
                    EM_SETMARGINS,
                    (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                    (8 << 16) | 8,
                );
                SendMessageW(
                    hwnd,
                    EM_SETLIMITTEXT,
                    if id == NOTES { 2000 } else { 120 },
                    0,
                );
            }
            if class == "COMBOBOX" || class == "LISTBOX" || class == "BUTTON" {
                SetWindowTheme(
                    hwnd,
                    wide(if self.dark {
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
            if class == "COMBOBOX" {
                design::style_combo(hwnd, self.dark, self.dpi);
            }
            if class == "EDIT" {
                widgets::style_edit(hwnd, self.dark, self.dpi);
                widgets::center_edit(hwnd);
            }
            if class == "STATIC" {
                SetPropW(hwnd, wide("LiteTray.Surface").as_ptr(), 1usize as HANDLE);
                widgets::style_static(hwnd);
            } else if class == "LISTBOX"
                || class == "BUTTON" && style & 0xf == BS_AUTOCHECKBOX as u32
            {
                widgets::glass_control(hwnd);
            }
            self.children.push(hwnd);
            if id != 0 {
                self.controls.insert(id, hwnd);
            }
            hwnd
        }
    }
    unsafe fn label(&mut self, label: &str, x: i32, y: i32, w: i32) {
        unsafe {
            self.control("STATIC", label, 0, 0, x, y, w, 24);
        }
    }
    unsafe fn button(&mut self, label: &str, id: u16, x: i32, y: i32, w: i32) {
        unsafe {
            self.control(
                "BUTTON",
                label,
                id,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                x,
                y,
                w,
                34,
            );
        }
    }
    unsafe fn edit(&mut self, label: &str, value: &str, id: u16, x: i32, y: i32, w: i32) {
        unsafe {
            self.label(label, x, y, w);
            self.control(
                "EDIT",
                value,
                id,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x,
                y + 28,
                w,
                32,
            );
        }
    }
    unsafe fn combo(&mut self, items: &[&str], index: usize, id: u16, x: i32, y: i32, w: i32) {
        unsafe {
            let hwnd = self.control(
                "COMBOBOX",
                "",
                id,
                WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
                x,
                y,
                w,
                240,
            );
            for item in items {
                SendMessageW(hwnd, CB_ADDSTRING, 0, wide(tr(item)).as_ptr() as isize);
            }
            SendMessageW(hwnd, CB_SETCURSEL, index, 0);
        }
    }
    unsafe fn layout(&mut self) {
        unsafe {
            let mut rect: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rect);
            let width = rect.right * 96 / self.dpi as i32;
            let height = rect.bottom * 96 / self.dpi as i32;
            match self.page {
                9 => self.focus_layout(width, height),
                6 => {
                    self.button("返回闹钟", TIMER_TAB, 24, 20, 150);
                    self.button("铃声", TIMER_TAB + 3, width - 254, 20, 100);
                    self.button("提醒记录", TIMER_TAB + 2, width - 144, 20, 120);
                    self.entry_layout(width, height);
                    self.reminder_layout(width, height);
                }
                _ => self.entry_layout(width, height),
            }
            let mut message_width = width - 56;
            if self.page == 6 {
                self.button("停止响铃", SOUND_STOP, width - 158, height - 54, 130);
                ShowWindow(self.field(SOUND_STOP), SW_HIDE);
                message_width -= 150;
            }
            self.control(
                "STATIC",
                &self.message.clone(),
                MESSAGE,
                0,
                28,
                height - 47,
                message_width,
                26,
            );
        }
    }
    unsafe fn entry_layout(&mut self, width: i32, height: i32) {
        unsafe {
            let alarm = self.page == 6;
            let start = self.children.len();
            let top = if alarm { 74 } else { 28 };
            let left = (width * 41 / 100).clamp(300, 440);
            let x = left + 38;
            let w = width - x - 32;
            let half = (w - 16) / 2;
            let right = x + half + 16;
            let heading = self.control(
                "STATIC",
                if alarm {
                    "我的闹钟"
                } else {
                    "全部事项"
                },
                SCOPE,
                0,
                28,
                top + 5,
                left - 166,
                26,
            );
            widgets::heading(heading, GetDpiForWindow(heading).max(96));
            if !alarm {
                self.button("全部日期", ALL_DATES, left - 148, top, 98);
            }
            let add = if alarm {
                "新建闹钟"
            } else {
                "新建事项"
            };
            self.button(add, NEW, left - 34, top, 34);
            let mut tips = icons::Tips::new(self.hwnd);
            tips.add(self.hwnd, self.field(NEW), add);
            self.tips = Some(tips);
            self.list(28, top + 56, left - 28, height - top - 122);
            self.control(
                "STATIC",
                if alarm {
                    "暂无闹钟"
                } else {
                    "暂无事项"
                },
                EMPTY,
                SS_CENTER,
                28,
                top + 110,
                left - 28,
                36,
            );
            let heading = self.control("STATIC", add, EDIT_HEADING, 0, x, top + 5, w - 168, 26);
            widgets::heading(heading, GetDpiForWindow(heading).max(96));
            if !alarm {
                self.combo(
                    &Kind::ALL.map(Kind::label)[..5],
                    self.kind_index - 1,
                    KIND,
                    x + w - 152,
                    top,
                    152,
                );
            }
            let line = top + 56;
            let title_y = if alarm { line + 84 } else { line };
            if alarm {
                self.edit("响铃时间", "08:00", TIME, x, line, half);
                self.label("重复", right, line, half);
                self.combo(
                    &Repeat::ALL.map(Repeat::label),
                    1,
                    REPEAT,
                    right,
                    line + 28,
                    half,
                );
            }
            let title = self.control(
                "EDIT",
                "",
                TITLE,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x,
                title_y,
                w,
                34,
            );
            SendMessageW(
                title,
                EM_SETCUEBANNER,
                0,
                wide(tr(if alarm {
                    "闹钟名称（可选）"
                } else {
                    "输入事项标题"
                }))
                .as_ptr() as isize,
            );
            if !alarm {
                self.edit("日期", "", DATE, x, line + 58, half);
                self.edit("时间", "", TIME, right, line + 58, half);
                SendMessageW(
                    self.field(TIME),
                    EM_SETCUEBANNER,
                    0,
                    wide(tr("全天")).as_ptr() as isize,
                );
                self.label("重复", x, line + 140, half);
                self.combo(
                    &Repeat::ALL.map(Repeat::label),
                    0,
                    REPEAT,
                    x,
                    line + 168,
                    half,
                );
                let hint = self.control(
                    "STATIC",
                    "全天事项在 09:00 提醒",
                    ALL_DAY_HINT,
                    0,
                    x,
                    line + 212,
                    w,
                    24,
                );
                SetPropW(hint, wide("LiteTray.Muted").as_ptr(), 1usize as HANDLE);
                self.control(
                    "BUTTON",
                    "已完成",
                    DONE,
                    WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                    right,
                    line + 248,
                    half,
                    30,
                );
            }
            let options_y = line + if alarm { 140 } else { 248 };
            self.button("更多选项", DETAILS, x, options_y, 146);
            let enabled = self.control(
                "BUTTON",
                if alarm {
                    "启用闹钟"
                } else {
                    "启用事项"
                },
                ENABLED,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                if alarm { right } else { x },
                options_y + if alarm { 0 } else { 130 },
                half,
                30,
            );
            SendMessageW(enabled, BM_SETCHECK, BST_CHECKED as usize, 0);
            if !alarm {
                self.details.push(enabled);
            }
            let advanced = self.children.len();
            if alarm {
                self.edit("起始日期", "", DATE, x, options_y + 46, half);
            }
            let remind_y = if alarm { options_y + 46 } else { line + 140 };
            self.label("提醒", right, remind_y, half);
            let leads = [
                "不提醒",
                "准时",
                "提前 5 分钟",
                "提前 15 分钟",
                "提前 30 分钟",
                "提前 1 小时",
                "提前 1 天",
                "提前 7 天",
            ];
            self.combo(
                &leads[usize::from(alarm)..],
                usize::from(!alarm),
                REMIND,
                right,
                remind_y + 28,
                half,
            );
            let notes_y = options_y + if alarm { 124 } else { 48 };
            let notes = self.control(
                "EDIT",
                "",
                NOTES,
                WS_TABSTOP
                    | ES_MULTILINE as u32
                    | ES_AUTOVSCROLL as u32
                    | ES_WANTRETURN as u32
                    | WS_VSCROLL,
                x,
                notes_y,
                w,
                66,
            );
            SendMessageW(
                notes,
                EM_SETCUEBANNER,
                0,
                wide(tr("备注")).as_ptr() as isize,
            );
            if alarm {
                self.details.extend_from_slice(&self.children[advanced..]);
            } else {
                self.details.push(notes);
            }
            self.button("保存", COMMIT, x, options_y + 58, half);
            self.button("删除", DELETE, right, options_y + 58, half);
            self.groups.push((0, self.children[start..].to_vec()));
        }
    }
    unsafe fn list(&mut self, x: i32, y: i32, width: i32, height: i32) {
        unsafe {
            let list = self.control(
                "LISTBOX",
                "",
                LIST,
                WS_TABSTOP
                    | WS_VSCROLL
                    | LBS_NOTIFY as u32
                    | LBS_OWNERDRAWFIXED as u32
                    | LBS_HASSTRINGS as u32
                    | LBS_NOINTEGRALHEIGHT as u32,
                x,
                y,
                width,
                height,
            );
            SendMessageW(list, LB_SETITEMHEIGHT, 0, self.s(72) as isize);
        }
    }
    unsafe fn focus_layout(&mut self, width: i32, height: i32) {
        unsafe {
            self.button("番茄钟", TIMER_TAB, width / 2 - 124, 24, 120);
            self.button("倒计时", TIMER_TAB + 1, width / 2 + 4, 24, 120);
            let half = (width - 104) / 2;
            let right = 72 + half;
            let start = self.children.len();
            let section = (width - 64).min(744);
            let left = (width - section) / 2;
            let top = ((height - 350) / 2).min(height - 524).max(64);
            self.control(
                "STATIC",
                "准备专注",
                FOCUS_PHASE,
                SS_CENTER,
                left,
                top,
                section,
                26,
            );
            let clock = self.control(
                "STATIC",
                "25:00",
                FOCUS_TIME,
                SS_CENTER,
                left,
                top + 30,
                section,
                116,
            );
            SendMessageW(clock, WM_SETFONT, self.fonts[2] as usize, 0);
            let actions = (half - 16) / 2;
            let start_x = (width - 300) / 2;
            self.button("开始专注", FOCUS_TOGGLE, start_x, top + 168, 182);
            self.button("重置", FOCUS_RESET, start_x + 194, top + 168, 106);
            self.rule(left, top + 258, section);
            self.control(
                "STATIC",
                "",
                FOCUS_SUMMARY,
                0,
                left,
                top + 287,
                section - 172,
                26,
            );
            self.button(
                "调整节奏",
                FOCUS_ADJUST,
                left + section - 148,
                top + 280,
                148,
            );
            self.groups.push((0, self.children[start..].to_vec()));
            let fields_start = self.children.len();
            let cell = (section - 48) / 4;
            let settings = self.store.borrow().data.focus.clone();
            for (i, (name, id, value)) in [
                ("专注 / 分钟", FOCUS_WORK, settings.work),
                ("短休息 / 分钟", FOCUS_SHORT, settings.short_break),
                ("长休息 / 分钟", FOCUS_LONG, settings.long_break),
                ("长休息间隔 / 轮", FOCUS_ROUNDS, settings.rounds),
            ]
            .into_iter()
            .enumerate()
            {
                self.edit(
                    name,
                    &value.to_string(),
                    id,
                    left + i as i32 * (cell + 16),
                    top + 326,
                    cell,
                );
            }
            self.button("保存节奏", FOCUS_SAVE, left + section - 148, top + 396, 148);
            self.focus_fields = self.children[fields_start..].to_vec();
            let start = self.children.len();
            self.heading("计时器", 32, 100, half);
            let list_height = height - 292;
            self.list(32, 148, half, list_height);
            self.control(
                "STATIC",
                "暂无计时器",
                EMPTY_TIMERS,
                SS_CENTER,
                32,
                198,
                half,
                32,
            );
            self.button("暂停", TIMER_TOGGLE, 32, 164 + list_height, actions);
            self.button(
                "删除",
                TIMER_DELETE,
                48 + actions,
                164 + list_height,
                actions,
            );
            self.heading("新建倒计时", right, 100, half);
            self.edit("时长（分钟）", "10", TIMER_MINUTES, right, 148, half);
            let cell = (half - 24) / 4;
            for (index, minutes) in MINUTES.into_iter().enumerate() {
                let label = if i18n::english() {
                    format!("{minutes} min")
                } else {
                    format!("{minutes} 分钟")
                };
                self.button(
                    &label,
                    PRESET + index as u16,
                    right + (cell + 8) * index as i32,
                    224,
                    cell,
                );
            }
            self.edit("名称（可选）", "", TIMER_TITLE, right, 282, half);
            self.button("开始计时", TIMER_START, right, 374, half);
            self.groups.push((1, self.children[start..].to_vec()));
        }
    }
    unsafe fn reminder_layout(&mut self, width: i32, height: i32) {
        unsafe {
            let start = self.children.len();
            self.heading("最近提醒", 32, 90, width - 64);
            self.control(
                "LISTBOX",
                "",
                HISTORY,
                WS_TABSTOP | WS_VSCROLL | LBS_HASSTRINGS as u32 | LBS_NOINTEGRALHEIGHT as u32,
                32,
                140,
                width - 64,
                height - 214,
            );
            self.control(
                "STATIC",
                "暂无提醒记录",
                EMPTY_HISTORY,
                SS_CENTER,
                32,
                216,
                width - 64,
                32,
            );
            self.groups.push((2, self.children[start..].to_vec()));
            let start = self.children.len();
            let sound = self.store.borrow().data.sound.clone();
            let section = (width - 64).min(640);
            let left = (width - section) / 2;
            let top = ((height - 300) / 2).clamp(80, 164);
            self.heading("声音与时长", left, top, section);
            self.label("提醒铃声", left, top + 58, section - 240);
            self.combo(
                &[
                    "静音",
                    "Windows 闹钟 1",
                    "Windows 闹钟 2",
                    "Windows 闹钟 3",
                    "Windows 闹钟 4",
                    "Windows 闹钟 5",
                    "Windows 闹钟 6",
                    "Windows 闹钟 7",
                    "Windows 闹钟 8",
                    "Windows 闹钟 9",
                    "Windows 闹钟 10",
                    "自定义 WAV",
                ],
                sound.tone as usize,
                SOUND_CHOICE,
                left,
                top + 86,
                section - 240,
            );
            self.control(
                "STATIC",
                "响铃时长 / 秒（5–120）",
                SOUND_DURATION_LABEL,
                0,
                left + section - 220,
                top + 58,
                220,
                24,
            );
            self.control(
                "EDIT",
                &sound.seconds.to_string(),
                SOUND_SECONDS,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                left + section - 220,
                top + 86,
                220,
                32,
            );
            self.control(
                "STATIC",
                "自定义音乐 · WAV 文件",
                SOUND_FILE_LABEL,
                0,
                left,
                top + 140,
                section,
                24,
            );
            self.control(
                "EDIT",
                &sound.custom_file,
                SOUND_PATH,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                left,
                top + 168,
                section - 158,
                32,
            );
            SendMessageW(self.field(SOUND_PATH), EM_SETLIMITTEXT, 32767, 0);
            SendMessageW(
                self.field(SOUND_PATH),
                EM_SETCUEBANNER,
                0,
                wide(tr("选择自定义 WAV 时填写")).as_ptr() as isize,
            );
            self.button(
                "选择文件…",
                SOUND_BROWSE,
                left + section - 142,
                top + 168,
                142,
            );
            self.button("保存铃声", SOUND_SAVE, left, top + 144, 160);
            self.button("试听 5 秒", SOUND_PREVIEW, left + 172, top + 144, 144);
            self.groups.push((3, self.children[start..].to_vec()));
        }
    }
    unsafe fn heading(&mut self, text: &str, x: i32, y: i32, width: i32) {
        unsafe {
            let hwnd = self.control("STATIC", text, 0, 0, x, y, width, 26);
            widgets::heading(hwnd, GetDpiForWindow(hwnd).max(96));
        }
    }
    unsafe fn rule(&mut self, x: i32, y: i32, width: i32) {
        unsafe {
            let hwnd = self.control("STATIC", "", 0, 0, x, y, width, 1);
            widgets::divider(hwnd);
        }
    }
    unsafe fn update_all_day_hint(&self) {
        if self.page != 8 {
            return;
        }
        unsafe {
            let all_day = self.value(TIME).trim().is_empty()
                && self.checked(ENABLED)
                && self.choice(REMIND) != 0;
            ShowWindow(
                self.field(ALL_DAY_HINT),
                if all_day { SW_SHOWNA } else { SW_HIDE },
            );
        }
    }
    unsafe fn update_sound_fields(&self) {
        unsafe {
            let custom = self.choice(SOUND_CHOICE) == 11;
            let silent = self.choice(SOUND_CHOICE) == 0;
            for id in [SOUND_DURATION_LABEL, SOUND_SECONDS, SOUND_PREVIEW] {
                ShowWindow(self.field(id), if silent { SW_HIDE } else { SW_SHOWNA });
            }
            for id in [SOUND_FILE_LABEL, SOUND_PATH, SOUND_BROWSE] {
                ShowWindow(self.field(id), if custom { SW_SHOWNA } else { SW_HIDE });
            }
            let mut anchor: RECT = std::mem::zeroed();
            GetWindowRect(
                self.field(if custom { SOUND_PATH } else { SOUND_CHOICE }),
                &mut anchor,
            );
            let mut point = POINT {
                x: anchor.left,
                y: anchor.top,
            };
            ScreenToClient(self.hwnd, &mut point);
            for (id, offset) in [(SOUND_SAVE, 0), (SOUND_PREVIEW, 172)] {
                SetWindowPos(
                    self.field(id),
                    null_mut(),
                    point.x + self.s(offset),
                    point.y + self.s(58),
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    unsafe fn update_tabs(&self) {
        unsafe {
            for (index, group) in &self.groups {
                if let Some(&button) = self.controls.get(&(TIMER_TAB + *index as u16)) {
                    InvalidateRect(button, null(), 0);
                }
                for &hwnd in group {
                    ShowWindow(
                        hwnd,
                        if *index == self.tab {
                            SW_SHOWNA
                        } else {
                            SW_HIDE
                        },
                    );
                }
            }
            if self.page == 9 {
                for &hwnd in &self.focus_fields {
                    ShowWindow(
                        hwnd,
                        if self.tab == 0 && self.expanded {
                            SW_SHOWNA
                        } else {
                            SW_HIDE
                        },
                    );
                }
                if self.tab == 0 {
                    let settings = &self.store.borrow().data.focus;
                    let summary = if i18n::english() {
                        format!(
                            "Focus {}m   ·   Short {}m   ·   Long {}m / {} rounds",
                            settings.work,
                            settings.short_break,
                            settings.long_break,
                            settings.rounds
                        )
                    } else {
                        format!(
                            "专注 {} 分钟   ·   短休 {} 分钟   ·   每 {} 轮长休 {} 分钟",
                            settings.work,
                            settings.short_break,
                            settings.rounds,
                            settings.long_break
                        )
                    };
                    set_text(self.field(FOCUS_SUMMARY), &summary);
                    set_text(
                        self.field(FOCUS_ADJUST),
                        if self.expanded {
                            "收起"
                        } else {
                            "调整节奏"
                        },
                    );
                }
                self.update_timer_labels();
            }
            if self.page == 6 {
                ShowWindow(
                    self.field(TIMER_TAB),
                    if self.tab == 0 { SW_HIDE } else { SW_SHOWNA },
                );
            }
            if self.tab == 3 {
                self.update_sound_fields();
                return;
            }
            if self.tab == HISTORY_TAB {
                let empty = SendMessageW(self.field(HISTORY), LB_GETCOUNT, 0, 0) == 0;
                ShowWindow(self.field(HISTORY), if empty { SW_HIDE } else { SW_SHOWNA });
                ShowWindow(
                    self.field(EMPTY_HISTORY),
                    if empty { SW_SHOWNA } else { SW_HIDE },
                );
                return;
            }
            if self.page == 9 && self.tab == 0 {
                return;
            }
            let empty = self.field(if self.page == 9 { EMPTY_TIMERS } else { EMPTY });
            ShowWindow(
                self.field(LIST),
                if self.ids.is_empty() {
                    SW_HIDE
                } else {
                    SW_SHOWNA
                },
            );
            ShowWindow(
                empty,
                if self.ids.is_empty() {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
            if self.page != 9 {
                self.update_editor();
            }
        }
    }
    unsafe fn update_editor(&self) {
        unsafe {
            let editing = self.selected != 0;
            let alarm = self.page == 6;
            let delete = self.field(DELETE);
            if !editing && GetFocus() == delete {
                SetFocus(self.field(TITLE));
            }
            ShowWindow(delete, if editing { SW_SHOWNA } else { SW_HIDE });
            EnableWindow(delete, i32::from(editing));
            if !alarm {
                ShowWindow(
                    self.field(ALL_DATES),
                    if self.scope.is_some() {
                        SW_SHOWNA
                    } else {
                        SW_HIDE
                    },
                );
                if let Some(date) = self.scope {
                    set_text(
                        self.field(SCOPE),
                        &date.format(tr("%Y年%m月%d日")).to_string(),
                    );
                } else {
                    set_text(self.field(SCOPE), "全部事项");
                }
                SendMessageW(self.field(KIND), CB_SETCURSEL, self.kind_index - 1, 0);
                EnableWindow(self.field(KIND), i32::from(!editing));
                self.update_all_day_hint();
                ShowWindow(
                    self.field(DONE),
                    if self.kind() == Kind::Todo {
                        SW_SHOWNA
                    } else {
                        SW_HIDE
                    },
                );
            }
            for &field in &self.details {
                ShowWindow(field, if self.expanded { SW_SHOWNA } else { SW_HIDE });
            }
            set_text(
                self.field(DETAILS),
                if self.expanded {
                    "收起"
                } else {
                    "更多选项"
                },
            );
            let offset = if !self.expanded {
                58
            } else if alarm {
                210
            } else {
                178
            };
            let mut anchor: RECT = std::mem::zeroed();
            GetWindowRect(self.field(DETAILS), &mut anchor);
            let mut point = POINT {
                x: anchor.left,
                y: anchor.top,
            };
            ScreenToClient(self.hwnd, &mut point);
            for id in [COMMIT, DELETE] {
                let mut bounds: RECT = std::mem::zeroed();
                GetWindowRect(self.field(id), &mut bounds);
                let mut pos = POINT {
                    x: bounds.left,
                    y: bounds.top,
                };
                ScreenToClient(self.hwnd, &mut pos);
                SetWindowPos(
                    self.field(id),
                    null_mut(),
                    pos.x,
                    point.y + self.s(offset),
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            let label = |verb| {
                format!(
                    "{}{}{}",
                    tr(verb),
                    if i18n::english() { " " } else { "" },
                    tr(self.kind().label())
                )
            };
            set_text(self.field(COMMIT), &label("保存"));
            set_text(
                self.field(EDIT_HEADING),
                &label(if editing { "编辑" } else { "新建" }),
            );
        }
    }
    unsafe fn populate(&mut self) {
        unsafe {
            let store = self.store.borrow();
            let today = Local::now().date_naive();
            let rows: Vec<_> = if self.page == 9 {
                store
                    .data
                    .timers
                    .iter()
                    .filter(|t| t.phase == Phase::Countdown)
                    .map(|t| (t.id, &t.title))
                    .collect()
            } else {
                let mut entries: Vec<_> = store
                    .data
                    .entries
                    .iter()
                    .filter(|e| {
                        (self.page == 6) == (e.kind == Kind::Alarm)
                            && self.scope.is_none_or(|d| {
                                e.occurs_on(d) || (e.date == d && (e.done || !e.enabled))
                            })
                    })
                    .collect();
                if self.page == 6 {
                    entries.sort_by_key(|e| (e.time, e.id));
                } else {
                    entries.sort_by_cached_key(|e| {
                        (
                            e.done,
                            !e.enabled,
                            e.next_date(today).unwrap_or(e.date),
                            e.time,
                            e.id,
                        )
                    });
                }
                entries.into_iter().map(|e| (e.id, &e.title)).collect()
            };
            let list = self.field(LIST);
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            self.ids.clear();
            for (id, title) in rows {
                self.ids.push(id);
                SendMessageW(list, LB_ADDSTRING, 0, wide(title).as_ptr() as isize);
            }
            if let Some(index) = self.ids.iter().position(|id| *id == self.selected) {
                SendMessageW(list, LB_SETCURSEL, index, 0);
            }
            if self.page == 6 {
                SendMessageW(self.field(HISTORY), LB_RESETCONTENT, 0, 0);
                for notice in store.data.notices.iter().rev() {
                    let line = format!(
                        "{}  {} · {}",
                        notice.at.with_timezone(&Local).format("%m-%d %H:%M"),
                        notice.title,
                        notice.body.lines().next().unwrap_or("")
                    );
                    SendMessageW(
                        self.field(HISTORY),
                        LB_ADDSTRING,
                        0,
                        wide(&line).as_ptr() as isize,
                    );
                }
            }
            drop(store);
            if self.page == 6 {
                self.sync_sound_button();
            }
            self.update_tabs();
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    unsafe fn sync_sound_button(&mut self) {
        unsafe {
            let stop = self.field(SOUND_STOP);
            let playing = litetray::platform::sound::is_playing();
            if (GetWindowLongW(stop, GWL_STYLE) as u32 & WS_VISIBLE != 0) != playing {
                ShowWindow(stop, if playing { SW_SHOWNA } else { SW_HIDE });
                if playing {
                    SetTimer(self.hwnd, SOUND_POLL, 250, None);
                } else {
                    KillTimer(self.hwnd, SOUND_POLL);
                    if self.message == PREVIEW_MESSAGE {
                        self.message.clear();
                        set_text(self.field(MESSAGE), "");
                    }
                }
            }
        }
    }
    unsafe fn update_timer_labels(&self) {
        unsafe {
            if self.page != 9 {
                return;
            }
            let store = self.store.borrow();
            if self.tab == 1 {
                let selected = store
                    .data
                    .timers
                    .iter()
                    .find(|t| t.id == self.selected && t.phase == Phase::Countdown);
                ShowWindow(
                    self.field(TIMER_DELETE),
                    if selected.is_some() {
                        SW_SHOWNA
                    } else {
                        SW_HIDE
                    },
                );
                if let Some(timer) = selected.filter(|t| !t.finished) {
                    set_text(
                        self.field(TIMER_TOGGLE),
                        if timer.due.is_some() {
                            "暂停"
                        } else {
                            "继续"
                        },
                    );
                    ShowWindow(self.field(TIMER_TOGGLE), SW_SHOWNA);
                } else {
                    ShowWindow(self.field(TIMER_TOGGLE), SW_HIDE);
                }
                return;
            }
            if let Some(timer) = store
                .data
                .timers
                .iter()
                .find(|t| t.phase != Phase::Countdown)
            {
                self.focus_actions(true);
                let time = timer.display(Utc::now());
                set_text(
                    self.field(FOCUS_TIME),
                    time.strip_prefix("00:").unwrap_or(&time),
                );
                set_text(
                    self.field(FOCUS_PHASE),
                    &if i18n::english() {
                        format!("{} · {} complete", tr(timer.phase.label()), timer.rounds)
                    } else {
                        format!("{} · 已完成 {} 轮", timer.phase.label(), timer.rounds)
                    },
                );
                set_text(
                    self.field(FOCUS_TOGGLE),
                    if timer.due.is_some() {
                        "暂停"
                    } else if timer.remaining < store.data.focus.seconds(timer.phase) {
                        "继续"
                    } else if timer.phase == Phase::Focus {
                        "开始专注"
                    } else {
                        "开始休息"
                    },
                );
            } else {
                self.focus_actions(false);
                set_text(
                    self.field(FOCUS_TIME),
                    format!(
                        "{:02}:{:02}:00",
                        store.data.focus.work / 60,
                        store.data.focus.work % 60
                    )
                    .trim_start_matches("00:"),
                );
                set_text(self.field(FOCUS_PHASE), "准备专注");
                set_text(self.field(FOCUS_TOGGLE), "开始专注");
            }
        }
    }
    unsafe fn focus_actions(&self, active: bool) {
        unsafe {
            let reset = self.field(FOCUS_RESET);
            let visible = GetWindowLongW(reset, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            if active == visible {
                return;
            }
            ShowWindow(reset, if active { SW_SHOWNA } else { SW_HIDE });
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut client);
            let mut bounds: RECT = std::mem::zeroed();
            GetWindowRect(reset, &mut bounds);
            let mut point = POINT {
                x: bounds.left,
                y: bounds.top,
            };
            ScreenToClient(self.hwnd, &mut point);
            SetWindowPos(
                self.field(FOCUS_TOGGLE),
                null_mut(),
                (client.right - self.s(if active { 300 } else { 182 })) / 2,
                point.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    unsafe fn load_entry(&mut self, entry: &Entry) {
        unsafe {
            self.kind_index = Kind::ALL.iter().position(|k| *k == entry.kind).unwrap() + 1;
            let draft = Draft::from_entry(entry, self.page == 6);
            self.expanded = draft.expanded;
            for (id, value) in draft.text {
                set_text(self.field(id), &value);
            }
            for (id, index) in draft.choices {
                SendMessageW(self.field(id), CB_SETCURSEL, index, 0);
            }
            for (id, checked) in draft.checks {
                SendMessageW(self.field(id), BM_SETCHECK, usize::from(checked), 0);
            }
        }
    }
    fn read_entry(&self) -> Result<Entry, String> {
        let date = NaiveDate::parse_from_str(self.value(DATE).trim(), "%Y-%m-%d")
            .map_err(|_| "日期格式为 YYYY-MM-DD，例如 2026-11-06")?;
        let time = if self.value(TIME).trim().is_empty() {
            None
        } else {
            Some(
                NaiveTime::parse_from_str(self.value(TIME).trim(), "%H:%M")
                    .map_err(|_| "时间格式为 HH:MM，例如 08:30")?,
            )
        };
        let kind = self.kind();
        let entry = Entry {
            id: self.selected,
            kind,
            title: if kind == Kind::Alarm && self.value(TITLE).trim().is_empty() {
                tr("闹钟").into()
            } else {
                self.value(TITLE)
            },
            date,
            time,
            repeat: Repeat::ALL[self.choice(REPEAT).min(4)],
            remind_minutes: LEADS[(self.choice(REMIND) + usize::from(kind == Kind::Alarm)).min(7)],
            notes: self.value(NOTES),
            done: kind == Kind::Todo && self.checked(DONE),
            enabled: self.checked(ENABLED),
        };
        entry.validate()?;
        Ok(entry)
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            page: self.page,
            selected: self.selected,
            kind_index: self.kind_index,
            scope: self.scope,
            drafts: self.drafts.clone(),
            tab: self.tab,
            expanded: self.expanded,
            text: [
                TITLE,
                DATE,
                TIME,
                NOTES,
                TIMER_TITLE,
                TIMER_MINUTES,
                FOCUS_WORK,
                FOCUS_SHORT,
                FOCUS_LONG,
                FOCUS_ROUNDS,
                SOUND_PATH,
                SOUND_SECONDS,
            ]
            .into_iter()
            .filter(|id| !self.field(*id).is_null())
            .map(|id| (id, self.value(id)))
            .collect(),
            choices: [REPEAT, REMIND, SOUND_CHOICE]
                .into_iter()
                .filter(|id| !self.field(*id).is_null())
                .map(|id| (id, self.choice(id)))
                .collect(),
            checks: [DONE, ENABLED]
                .into_iter()
                .filter(|id| !self.field(*id).is_null())
                .map(|id| (id, self.checked(id)))
                .collect(),
        }
    }
    unsafe fn restore(&self, snapshot: &Snapshot) {
        unsafe {
            for (&id, value) in &snapshot.text {
                set_text(self.field(id), value);
            }
            for (&id, &index) in &snapshot.choices {
                SendMessageW(self.field(id), CB_SETCURSEL, index, 0);
            }
            for (&id, &checked) in &snapshot.checks {
                SendMessageW(
                    self.field(id),
                    BM_SETCHECK,
                    if checked { BST_CHECKED as usize } else { 0 },
                    0,
                );
            }
        }
    }
    unsafe fn command(&mut self, id: u16, notification: u16) -> Result<(), String> {
        unsafe {
            if (id == TIME && notification == EN_CHANGE as u16)
                || (id == ENABLED && notification == BN_CLICKED as u16)
                || (id == REMIND && notification == CBN_SELCHANGE as u16)
            {
                self.update_all_day_hint();
                return Ok(());
            }
            if id == REPEAT
                && self.page == 6
                && notification == CBN_SELCHANGE as u16
                && self.choice(REPEAT) == 0
            {
                self.expanded = true;
                self.update_editor();
                InvalidateRect(self.hwnd, null(), 0);
                return Ok(());
            }
            if id == SOUND_CHOICE && notification == CBN_SELCHANGE as u16 {
                self.update_sound_fields();
                return Ok(());
            }
            if id == LIST && notification == LBN_SELCHANGE as u16 {
                let index = SendMessageW(self.field(LIST), LB_GETCURSEL, 0, 0);
                self.selected = self.ids.get(index as usize).copied().unwrap_or(0);
                if self.page != 9 {
                    let entry = self
                        .store
                        .borrow()
                        .data
                        .entries
                        .iter()
                        .find(|e| e.id == self.selected)
                        .cloned();
                    if let Some(entry) = entry {
                        self.load_entry(&entry);
                    }
                }
                self.message.clear();
                set_text(self.field(MESSAGE), "");
                self.update_tabs();
                return Ok(());
            }
            if id == KIND && notification == CBN_SELCHANGE as u16 && self.selected == 0 {
                self.switch_kind(self.choice(KIND) + 1);
                return Ok(());
            }
            if notification != BN_CLICKED as u16 {
                return Ok(());
            }
            if (TIMER_TAB..TIMER_TAB + 4).contains(&id) && self.controls.contains_key(&id) {
                self.select_tab((id - TIMER_TAB) as usize);
                return Ok(());
            }
            if (PRESET..PRESET + MINUTES.len() as u16).contains(&id) {
                set_text(
                    self.field(TIMER_MINUTES),
                    &MINUTES[(id - PRESET) as usize].to_string(),
                );
                return Ok(());
            }
            match id {
                SOUND_BROWSE => {
                    if let Some(path) = choose_sound_file(self.root)? {
                        set_text(self.field(SOUND_PATH), &path.to_string_lossy());
                        SendMessageW(self.field(SOUND_CHOICE), CB_SETCURSEL, 11, 0);
                        self.update_sound_fields();
                    }
                }
                SOUND_PREVIEW => {
                    litetray::platform::sound::play(&self.read_sound()?, true)?;
                    self.sync_sound_button();
                    self.message = if litetray::platform::sound::is_playing() {
                        PREVIEW_MESSAGE
                    } else {
                        "静音"
                    }
                    .into();
                }
                SOUND_STOP => {
                    litetray::platform::sound::stop();
                    self.sync_sound_button();
                    self.message = "已停止响铃".into();
                }
                SOUND_SAVE => {
                    let settings = self.read_sound()?;
                    self.store.borrow_mut().change(|data| {
                        data.sound = settings;
                        Ok(())
                    })?;
                    self.message = "铃声已保存".into();
                }
                DETAILS => {
                    self.expanded = !self.expanded;
                    self.update_editor();
                    InvalidateRect(self.hwnd, null(), 0);
                    return Ok(());
                }
                NEW => {
                    self.new_entry();
                    self.message.clear();
                    SendMessageW(self.field(LIST), LB_SETCURSEL, usize::MAX, 0);
                    self.update_tabs();
                    SetFocus(self.field(if self.page == 6 { TIME } else { TITLE }));
                }
                ALL_DATES => {
                    self.scope = None;
                    self.message.clear();
                    self.populate();
                }
                COMMIT => {
                    let entry = self.read_entry()?;
                    let title = entry.title.trim().to_owned();
                    self.selected = self.store.borrow_mut().change(|data| data.put(entry))?;
                    set_text(self.field(TITLE), &title);
                    self.drafts.remove(&self.kind_index);
                    self.message = if self.page == 6 {
                        "闹钟已保存"
                    } else {
                        "事项已保存"
                    }
                    .into();
                    self.populate();
                }
                DELETE => {
                    if self.selected == 0 {
                        return Err("请先选择一条日程".into());
                    }
                    let selected = self.selected;
                    self.store.borrow_mut().change(|data| {
                        data.entries.retain(|e| e.id != selected);
                        Ok(())
                    })?;
                    self.new_entry();
                    self.message = if self.page == 6 {
                        "闹钟已删除"
                    } else {
                        "事项已删除"
                    }
                    .into();
                    self.populate();
                }
                FOCUS_TOGGLE => {
                    self.store.borrow_mut().change(|data| {
                        if let Some(id) = data
                            .timers
                            .iter()
                            .find(|t| t.phase != Phase::Countdown)
                            .map(|t| t.id)
                        {
                            data.toggle_timer(id, Utc::now())
                        } else {
                            data.start_timer(tr("番茄钟"), data.focus.work, true, Utc::now())
                                .map(|_| ())
                        }
                    })?;
                    self.update_timer_labels();
                }
                FOCUS_RESET => {
                    self.store.borrow_mut().change(|data| {
                        data.timers.retain(|t| t.phase == Phase::Countdown);
                        Ok(())
                    })?;
                    self.update_timer_labels();
                }
                FOCUS_ADJUST => {
                    self.expanded = !self.expanded;
                    self.update_tabs();
                    InvalidateRect(self.hwnd, null(), 0);
                }
                FOCUS_SAVE => {
                    let number = |id| {
                        self.value(id)
                            .trim()
                            .parse::<u32>()
                            .map_err(|_| "节奏设置请填写整数".to_string())
                    };
                    let settings = FocusSettings {
                        work: number(FOCUS_WORK)?,
                        short_break: number(FOCUS_SHORT)?,
                        long_break: number(FOCUS_LONG)?,
                        rounds: number(FOCUS_ROUNDS)?,
                    };
                    settings.validate()?;
                    self.store.borrow_mut().change(|data| {
                        data.focus = settings;
                        Ok(())
                    })?;
                    self.expanded = false;
                    SetFocus(self.field(FOCUS_ADJUST));
                    self.update_tabs();
                    InvalidateRect(self.hwnd, null(), 0);
                    self.message = "节奏已保存".into();
                    self.update_timer_labels();
                }
                TIMER_START => {
                    let title = self.value(TIMER_TITLE);
                    let title = if title.trim().is_empty() {
                        tr("计时器")
                    } else {
                        title.trim()
                    };
                    let minutes = self
                        .value(TIMER_MINUTES)
                        .trim()
                        .parse()
                        .map_err(|_| "分钟数请填写整数")?;
                    self.selected = self
                        .store
                        .borrow_mut()
                        .change(|data| data.start_timer(title, minutes, false, Utc::now()))?;
                    self.message.clear();
                    self.populate();
                }
                TIMER_TOGGLE => {
                    let id = self.selected;
                    self.store
                        .borrow_mut()
                        .change(|data| data.toggle_timer(id, Utc::now()))?;
                    self.populate();
                }
                TIMER_DELETE => {
                    if self.selected == 0 {
                        return Err("请先选择计时器".into());
                    }
                    let id = self.selected;
                    self.store.borrow_mut().change(|data| {
                        data.timers
                            .retain(|t| t.id != id || t.phase != Phase::Countdown);
                        Ok(())
                    })?;
                    self.selected = 0;
                    self.populate();
                }
                _ => return Ok(()),
            }
            if matches!(
                id,
                COMMIT
                    | DELETE
                    | FOCUS_TOGGLE
                    | FOCUS_RESET
                    | FOCUS_SAVE
                    | TIMER_START
                    | TIMER_TOGGLE
                    | TIMER_DELETE
                    | SOUND_SAVE
            ) {
                PostMessageW(self.root, CHANGED, 0, 0);
            }
            set_text(self.field(MESSAGE), &self.message);
            Ok(())
        }
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<View>;
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !raw.is_null() {
                drop(Box::from_raw(raw));
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        if raw.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        match msg {
            WM_LBUTTONDOWN => interface::drag_background(hwnd, l),
            WM_TIMER if w == SOUND_POLL => {
                if let Ok(mut view) = (*raw).try_borrow_mut() {
                    view.sync_sound_button();
                }
                0
            }
            WM_COMMAND => {
                if let Ok(mut view) = (*raw).try_borrow_mut()
                    && let Err(error) = view.command((w & 0xffff) as u16, (w >> 16) as u16)
                {
                    view.message = error;
                    set_text(view.field(MESSAGE), &view.message);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = if msg == WM_PRINTCLIENT {
                    w as HDC
                } else {
                    BeginPaint(hwnd, &mut ps)
                };
                if let Ok(view) = (*raw).try_borrow() {
                    let t = design::Theme::new(view.dark);
                    let mut r: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut r);
                    let buffer = design::PaintBuffer::for_window(dc, r, hwnd);
                    let dc = buffer.as_ref().map_or(dc, |buffer| buffer.dc);
                    page::paint_background(hwnd, dc, r, t);
                    page::paint_fields(hwnd, dc, t);
                }
                if msg != WM_PRINTCLIENT {
                    EndPaint(hwnd, &ps);
                }
                0
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                if let Ok(view) = (*raw).try_borrow() {
                    let t = design::Theme::new(view.dark);
                    SetTextColor(
                        w as HDC,
                        if !GetPropW(l as HWND, wide("LiteTray.Muted").as_ptr()).is_null() {
                            t.muted
                        } else {
                            t.text
                        },
                    );
                    SetBkColor(
                        w as HDC,
                        if msg == WM_CTLCOLOREDIT {
                            t.field
                        } else {
                            t.surface
                        },
                    );
                    return if msg == WM_CTLCOLOREDIT {
                        view.field_brush as isize
                    } else {
                        view.brush as isize
                    };
                }
                0
            }
            WM_DRAWITEM if l != 0 => {
                if let Ok(view) = (*raw).try_borrow() {
                    draw_item(&view, &*(l as *const DRAWITEMSTRUCT));
                }
                1
            }
            WM_MOUSEWHEEL => SendMessageW(GetParent(hwnd), msg, w, l),
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
/// The row switch updates only the persisted alarm, leaving editor drafts alone.
pub(super) unsafe fn toggle_alarm_at(list: HWND, index: usize, row: RECT, point: POINT) -> bool {
    unsafe {
        if GetDlgCtrlID(list) != LIST as i32 {
            return false;
        }
        let hwnd = GetParent(list);
        if GetDlgCtrlID(hwnd) != ID as i32 {
            return false;
        }
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return false;
        };
        let Ok(mut view) = cell.try_borrow_mut() else {
            return false;
        };
        if view.page != 6
            || point.x < row.right - view.s(55)
            || (point.y - (row.top + row.bottom) / 2).abs() > view.s(20)
        {
            return false;
        }
        let Some(&id) = view.ids.get(index) else {
            return false;
        };
        let result = view.store.borrow_mut().change(|data| {
            let alarm = data
                .entries
                .iter_mut()
                .find(|e| e.id == id && e.kind == Kind::Alarm)
                .ok_or("闹钟已删除")?;
            alarm.enabled = !alarm.enabled;
            Ok(alarm.enabled)
        });
        match result {
            Ok(enabled) => {
                if view.selected == id {
                    SendMessageW(view.field(ENABLED), BM_SETCHECK, usize::from(enabled), 0);
                }
                view.message.clear();
                InvalidateRect(list, &row, 0);
                PostMessageW(view.root, CHANGED, 0, 0);
            }
            Err(error) => view.message = error,
        }
        set_text(view.field(MESSAGE), &view.message);
        true
    }
}
unsafe fn draw_item(view: &View, item: &DRAWITEMSTRUCT) {
    unsafe {
        let (_buffer, buffered) = design::PaintBuffer::item(item);
        let item = &buffered;
        if item.CtlType == ODT_COMBOBOX {
            design::draw_combo(item, view.dark);
            return;
        }
        let t = design::Theme::new(view.dark);
        let selected = item.itemState & ODS_SELECTED != 0;
        let focused = item.itemState & ODS_FOCUS != 0;
        let inset = |r: RECT, x, y, h| {
            design::rect(
                r.left + view.s(x),
                r.top + view.s(y),
                r.right - r.left - view.s(2 * x),
                view.s(h),
            )
        };
        if item.CtlID == LIST as u32 {
            design::fill(
                item.hDC,
                item.rcItem,
                if selected { t.tint } else { t.surface },
            );
            if let Some(id) = view.ids.get(item.itemID as usize) {
                let data = &view.store.borrow().data;
                let mut bounds = item.rcItem;
                let mut large = false;
                let mut muted = false;
                let row = if view.page == 9 {
                    data.timers
                        .iter()
                        .find(|timer| timer.id == *id)
                        .map(|timer| {
                            large = true;
                            muted = timer.finished;
                            let status = tr(if timer.finished {
                                "已结束"
                            } else if timer.due.is_none() {
                                "已暂停"
                            } else {
                                "计时中"
                            });
                            (
                                timer.display(Utc::now()),
                                format!("{}  ·  {status}", timer.title),
                            )
                        })
                } else {
                    data.entries
                        .iter()
                        .find(|entry| entry.id == *id)
                        .map(|entry| {
                            muted = entry.done || !entry.enabled;
                            if view.page == 6 {
                                large = true;
                                let switch = RECT {
                                    right: bounds.right - view.s(10),
                                    ..bounds
                                };
                                widgets::draw_switch(
                                    item.hDC,
                                    switch,
                                    t,
                                    entry.enabled,
                                    false,
                                    view.dpi as i32,
                                );
                                bounds.right -= view.s(52);
                                let time = entry
                                    .time
                                    .map(|time| time.format("%H:%M").to_string())
                                    .unwrap_or_default();
                                let repeat = if entry.repeat == Repeat::Once {
                                    entry.date.to_string()
                                } else {
                                    tr(entry.repeat.label()).to_owned()
                                };
                                (time, format!("{}  ·  {repeat}", entry.title))
                            } else {
                                let today = Local::now().date_naive();
                                let date = view.scope.unwrap_or_else(|| {
                                    entry.next_date(today).unwrap_or(entry.date)
                                });
                                let day = match date.signed_duration_since(today).num_days() {
                                    0 => tr("今天").into(),
                                    1 => tr("明天").into(),
                                    _ => date
                                        .format(if i18n::english() {
                                            "%b %d"
                                        } else {
                                            "%m月%d日"
                                        })
                                        .to_string(),
                                };
                                let time = entry
                                    .time
                                    .map(|time| time.format(" %H:%M").to_string())
                                    .unwrap_or_default();
                                let status = if entry.done {
                                    tr("已完成")
                                } else if !entry.enabled {
                                    tr("已关闭")
                                } else {
                                    tr(entry.kind.label())
                                };
                                (entry.title.clone(), format!("{day}{time}  ·  {status}"))
                            }
                        })
                };
                if let Some((title, detail)) = row {
                    design::text(
                        item.hDC,
                        &title,
                        inset(bounds, 12, 5, 34),
                        if large { view.fonts[3] } else { view.fonts[0] },
                        if muted {
                            t.muted
                        } else if selected {
                            t.accent
                        } else {
                            t.text
                        },
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    design::text(
                        item.hDC,
                        &detail,
                        inset(bounds, 12, 39, 23),
                        view.fonts[1],
                        t.muted,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                }
            }
            if focused {
                DrawFocusRect(item.hDC, &item.rcItem);
            }
        } else {
            let id = item.CtlID as u16;
            let tab = (TIMER_TAB..TIMER_TAB + 4).contains(&id);
            let active_tab = tab && id - TIMER_TAB == view.tab as u16;
            let primary = matches!(id, COMMIT | FOCUS_TOGGLE | TIMER_START | SOUND_SAVE);
            let hover = !GetPropW(item.hwndItem, wide("LiteTray.Hover").as_ptr()).is_null();
            let disabled = item.itemState & ODS_DISABLED != 0;
            let color = if disabled {
                t.field
            } else if primary {
                t.accent
            } else if active_tab
                || hover
                || selected
                || tab && focused && item.itemState & ODS_NOFOCUSRECT == 0
            {
                t.tint
            } else if tab || id == DELETE {
                t.surface
            } else {
                t.field
            };
            design::fill(item.hDC, item.rcItem, t.surface);
            let focus_ring = focused && item.itemState & ODS_NOFOCUSRECT == 0;
            let border = if focus_ring || t.high_contrast && active_tab {
                t.accent
            } else if tab || id == DELETE || primary {
                color
            } else {
                t.border
            };
            design::rounded(item.hDC, item.rcItem, color, border, view.s(12));
            if id == NEW {
                icons::draw(
                    item.hDC,
                    icons::Icon::Plus,
                    design::rect(
                        item.rcItem.left + view.s(8),
                        item.rcItem.top + view.s(8),
                        view.s(18),
                        view.s(18),
                    ),
                    t.accent,
                    color,
                );
                return;
            }
            design::text(
                item.hDC,
                &window_text(item.hwndItem),
                item.rcItem,
                view.fonts[0],
                if disabled {
                    t.muted
                } else if primary {
                    t.on_accent
                } else if active_tab {
                    t.accent
                } else if (tab || id == DELETE) && !hover {
                    t.muted
                } else {
                    t.text
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }
}

unsafe fn choose_sound_file(owner: HWND) -> Result<Option<std::path::PathBuf>, String> {
    unsafe {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::UI::Controls::Dialogs::*;
        let mut path = vec![0u16; 32768];
        let filter = wide(tr("WAV 音乐 (*.wav)\0*.wav\0"));
        let title = wide(tr("选择提醒音乐"));
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrTitle = title.as_ptr();
        dialog.lpstrFile = path.as_mut_ptr();
        dialog.nMaxFile = path.len() as u32;
        dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetOpenFileNameW(&mut dialog) == 0 {
            let error = CommDlgExtendedError();
            return if error == 0 {
                Ok(None)
            } else {
                Err(format!("文件选择失败：0x{error:08X}"))
            };
        }
        let length = path.iter().position(|c| *c == 0).ok_or("文件路径过长")?;
        Ok(Some(std::ffi::OsString::from_wide(&path[..length]).into()))
    }
}

#[cfg(test)]
#[test]
fn cloud_sync_refreshes_clean_selections_and_keeps_unsaved_editor_text() {
    visual_checks::on_isolated_desktop(|| unsafe {
        let profile = proxy_checks::Profile::new();
        let mut app =
            visual_checks::app_for_check(false, 96, &profile.directory.join("agenda.json"));
        app.page = 8;
        app.render();
        let editor = app.field(ID);
        let original = app.organizer.borrow().data.clone();
        let mut next = original.clone();
        let item = next
            .entries
            .iter_mut()
            .find(|e| e.kind == Kind::Todo)
            .unwrap();
        let id = item.id;
        item.title = "Remote edit".into();
        open_entry(editor, id);
        let mut clean = snapshot(editor).unwrap();
        let mut dirty = clean.clone();
        dirty.text.insert(TITLE, "Draft".into());
        assert!(dirty.reconcile(&original, &next).is_err());
        assert_eq!(dirty.text[&TITLE], "Draft");
        clean.reconcile(&original, &next).unwrap();
        app.organizer.borrow_mut().data = next.clone();
        apply_snapshot(editor, &clean);
        assert_eq!(snapshot(editor).unwrap().text[&TITLE], "Remote edit");
        let mut removed = next.clone();
        removed.entries.retain(|e| e.id != id);
        clean.reconcile(&next, &removed).unwrap();
        assert_eq!(clean.selected, 0);
        assert_eq!(clean.text[&TITLE], "");
        app.page = 9;
        app.render();
        let mut focus = snapshot(app.field(ID)).unwrap();
        removed.focus.work = 42;
        focus.text.insert(FOCUS_SHORT, "12".into());
        focus.reconcile(&next, &removed).unwrap();
        assert_eq!(focus.text[&FOCUS_WORK], "42");
        assert_eq!(focus.text[&FOCUS_SHORT], "12");
        DestroyWindow(app.hwnd);
        app.release_resources();
    });
}
