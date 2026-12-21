//! The Windows 10 taskbar exposes a separate Win32 clock. Leave its layout
//! and lifetime entirely to Explorer and follow only its visible rectangle.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Slot {
    bar: HWND,
    clock: HWND,
    pid: u32,
}

fn child(parent: HWND, class: &str) -> HWND {
    if parent.is_null() {
        return null_mut();
    }
    unsafe { FindWindowExW(parent, null_mut(), wide(class).as_ptr(), null()) }
}

fn process(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

impl Slot {
    pub(super) fn find(taskbar: &diagnostics::Taskbar) -> Option<Self> {
        let bar = taskbar.hwnd as HWND;
        let pid = taskbar.process_id;
        if pid == 0 || pid != process(unsafe { GetShellWindow() }) {
            return None;
        }
        let clock = match taskbar.class.as_str() {
            "Shell_TrayWnd" => child(child(bar, "TrayNotifyWnd"), "TrayClockWClass"),
            "Shell_SecondaryTrayWnd" => child(bar, "ClockButton"),
            _ => return None,
        };
        let slot = Self { bar, clock, pid };
        slot.live().then_some(slot)
    }

    fn live(self) -> bool {
        !self.clock.is_null()
            && process(self.clock) == self.pid
            && unsafe {
                GetAncestor(self.clock, GA_ROOT) == self.bar && IsWindowVisible(self.clock) != 0
            }
    }

    fn bounds(self, screen: [i32; 4]) -> Option<popup::Rect> {
        if !self.live() {
            return None;
        }
        let clock = window_bounds(self.clock)?;
        let bar = window_bounds(self.bar)?;
        fits(clock, bar, screen).then_some(clock)
    }

    pub(super) fn follow(self, hwnd: HWND, screen: [i32; 4]) {
        let Some(rect) = self.bounds(screen) else {
            hide(hwnd);
            return;
        };
        unsafe {
            if fullscreen_covers(GetForegroundWindow(), screen) {
                hide(hwnd);
                return;
            }
            let center = POINT {
                x: rect.left + (rect.right - rect.left) / 2,
                y: rect.top + (rect.bottom - rect.top) / 2,
            };
            // Explorer raises its own topmost window after Win+D and Start.
            // Never raise over an unrelated flyout, menu or fullscreen app.
            let moved = window_bounds(hwnd) != Some(rect);
            let top = WindowFromPoint(center);
            if !moved && IsWindowVisible(hwnd) != 0 && top != self.clock {
                return;
            }
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            ) == 0
            {
                hide(hwnd);
            } else if moved {
                // A resize can switch between one and two lines even when
                // the formatted text hasn't changed since the previous tick.
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }

    pub(super) fn forward(self, hwnd: HWND, screen: [i32; 4], msg: u32, w: WPARAM, l: LPARAM) {
        if let Some(rect) = self.bounds(screen)
            && window_bounds(hwnd) == Some(rect)
        {
            // The two client origins coincide. Preserve the original button,
            // coordinates and modifiers for the shell's calendar/context menu.
            unsafe { PostMessageW(self.clock, msg, w, l) };
        }
    }
}

fn hide(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn fits(clock: popup::Rect, bar: popup::Rect, [left, top, right, bottom]: [i32; 4]) -> bool {
    clock.validate().is_ok()
        && bar.validate().is_ok()
        && clock.left >= left.max(bar.left)
        && clock.right <= right.min(bar.right)
        && clock.top >= top.max(bar.top)
        && clock.bottom <= bottom.min(bar.bottom)
}

pub(in crate::ui) fn adapt_frame(
    frame: &mut Frame,
    config: &config::ClockConfig,
    now: chrono::DateTime<Local>,
) {
    let defaults = config::ClockConfig::default();
    // The shipped Windows 11 template puts the time after a long date. A
    // classic clock is typically just 73 px wide. Keep the full text on hover.
    if config.top_line == defaults.top_line && config.bottom_line == defaults.bottom_line {
        if frame.text.tooltip.is_none() {
            frame.text.tooltip = Some(
                format!("{}\r\n{}", frame.text.top, frame.text.bottom)
                    .trim_end()
                    .to_owned(),
            );
        }
        frame.text.top = clock::format("%time%", config, now, "");
        frame.text.bottom = clock::format("%date%", config, now, "");
    }
}

// The small-icons clock can be only 45 px wide. Retain the complete report
// in the tooltip and shorten an ordinary seconds clock before shrinking text.
pub(super) fn display_text(line: &str, narrow: bool) -> &str {
    if narrow
        && line.len() == 8
        && line.bytes().enumerate().all(|(i, b)| {
            if i == 2 || i == 5 {
                b == b':'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        &line[..5]
    } else {
        line
    }
}

pub(super) fn row_heights(
    mut heights: [i32; 2],
    height: i32,
    dpi: u32,
    force_two: bool,
) -> [i32; 2] {
    if !force_two && height < pixels(34, dpi) && heights[0] > 0 {
        heights[1] = 0;
    }
    let total = heights.iter().sum::<i32>();
    if total > height && total > 0 {
        heights[0] = heights[0] * height / total;
        heights[1] = height - heights[0];
    }
    heights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_buttons_keep_time_readable_and_respect_forced_lines() {
        assert_eq!(display_text("12:34:56", true), "12:34");
        assert_eq!(display_text("12:34:56", false), "12:34:56");
        assert_eq!(display_text("日历12", true), "日历12");
        assert_eq!(row_heights([20, 16], 30, 96, false), [20, 0]);
        assert_eq!(row_heights([0, 16], 30, 96, false), [0, 16]);
        assert_eq!(row_heights([20, 16], 30, 96, true), [16, 14]);
        assert_eq!(row_heights([30, 24], 45, 144, false), [30, 0]);
        assert_eq!(row_heights([30, 24], 60, 144, false), [30, 24]);
    }

    #[test]
    fn slot_must_be_wholly_inside_its_bar_and_display() {
        let bar = popup::Rect {
            left: -1920,
            top: -40,
            right: 0,
            bottom: 0,
        };
        let screen = [-1920, -1080, 0, 0];
        let clock = popup::Rect {
            left: -123,
            right: -50,
            ..bar
        };
        assert!(fits(clock, bar, screen));
        assert!(!fits(popup::Rect { top: -41, ..clock }, bar, screen));
        assert!(!fits(
            popup::Rect {
                right: -123,
                ..clock
            },
            bar,
            screen
        ));
        let hidden = popup::Rect {
            top: -2,
            bottom: 38,
            ..bar
        };
        assert!(!fits(
            popup::Rect {
                left: -123,
                right: -50,
                ..hidden
            },
            hidden,
            screen
        ));
        let vertical = popup::Rect {
            left: -1920,
            top: -1080,
            right: -1824,
            bottom: 0,
        };
        assert!(fits(
            popup::Rect {
                top: -120,
                bottom: -60,
                ..vertical
            },
            vertical,
            screen
        ));
    }

    #[test]
    fn compact_defaults_preserve_weather_and_leave_custom_templates_intact() {
        let mut config = config::ClockConfig::default();
        let now = Local::now();
        let mut frame = clock::frame(&config, "18 C", now);
        adapt_frame(&mut frame, &config, now);
        assert_eq!(frame.text.top, clock::format("%time%", &config, now, ""));
        assert_eq!(frame.text.bottom, clock::format("%date%", &config, now, ""));
        assert!(frame.text.tooltip.unwrap().contains("18 C"));
        config.top_line = "%time%".into();
        config.tooltip_line = "%weekday%".into();
        let original = clock::frame(&config, "18 C", now);
        let mut custom = original.clone();
        adapt_frame(&mut custom, &config, now);
        assert_eq!(custom, original);
    }
}
