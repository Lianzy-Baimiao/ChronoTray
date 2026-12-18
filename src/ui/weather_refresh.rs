//! Transient feedback shared by the flyouts, only for user-initiated refreshes.
use super::*;

pub(super) const TIMER: usize = 76;
pub(super) const CLICK_RETRY: usize = 77;
pub(super) const RESULT_RETRY: usize = 78;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Feedback {
    Idle,
    Refreshing { animate: bool },
    Finished(Outcome, Instant),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Updated,
    Backup,
    Cached,
    Failed,
}

impl Feedback {
    pub(super) fn is_refreshing(self) -> bool {
        matches!(self, Self::Refreshing { .. })
    }

    pub(super) fn label(self) -> &'static str {
        tr(match self {
            Self::Idle => "刷新天气",
            Self::Refreshing { .. } => "刷新中…",
            Self::Finished(Outcome::Updated, _) => "已刷新",
            Self::Finished(Outcome::Backup, _) => "已刷新 · 备用来源",
            Self::Finished(Outcome::Cached, _) => "刷新失败 · 显示缓存",
            Self::Finished(Outcome::Failed, _) => "刷新失败 · 请重试",
        })
    }

    pub(super) fn appearance(self, theme: design::Theme) -> (icons::Icon, u32) {
        use icons::Icon;
        match self {
            Self::Idle => (Icon::Refresh, theme.text),
            Self::Refreshing { animate: false } => (Icon::Refresh, theme.accent),
            Self::Refreshing { animate: true } => {
                let angle = (taskbar_now() % 960) as f32 * std::f32::consts::TAU / 960.;
                (Icon::Refreshing(angle), theme.accent)
            }
            Self::Finished(Outcome::Updated | Outcome::Backup, _) => {
                (Icon::Check, theme.secondary())
            }
            Self::Finished(Outcome::Cached | Outcome::Failed, _) => (Icon::Alert, theme.warm()),
        }
    }
}

impl App {
    pub(super) unsafe fn refresh_weather(&mut self) {
        unsafe {
            if !self.saved.weather.enabled || self.weather_feedback.is_refreshing() {
                return;
            }
            KillTimer(self.hwnd, TIMER);
            let mut animation = 1i32;
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&raw mut animation).cast(),
                0,
            );
            self.weather_feedback = Feedback::Refreshing {
                animate: animation != 0,
            };
            if animation != 0 {
                SetTimer(self.hwnd, TIMER, 40, None);
            }
            // A click during a scheduled fetch observes that same request.
            self.start_weather(true);
            self.show_weather_feedback();
        }
    }

    pub(super) unsafe fn finish_weather_feedback(
        &mut self,
        result: Option<&weather::WeatherResult>,
    ) {
        if !self.weather_feedback.is_refreshing() {
            return;
        }
        let outcome = match result {
            Some(r) if r.weather.is_none() => Outcome::Failed,
            Some(r) if r.cached => Outcome::Cached,
            Some(r) if r.fallback => Outcome::Backup,
            Some(_) => Outcome::Updated,
            None => Outcome::Failed,
        };
        let duration = match outcome {
            Outcome::Updated | Outcome::Backup => 2200,
            Outcome::Cached | Outcome::Failed => 3500,
        };
        self.weather_feedback =
            Feedback::Finished(outcome, Instant::now() + Duration::from_millis(duration));
        unsafe { SetTimer(self.hwnd, TIMER, duration as u32, None) };
    }

    pub(super) unsafe fn clear_weather_feedback(&mut self) {
        if self.weather_feedback != Feedback::Idle {
            unsafe { KillTimer(self.hwnd, TIMER) };
            self.weather_feedback = Feedback::Idle;
            unsafe { self.show_weather_feedback() };
        }
    }

    unsafe fn show_weather_feedback(&self) {
        unsafe {
            for &panel in &self.panel_cache {
                self.update_panel(GetDlgItem(panel, dashboard::ID as i32));
                panel::present(panel);
            }
        }
    }

    pub(super) unsafe fn tick_weather_feedback(&mut self) {
        unsafe {
            match self.weather_feedback {
                Feedback::Refreshing { animate: true } => {
                    for &panel in &self.panel_cache {
                        let view = GetDlgItem(panel, dashboard::ID as i32);
                        let button = GetDlgItem(view, REFRESH as i32);
                        if IsWindowVisible(button) != 0 {
                            InvalidateRect(button, null(), 0);
                        }
                    }
                }
                Feedback::Finished(_, until) => {
                    // WM_TIMER can arrive a few milliseconds early, or a frame
                    // queued before completion may still be in the message loop.
                    let remaining = until.saturating_duration_since(Instant::now());
                    if remaining <= Duration::from_millis(16) {
                        self.clear_weather_feedback();
                    } else {
                        SetTimer(self.hwnd, TIMER, remaining.as_millis() as u32, None);
                    }
                }
                _ => {}
            }
        }
    }
}
