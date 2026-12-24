use super::*;
use chronotray::{
    config::{TimeSyncConfig, TimeSyncInterval, TimeSyncSource},
    platform::time_sync::{self as platform_sync, ManualSyncOutcome, TaskStatus},
    time_sync::{self, SyncMeasurement, SyncRecord, SyncState, SyncTrigger},
};

pub(super) const PAGE: usize = 15;
pub(super) const SOURCE: u16 = 700;
pub(super) const CUSTOM_SERVER: u16 = 701;
pub(super) const TEST: u16 = 702;
pub(super) const SYNC: u16 = 703;
pub(super) const AUTOMATIC: u16 = 704;
pub(super) const INTERVAL: u16 = 705;
const SOURCE_HINT: u16 = 706;
const CUSTOM_LABEL: u16 = 707;
const INTERVAL_LABEL: u16 = 708;
const AUTO_HINT: u16 = 709;
const STATUS_TEXT: u16 = 710;
const TASK_TEXT: u16 = 711;

#[derive(Default)]
pub(super) struct State {
    busy: bool,
    message: String,
    last_state: Option<SyncState>,
    task_status: Option<TaskStatus>,
}

impl State {
    pub(super) fn discard(&mut self) {
        if !self.busy {
            self.message.clear();
        }
    }

    pub(super) fn invalidate_cached_status(&mut self) {
        self.last_state = None;
        self.task_status = None;
    }
}

enum Completed {
    Test(SyncMeasurement),
    Sync(ManualSyncOutcome),
}

pub(super) struct Response {
    result: Result<Completed, String>,
    disk_state: SyncState,
    task_status: TaskStatus,
}

fn format_record(record: &SyncRecord) -> String {
    let local_time = record
        .synced_at_utc
        .with_timezone(&Local)
        .format("%Y/%m/%d %H:%M:%S");
    let offset = time_sync::format_offset(record.offset_ms);
    if i18n::english() {
        let mode = match record.trigger {
            SyncTrigger::Manual => "Manual",
            SyncTrigger::Scheduled => "Scheduled",
        };
        format!(
            "Last sync ({mode}): {local_time} · {} · offset {offset} · RTT {} ms",
            record.server, record.rtt_ms
        )
    } else {
        let mode = match record.trigger {
            SyncTrigger::Manual => "手动",
            SyncTrigger::Scheduled => "自动",
        };
        format!(
            "上次同步（{mode}）：{local_time} · {} · 偏差 {offset} · 延迟 {} ms",
            record.server, record.rtt_ms
        )
    }
}

fn format_measurement(measurement: &SyncMeasurement, cancelled_uac: bool) -> String {
    let offset = time_sync::format_offset(measurement.offset_ms);
    if i18n::english() {
        if cancelled_uac {
            format!(
                "Administrator prompt cancelled; system clock unchanged. {} · offset {offset} · RTT {} ms",
                measurement.server, measurement.rtt_ms
            )
        } else {
            format!(
                "Reachable: {} ({}) · Stratum {} · offset {offset} · RTT {} ms",
                measurement.server, measurement.resolved_ip, measurement.stratum, measurement.rtt_ms
            )
        }
    } else if cancelled_uac {
        format!(
            "已取消管理员授权，系统时间未修改 · {} · 当前偏差 {offset} · 延迟 {} ms",
            measurement.server, measurement.rtt_ms
        )
    } else {
        format!(
            "节点可用：{}（{}）· Stratum {} · 当前偏差 {offset} · 延迟 {} ms",
            measurement.server, measurement.resolved_ip, measurement.stratum, measurement.rtt_ms
        )
    }
}

