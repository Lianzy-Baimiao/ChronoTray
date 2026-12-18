//! The native controls and the preview consume the same logical rectangles.
use super::*;
use PanelModule::*;
use config::{PanelContent, PanelModule};

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub width: i32,
    pub height: i32,
    pub stacked: bool,
    cells: [Option<RECT>; 6],
}
impl Layout {
    pub fn current() -> Self {
        Self::arrange(interface::panel_content(), interface::stacked())
    }
    pub fn home() -> Self {
        let mut content = PanelContent::default();
        for item in &mut content.0 {
            item.visible = !matches!(item.module, History | Almanac);
        }
        Self::arrange(content, interface::stacked())
    }
    pub fn max_home_width(self) -> i32 {
        if self.stacked { 784 } else { 960 }
    }
    pub fn fit_home(mut self, bounds: RECT) -> Self {
        let width = (bounds.right * self.height / bounds.bottom.max(1))
            .clamp(self.width, self.max_home_width());
        if width == self.width {
            return self;
        }
        self.width = width;
        for area in self.cells.iter_mut().flatten() {
            area.right = width;
        }
        if !self.stacked {
            let split = width * 52 / 100;
            self.cells[Calendar as usize].as_mut().unwrap().right = split;
            self.cells[Weather as usize].as_mut().unwrap().left = split;
        }
        self
    }
    pub fn editor_bounds(self) -> RECT {
        let calendar = self.area(Calendar);
        let width = if self.width == 528 {
            self.width
        } else {
            quick_agenda::WIDTH
        };
        let x = if width == self.width {
            0
        } else if calendar.left > 0 {
            20
        } else {
            self.width - width - 20
        };
        let y = if width == self.width
            && calendar.bottom > 0
            && calendar.bottom + quick_agenda::HEIGHT <= self.height
        {
            calendar.bottom
        } else {
            72
        };
        design::rect(x, y, width, (self.height - y).max(quick_agenda::HEIGHT))
    }
    pub fn timer_bounds(self) -> RECT {
        let calendar = self.area(Calendar);
        let weather = self.area(Weather);
        if weather.top == 72 && calendar.top == 72 {
            return weather;
        }
        design::rect(0, 72, self.width, agenda::TIMER_HEIGHT)
    }
    pub fn arrange(content: PanelContent, stacked: bool) -> Self {
        let mut layout = Self {
            width: if stacked { 528 } else { popup::WIDTH },
            height: 72,
            stacked,
            cells: [None; 6],
        };
        let mut modules = content
            .0
            .iter()
            .filter(|item| item.visible)
            .map(|item| item.module)
            .peekable();
        let mut paired = false;
        while let Some(module) = modules.next() {
            let height = match module {
                Calendar => 368,
                Weather => 210,
                Lunar => 48,
                Agenda | History => 152,
                Almanac => 92,
            };
            let partner = match module {
                Calendar => Some(Weather),
                Weather => Some(Calendar),
                History => Some(Agenda),
                Agenda => Some(History),
                _ => None,
            };
            let top = layout.height;
            if !stacked && partner.is_some() && modules.peek().copied() == partner {
                let next = modules.next().unwrap();
                let split = match module {
                    Calendar => 376,
                    Weather => 344,
                    _ => layout.width / 2,
                };
                let row = if matches!(module, Calendar | Weather) {
                    368
                } else {
                    152
                };
                layout.cells[module as usize] = Some(design::rect(0, top, split, row));
                layout.cells[next as usize] =
                    Some(design::rect(split, top, layout.width - split, row));
                layout.height += row;
                paired = true;
            } else {
                layout.cells[module as usize] = Some(design::rect(0, top, layout.width, height));
                layout.height += height;
            }
        }
        if !paired {
            layout.width = 528;
            for area in layout.cells.iter_mut().flatten() {
                area.right = layout.width;
            }
        }
        layout
    }
    pub fn cell(self, module: PanelModule) -> Option<RECT> {
        self.cells[module as usize]
    }
    pub fn has(self, module: PanelModule) -> bool {
        self.cell(module).is_some()
    }
    pub fn area(self, module: PanelModule) -> RECT {
        self.cell(module).unwrap_or_default()
    }
    pub fn scale(self, bounds: RECT) -> f64 {
        (bounds.right as f64 / self.width as f64)
            .min(bounds.bottom as f64 / self.height as f64)
            .max(0.01)
    }
    pub fn drag_width(self, flyout: bool) -> i32 {
        self.width - if self.has(Weather) { 196 } else { 152 } - if flyout { 72 } else { 0 }
    }
    pub fn day_step(self) -> i32 {
        let area = self.area(Calendar);
        ((area.right - area.left - 40 + 3) / 7).max(48)
    }
    pub fn calendar_width(self) -> i32 {
        self.day_step() * 7 - 1
    }
    pub fn agenda_y(self) -> i32 {
        self.area(Agenda).top + 8
    }
    pub fn weather(self) -> RECT {
        self.area(Weather)
    }
    pub fn wide_weather(self) -> bool {
        let area = self.weather();
        area.right - area.left >= 528
    }
    pub fn forecast_width(self) -> i32 {
        let area = self.weather();
        if self.wide_weather() {
            (self.width / 2 + 16).clamp(280, 380)
        } else {
            (area.right - area.left - 64).max(280)
        }
    }
    pub fn forecast_origin(self) -> (i32, i32) {
        let area = self.weather();
        if self.wide_weather() {
            (area.right - self.forecast_width() - 20, area.top + 12)
        } else {
            (area.left + 24, area.top + 170)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_flyout_order_and_visibility_fits_both_layouts() {
        fn check(mut content: PanelContent, index: usize) {
            if index < content.0.len() {
                for i in index..content.0.len() {
                    content.0.swap(index, i);
                    check(content, index + 1);
                    content.0.swap(index, i);
                }
                return;
            }
            for mask in 0..64 {
                for (i, item) in content.0.iter_mut().enumerate() {
                    item.visible = mask & (1 << i) != 0;
                }
                for stacked in [false, true] {
                    let layout = Layout::arrange(content, stacked);
                    let mut bottom = 72;
                    let mut right = layout.width;
                    for item in content.0 {
                        assert_eq!(item.visible, layout.has(item.module));
                        if let Some(area) = layout.cell(item.module) {
                            assert!(area.right <= layout.width && area.right > area.left);
                            assert!(area.bottom > area.top && area.top >= 72);
                            if right == layout.width {
                                assert_eq!((area.left, area.top), (0, bottom));
                            } else {
                                assert!(!stacked);
                                assert_eq!((area.left, area.bottom), (right, bottom));
                            }
                            right = area.right;
                            bottom = area.bottom;
                        }
                    }
                    assert_eq!(right, layout.width);
                    assert_eq!(bottom, layout.height);
                }
            }
        }
        check(PanelContent::default(), 0);
    }
}
