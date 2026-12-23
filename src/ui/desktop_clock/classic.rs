//! The Windows 10 taskbar exposes a separate Win32 clock. We follow its visible
//! rectangle, reserve our preferred width inside Explorer via a reversible
//! `ClockButton::CalculateMinimumSize` detour, and sample the live taskbar
//! background so our clock blends cleanly with light, dark, accent-colored and
//! translucent taskbars.
use super::*;
use litetray_adapter_protocol::classic::{MAX_CLOCK_WIDTH, MIN_CLOCK_WIDTH, Target};

#[derive(Clone, Copy)]
pub(super) struct Slot {
    bar: HWND,
    clock: HWND,
    pid: u32,
    secondary: bool,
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
        let (clock, secondary) = match taskbar.class.as_str() {
            "Shell_TrayWnd" => (child(child(bar, "TrayNotifyWnd"), "TrayClockWClass"), false),
            "Shell_SecondaryTrayWnd" => {
                // Native Windows 10 / ExplorerPatcher use a direct ClockButton child;
                // StartAllBack hosts a secondary TrayNotifyWnd -> TrayClockWClass.
                let direct = child(bar, "ClockButton");
                let clock = if !direct.is_null() {
                    direct
                } else {
                    child(child(bar, "TrayNotifyWnd"), "TrayClockWClass")
                };
                (clock, true)
            }
            _ => return None,
        };
        let slot = Self {
            bar,
            clock,
            pid,
            secondary,
        };
        slot.live().then_some(slot)
    }

    /// True when this clock lives inside a `TrayNotifyWnd` container (all primary
    /// taskbars, plus secondary taskbars on shell replacements such as StartAllBack).
    pub(super) fn uses_tray_notify(self) -> bool {
        !self.secondary || unsafe { GetParent(self.clock) != self.bar }
    }

    /// True when a secondary classic taskbar already provides its own notification
    /// icon toolbar inside `TrayNotifyWnd` (e.g. StartAllBack).
    pub(super) fn has_native_tray(self) -> bool {
        if !self.secondary {
            return false;
        }
        let parent = unsafe { GetParent(self.clock) };
        if parent.is_null() || parent == self.bar {
            return false;
        }
        let toolbar = child(parent, "ToolbarWindow32");
        !toolbar.is_null() && unsafe { IsWindowVisible(toolbar) != 0 }
    }

    pub(super) fn wants_mirror(self, mirror: bool) -> bool {
        mirror && self.secondary && !self.uses_tray_notify()
    }

    pub(super) fn has_mirror(self) -> bool {
        let mirror = child(self.bar, litetray_adapter_protocol::classic::MIRROR_CLASS);
        self.secondary && !mirror.is_null() && unsafe { IsWindowVisible(mirror) != 0 }
    }

    pub(super) fn clock_handle(self) -> u64 {
        self.clock as u64
    }

    pub(super) fn owns_bar(self, hwnd: HWND) -> bool {
        !hwnd.is_null() && (hwnd == self.bar || hwnd == self.clock)
    }

    pub(super) fn target(self, width: u32, mirror: bool) -> Target {
        Target {
            taskbar: self.bar as u64,
            clock: self.clock as u64,
            secondary: self.secondary,
            mirror: self.wants_mirror(mirror),
            width,
        }
    }

    fn live(self) -> bool {
        !self.clock.is_null()
            && process(self.clock) == self.pid
            && unsafe {
                GetAncestor(self.clock, GA_ROOT) == self.bar && IsWindowVisible(self.clock) != 0
            }
    }

    pub(super) fn bounds(self, screen: [i32; 4]) -> Option<popup::Rect> {
        if !self.live() {
            return None;
        }
        let clock = window_bounds(self.clock)?;
        let bar = window_bounds(self.bar)?;
        fits(clock, bar, screen).then_some(clock)
    }

    pub(super) fn is_horizontal(self) -> bool {
        window_bounds(self.bar).is_some_and(|bar| (bar.right - bar.left) >= (bar.bottom - bar.top))
    }

    pub(super) fn edge(self, screen: [i32; 4]) -> Option<popup::Edge> {
        window_bounds(self.bar).map(|bar| taskbar_edge(bar, screen))
    }

    /// Sample a clean strip of taskbar pixels directly adjacent to our clock
    /// slot (never inside our own overlay) so accent-colored and acrylic
    /// Windows 10 taskbars match seamlessly.
    pub(super) fn sample_surface(self, screen: [i32; 4]) -> Option<u32> {
        let mut clock = self.bounds(screen)?;
        if self.has_mirror()
            && let Some(rect) = window_bounds(child(
                self.bar,
                litetray_adapter_protocol::classic::MIRROR_CLASS,
            ))
            && rect.right == clock.left
        {
            clock.left = rect.left;
        }
        let bar = window_bounds(self.bar)?;
        let (sx, sy) = sample_point(clock, bar, screen)?;
        unsafe {
            // Only sample when the taskbar itself is unobstructed at (sx, sy);
            // a flyout, menu or tooltip covering that pixel must not tint the clock.
            let hit = WindowFromPoint(POINT { x: sx, y: sy });
            if hit.is_null() || GetAncestor(hit, GA_ROOT) != self.bar {
                return None;
            }
            let dc = GetDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let pixel = GetPixel(dc, sx, sy);
            ReleaseDC(null_mut(), dc);
            // CLR_INVALID is 0xFFFF_FFFF.
            (pixel != 0xffff_ffff).then_some(pixel)
        }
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
            // Never raise over an unrelated flyout, menu or non-foreground fullscreen app.
            let visible = IsWindowVisible(hwnd) != 0;
            let moved = window_bounds(hwnd) != Some(rect);
            let top = WindowFromPoint(center);
            let top_root = if top.is_null() {
                null_mut()
            } else {
                GetAncestor(top, GA_ROOT)
            };
            let top_is_own = !top.is_null() && (top == hwnd || top_root == hwnd);
            let top_is_bar = !top.is_null() && (top == self.clock || top_root == self.bar);
            let occluded_by_foreign = !top.is_null() && !top_is_own && !top_is_bar;
            match follow_action(visible, moved, occluded_by_foreign, top_is_bar) {
                FollowAction::Keep => {}
                FollowAction::MoveNoZOrder => {
                    if SetWindowPos(
                        hwnd,
                        null_mut(),
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    ) != 0
                    {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                FollowAction::RaiseTopmost => {
                    let flags = if visible && !moved {
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE
                    } else {
                        SWP_NOACTIVATE | SWP_SHOWWINDOW
                    };
                    if SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        flags,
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

/// Desired pixel width to reserve inside Explorer for a horizontal taskbar.
/// Zero leaves Explorer's default width untouched (e.g., vertical taskbars).
pub(super) fn desired_width(
    measured_px: i32,
    configured_dip: u32,
    dpi: u32,
    bar_width: i32,
    horizontal: bool,
) -> u32 {
    if !horizontal || bar_width <= 0 {
        return 0;
    }
    let requested = if configured_dip == 0 {
        measured_px
    } else {
        pixels(configured_dip as i32, dpi)
    };
    let min_px = pixels(MIN_CLOCK_WIDTH as i32, dpi).max(MIN_CLOCK_WIDTH as i32);
    // Never let a clock consume more than 35% of the taskbar width.
    let cap_px = (bar_width * 35 / 100)
        .min(pixels(600, dpi))
        .min(MAX_CLOCK_WIDTH as i32)
        .max(min_px);
    requested.clamp(min_px, cap_px) as u32
}

/// Prevent per-second taskbar relayout jitter in auto-width mode when
/// proportional digits (e.g. `1` vs `8`) vary by a few pixels. Growth applies
/// immediately; small contractions (< 16 px) hold steady unless a fixed width
/// is configured.
pub(super) fn stabilize_auto_width(current: u32, desired: u32, fixed: bool) -> u32 {
    if fixed || current == 0 || desired == 0 || desired >= current || current - desired >= 16 {
        desired
    } else {
        current
    }
}

/// Choose a screen coordinate inside the taskbar, just outside the clock rect,
/// away from the taskbar border, suitable for sampling the taskbar background.
fn sample_point(clock: popup::Rect, bar: popup::Rect, screen: [i32; 4]) -> Option<(i32, i32)> {
    let mid_y = clock.top + (clock.bottom - clock.top) / 2;
    let top_y = (clock.top + 2).min(bar.bottom - 2);
    // Prefer 2 px to the left of the clock near the top edge (clean taskbar
    // chrome above tray icons/IME buttons), falling back to the right edge or
    // just above the clock on vertical taskbars.
    let candidates = [
        (clock.left - 2, top_y),
        (clock.right + 2, top_y),
        (clock.left + 2, clock.top - 2),
        (clock.left + 2, clock.bottom + 2),
        (bar.left + 2, mid_y),
    ];
    let [sl, st, sr, sb] = screen;
    candidates.into_iter().find(|&(x, y)| {
        x >= bar.left.max(sl)
            && x < bar.right.min(sr)
            && y >= bar.top.max(st)
            && y < bar.bottom.min(sb)
            && !(x >= clock.left && x < clock.right && y >= clock.top && y < clock.bottom)
    })
}

/// Choose high-contrast ink (black or white) for a sampled taskbar surface.
pub(super) fn contrasting_text(surface: u32) -> u32 {
    let r = surface & 255;
    let g = (surface >> 8) & 255;
    let b = (surface >> 16) & 255;
    // Standard perceived luma threshold.
    let luma = (299 * r + 587 * g + 114 * b) / 1000;
    if luma >= 140 {
        rgb(0, 0, 0)
    } else {
        rgb(255, 255, 255)
    }
}

/// Hover highlight fill for a classic taskbar clock button.
pub(super) fn hover_surface(surface: u32) -> u32 {
    let ink = contrasting_text(surface);
    design::blend(surface, ink, 11)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FollowAction {
    Keep,
    MoveNoZOrder,
    RaiseTopmost,
}

fn follow_action(
    visible: bool,
    moved: bool,
    occluded_by_foreign: bool,
    top_is_bar: bool,
) -> FollowAction {
    if occluded_by_foreign {
        if visible && moved {
            FollowAction::MoveNoZOrder
        } else {
            FollowAction::Keep
        }
    } else if !visible || top_is_bar {
        FollowAction::RaiseTopmost
    } else if moved {
        FollowAction::MoveNoZOrder
    } else {
        FollowAction::Keep
    }
}

fn taskbar_edge(bar: popup::Rect, [left, top, right, bottom]: [i32; 4]) -> popup::Edge {
    if (bar.right - bar.left) >= (bar.bottom - bar.top) {
        if i64::from(bar.top) + i64::from(bar.bottom) < i64::from(top) + i64::from(bottom) {
            popup::Edge::Top
        } else {
            popup::Edge::Bottom
        }
    } else if i64::from(bar.left) + i64::from(bar.right) < i64::from(left) + i64::from(right) {
        popup::Edge::Left
    } else {
        popup::Edge::Right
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

/// Only shrink the default template on bars that cannot reserve width.
pub(super) fn compact_frame(
    frame: &Frame,
    config: &config::ClockConfig,
    now: chrono::DateTime<Local>,
) -> Frame {
    let mut frame = frame.clone();
    let defaults = config::ClockConfig::default();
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
    frame
}

// The small-icons clock without width reservation can be only 45 px wide.
// Retain the complete report in the tooltip and shorten an ordinary seconds
// clock before shrinking text.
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
    fn desired_width_scales_with_dpi_and_caps_against_taskbar() {
        // Auto width at 100% DPI.
        assert_eq!(desired_width(160, 0, 96, 1920, true), 160);
        // Configured fixed width at 150% DPI (140 DIP -> 210 px).
        assert_eq!(desired_width(160, 140, 144, 1920, true), 210);
        // Vertical taskbar keeps Explorer's own width.
        assert_eq!(desired_width(160, 200, 96, 80, false), 0);
        // Narrow 800px display caps at 35% (280px).
        assert_eq!(desired_width(450, 0, 96, 800, true), 280);
        // Respects the 600 DIP limit on ultrawide displays.
        assert_eq!(desired_width(900, 0, 96, 3840, true), 600);
        assert_eq!(desired_width(100, 600, 144, 3840, true), 900);
        assert_eq!(desired_width(100, 600, 192, 3840, true), 1200);
        // Auto-width hysteresis absorbs minor digit jitter without blocking growth or fixed widths.
        assert_eq!(stabilize_auto_width(172, 166, false), 172);
        assert_eq!(stabilize_auto_width(172, 178, false), 178);
        assert_eq!(stabilize_auto_width(172, 120, false), 120);
        assert_eq!(stabilize_auto_width(172, 166, true), 166);
    }

    #[test]
    fn sample_point_stays_outside_clock_and_inside_bar() {
        let screen = [0, 0, 1920, 1080];
        let bar = popup::Rect {
            left: 0,
            top: 1040,
            right: 1920,
            bottom: 1080,
        };
        let clock = popup::Rect {
            left: 1700,
            top: 1040,
            right: 1872,
            bottom: 1080,
        };
        let (x, y) = sample_point(clock, bar, screen).unwrap();
        assert_eq!((x, y), (1698, 1042));
        // Dark and light contrast checks.
        assert_eq!(contrasting_text(rgb(16, 16, 16)), rgb(255, 255, 255));
        assert_eq!(contrasting_text(rgb(238, 238, 238)), rgb(0, 0, 0));
        // Accent blue dark taskbar gets white text.
        assert_eq!(contrasting_text(rgb(0, 99, 177)), rgb(255, 255, 255));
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
    fn compact_defaults_apply_only_when_width_reservation_unavailable() {
        let mut config = config::ClockConfig::default();
        let now = Local::now();
        let original = clock::frame(&config, "18 C", now);

        let fallback = compact_frame(&original, &config, now);
        assert_eq!(fallback.text.top, clock::format("%time%", &config, now, ""));
        assert_eq!(
            fallback.text.bottom,
            clock::format("%date%", &config, now, "")
        );
        assert!(fallback.text.tooltip.unwrap().contains("18 C"));

        // Custom templates are never rewritten even in fallback mode.
        config.top_line = "%time%".into();
        config.tooltip_line = "%weekday%".into();
        let custom_orig = clock::frame(&config, "18 C", now);
        let custom = compact_frame(&custom_orig, &config, now);
        assert_eq!(custom, custom_orig);
    }

    #[test]
    fn follow_action_never_raises_over_foreign_windows_and_edges_detect_all_sides() {
        // Hidden clock occluded by a non-foreground fullscreen window or flyout must stay hidden.
        assert_eq!(follow_action(false, false, true, false), FollowAction::Keep);
        assert_eq!(follow_action(false, true, true, false), FollowAction::Keep);
        // Visible clock occluded by a menu only repositions without raising z-order.
        assert_eq!(
            follow_action(true, true, true, false),
            FollowAction::MoveNoZOrder
        );
        assert_eq!(follow_action(true, false, true, false), FollowAction::Keep);
        // Unoccluded clock raises when hidden or when Explorer moved above it.
        assert_eq!(
            follow_action(false, false, false, false),
            FollowAction::RaiseTopmost
        );
        assert_eq!(
            follow_action(true, false, false, true),
            FollowAction::RaiseTopmost
        );
        // Unoccluded visible clock moving on top of the bar preserves z-order.
        assert_eq!(
            follow_action(true, true, false, false),
            FollowAction::MoveNoZOrder
        );

        let screen = [0, 0, 1920, 1080];
        assert_eq!(
            taskbar_edge(
                popup::Rect {
                    left: 0,
                    top: 1040,
                    right: 1920,
                    bottom: 1080
                },
                screen
            ),
            popup::Edge::Bottom
        );
        assert_eq!(
            taskbar_edge(
                popup::Rect {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 40
                },
                screen
            ),
            popup::Edge::Top
        );
        assert_eq!(
            taskbar_edge(
                popup::Rect {
                    left: 0,
                    top: 0,
                    right: 64,
                    bottom: 1080
                },
                screen
            ),
            popup::Edge::Left
        );
        assert_eq!(
            taskbar_edge(
                popup::Rect {
                    left: 1856,
                    top: 0,
                    right: 1920,
                    bottom: 1080
                },
                screen
            ),
            popup::Edge::Right
        );
    }
}