fn format_task_line(saved: &TimeSyncConfig, status: &TaskStatus) -> String {
    let interval = tr(saved.interval.label());
    if i18n::english() {
        match (saved.automatic, status) {
            (
                true,
                TaskStatus::Registered {
                    enabled: true,
                    matches_exe: true,
                    ..
                },
            ) => format!("Background task: Active ({interval})"),
            (true, TaskStatus::Registered { matches_exe: false, .. }) => {
                "Background task: Points to another build — save again to update.".into()
            }
            (true, TaskStatus::Registered { enabled: false, .. }) => {
                "Background task: Disabled in Windows Task Scheduler — save again to re-enable."
                    .into()
            }
            (true, TaskStatus::NotRegistered) => {
                "Background task: Not registered yet — click Save settings to authorize.".into()
            }
            (true, TaskStatus::Unavailable) => {
                "Background task: Status unavailable (Task Scheduler unreachable).".into()
            }
            (false, _) => "Background task: Off (manual sync only).".into(),
        }
    } else {
        match (saved.automatic, status) {
            (
                true,
                TaskStatus::Registered {
                    enabled: true,
                    matches_exe: true,
                    ..
                },
            ) => format!("后台自动对时任务：已就绪（{interval}）"),
            (true, TaskStatus::Registered { matches_exe: false, .. }) => {
                "后台自动对时任务：指向旧版本路径，点击“保存设置”可更新。".into()
            }
            (true, TaskStatus::Registered { enabled: false, .. }) => {
                "后台自动对时任务：在系统任务计划程序中被禁用，点击“保存设置”可重新启用。".into()
            }
            (true, TaskStatus::NotRegistered) => {
                "后台自动对时任务：尚未注册，点击“保存设置”并授权后生效。".into()
            }
            (true, TaskStatus::Unavailable) => {
                "后台自动对时任务：无法读取计划任务状态。".into()
            }
            (false, _) => "后台自动对时任务：未启用（仅手动同步）。".into(),
        }
    }
}

impl App {
    pub(super) unsafe fn time_sync_settings(&mut self, c: &Config, width: i32) {
        unsafe {
            let (x, w) = settings::content_column(width, 720);
            let sources: Vec<&str> = TimeSyncSource::ALL
                .iter()
                .map(|item| item.label())
                .collect();
            let intervals: Vec<&str> = TimeSyncInterval::ALL
                .iter()
                .map(|item| item.label())
                .collect();

            self.section("对时节点", x, 100, w - 292);
            self.combo(&sources, c.time_sync.source.index(), SOURCE, x + w - 280, 94, 280);
            self.control(
                "STATIC",
                c.time_sync.source.description(),
                SOURCE_HINT,
                SS_LEFT as u32,
                x,
                136,
                w,
                40,
            );
            self.control(
                "STATIC",
                "自定义服务器",
                CUSTOM_LABEL,
                SS_LEFT as u32,
                x,
                186,
                w,
                22,
            );
            self.control(
                "EDIT",
                &c.time_sync.custom_server,
                CUSTOM_SERVER,
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                x,
                212,
                w,
                30,
            );
            SendMessageW(
                self.field(CUSTOM_SERVER),
                EM_SETCUEBANNER,
                0,
                wide(tr("例如 ntp.tencent.com 或 ntp.aliyun.com:123")).as_ptr() as isize,
            );
            self.button("检测节点", TEST, x, 258, 148);
            self.button("立即同步", SYNC, x + 160, 258, 176);

            self.divider(x, 308, w);
            self.section("自动同步", x, 324, w);
            self.check(
                "自动同步系统时间",
                c.time_sync.automatic,
                AUTOMATIC,
                x,
                358,
                w,
            );
            self.control(
                "STATIC",
                "同步频率",
                INTERVAL_LABEL,
                SS_LEFT as u32,
                x,
                404,
                w - 224,
                24,
            );
            self.combo(
                &intervals,
                c.time_sync.interval.index(),
                INTERVAL,
                x + w - 210,
                398,
                210,
            );
            self.control(
                "STATIC",
                "开启后将通过 Windows 计划任务在后台静默校准系统时间，仅首次开启或修改频率时需要管理员授权。",
                AUTO_HINT,
                SS_LEFT as u32,
                x,
                440,
                w,
                44,
            );

            self.divider(x, 496, w);
            self.section("同步状态", x, 512, w);
            self.control("STATIC", "", STATUS_TEXT, SS_LEFT as u32, x, 546, w, 46);
            self.control("STATIC", "", TASK_TEXT, SS_LEFT as u32, x, 598, w, 38);

            // Refresh on-disk state and scheduled task status whenever the page is opened.
            self.time_sync.last_state = Some(time_sync::load_state(&time_sync::state_path()));
            #[cfg(not(test))]
            {
                self.time_sync.task_status = Some(platform_sync::query_task_status());
            }
            #[cfg(test)]
            {
                if self.time_sync.task_status.is_none() {
                    self.time_sync.task_status = Some(TaskStatus::NotRegistered);
                }
            }
            self.refresh_time_sync();
        }
    }

    pub(super) fn collect_time_sync(&self) -> TimeSyncConfig {
        let source = TimeSyncSource::from_index(self.selected(SOURCE));
        let interval = TimeSyncInterval::from_index(self.selected(INTERVAL));
        TimeSyncConfig {
            source,
            custom_server: self.text(CUSTOM_SERVER).trim().into(),
            automatic: self.checked(AUTOMATIC),
            interval,
        }
    }

    pub(super) unsafe fn refresh_time_sync(&self) {
        unsafe {
            if self.page != PAGE || self.page_host.is_null() {
                return;
            }
            let draft = &self.draft.time_sync;
            let custom = draft.source == TimeSyncSource::Custom;
            let busy = self.time_sync.busy;

            set_text(self.field(SOURCE_HINT), draft.source.description());
            set_text(
                self.field(SYNC),
                if self.draft_matches_saved() {
                    "立即同步"
                } else {
                    "保存并同步"
                },
            );

            for (id, enabled) in [
                (SOURCE, !busy),
                (CUSTOM_SERVER, !busy && custom),
                (TEST, !busy),
                (SYNC, !busy),
                (AUTOMATIC, !busy),
                (INTERVAL, !busy && draft.automatic),
            ] {
                let field = self.field(id);
                if !field.is_null() {
                    EnableWindow(field, i32::from(enabled));
                }
            }

            let status_line = if !self.time_sync.message.is_empty() {
                self.time_sync.message.clone()
            } else if let Some(state) = &self.time_sync.last_state {
                if let Some(record) = &state.last_success {
                    format_record(record)
                } else if let Some(error) = &state.last_error {
                    if i18n::english() {
                        format!("Last sync failed: {error}")
                    } else {
                        format!("上次同步失败：{error}")
                    }
                } else {
                    tr("尚未同步，可先点击“检测节点”或“立即同步”。").into()
                }
            } else {
                tr("尚未同步，可先点击“检测节点”或“立即同步”。").into()
            };
            set_text(self.field(STATUS_TEXT), &status_line);

            let task_line = if let Some(status) = &self.time_sync.task_status {
                format_task_line(&self.saved.time_sync, status)
            } else {
                String::new()
            };
            set_text(self.field(TASK_TEXT), &task_line);
        }
    }

    pub(super) unsafe fn time_sync_input(&mut self, id: u16) {
        unsafe {
            if self.time_sync.busy {
                return;
            }
            let collected = self.collect_time_sync();
            let invalid = time_sync::validate_config(&collected).is_err();
            self.draft.time_sync = collected;
            if matches!(id, SOURCE | CUSTOM_SERVER) {
                self.time_sync.message.clear();
            }
            self.sync_draft_actions(invalid);
            self.refresh_time_sync();
        }
    }

    pub(super) unsafe fn time_sync_command(&mut self, id: u16) {
        unsafe {
            if self.time_sync.busy {
                return;
            }
            match id {
                TEST => {
                    if let Err(error) = self.start_time_sync(true) {
                        self.time_sync.message = error;
                        self.refresh_time_sync();
                    }
                }
                SYNC => {
                    if let Err(error) = self.start_time_sync(false) {
                        self.time_sync.message = error;
                        self.refresh_time_sync();
                    }
                }
                AUTOMATIC => self.time_sync_input(id),
                _ => {}
            }
        }
    }

    unsafe fn start_time_sync(&mut self, test_only: bool) -> Result<(), String> {
        self.collect_page()?;
        time_sync::validate_config(&self.draft.time_sync)?;
        if !test_only && !self.draft_matches_saved() {
            unsafe { self.save()? };
        }
        let target = self.draft.time_sync.clone();
        self.time_sync.busy = true;
        self.time_sync.message = tr(if test_only {
            "正在检测对时节点…"
        } else {
            "正在同步系统时间…"
        })
        .into();
        unsafe { self.refresh_time_sync() };

        let sender = self.tx.clone();
        let window = self.hwnd as isize;
        thread::spawn(move || {
            let result = if test_only {
                time_sync::query_config(&target).map(Completed::Test)
            } else {
                platform_sync::sync_manual(&target).map(Completed::Sync)
            };
            let disk_state = time_sync::load_state(&time_sync::state_path());
            let task_status = platform_sync::query_task_status();
            let _ = sender.send(Event::TimeSync(Box::new(Response {
                result,
                disk_state,
                task_status,
            })));
            unsafe { PostMessageW(window as HWND, WM_RESULT, 0, 0) };
        });
        Ok(())
    }

    pub(super) unsafe fn receive_time_sync(&mut self, response: Response) {
        unsafe {
            self.time_sync.busy = false;
            self.time_sync.last_state = Some(response.disk_state);
            self.time_sync.task_status = Some(response.task_status);
            match response.result {
                Ok(Completed::Test(measurement)) => {
                    self.time_sync.message = format_measurement(&measurement, false);
                }
                Ok(Completed::Sync(ManualSyncOutcome::Synced(record))) => {
                    self.time_sync.message = format_record(&record);
                    self.set_status(if i18n::english() {
                        format!(
                            "System time synced ({}, offset {})",
                            record.server,
                            time_sync::format_offset(record.offset_ms)
                        )
                    } else {
                        format!(
                            "系统时间已同步（{}，偏差 {}）",
                            record.server,
                            time_sync::format_offset(record.offset_ms)
                        )
                    });
                    self.update_views();
                    self.sync_desktop_clocks();
                    self.schedule_tick();
                }
                Ok(Completed::Sync(ManualSyncOutcome::Cancelled { measurement })) => {
                    self.time_sync.message = format_measurement(&measurement, true);
                }
                Err(error) => {
                    self.time_sync.message = if i18n::english() {
                        format!("Time sync failed: {error}")
                    } else {
                        format!("对时失败：{error}")
                    };
                }
            }
            self.refresh_time_sync();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_sync_page_toggles_custom_server_and_interval_controls() {
        visual_checks::on_isolated_desktop(|| unsafe {
            let mut app = visual_checks::app_for_check(
                false,
                96,
                &std::env::temp_dir().join("litetray-time-sync-ui-test.json"),
            );
            app.command(NAV + PAGE as u16);
            assert_eq!(app.page, PAGE);
            // Default is AutoChina and automatic=false: custom server and interval disabled.
            assert_eq!(IsWindowEnabled(app.field(CUSTOM_SERVER)), 0);
            assert_eq!(IsWindowEnabled(app.field(INTERVAL)), 0);

            // Switch to Custom server.
            SendMessageW(
                app.field(SOURCE),
                CB_SETCURSEL,
                TimeSyncSource::Custom.index(),
                0,
            );
            app.settings_input(SOURCE, CBN_SELCHANGE);
            assert_ne!(IsWindowEnabled(app.field(CUSTOM_SERVER)), 0);
            assert_eq!(app.draft.time_sync.source, TimeSyncSource::Custom);

            // Enable automatic sync -> interval selector becomes enabled.
            SendMessageW(app.field(AUTOMATIC), BM_SETCHECK, BST_CHECKED as usize, 0);
            app.command(AUTOMATIC);
            assert_ne!(IsWindowEnabled(app.field(INTERVAL)), 0);
            assert!(app.draft.time_sync.automatic);

            // Pick Every30Minutes.
            SendMessageW(
                app.field(INTERVAL),
                CB_SETCURSEL,
                TimeSyncInterval::Every30Minutes.index(),
                0,
            );
            app.settings_input(INTERVAL, CBN_SELCHANGE);
            assert_eq!(
                app.draft.time_sync.interval,
                TimeSyncInterval::Every30Minutes
            );

            DestroyWindow(app.hwnd);
            app.release_resources();
        });
    }
}
