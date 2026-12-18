//! Settings and flyout appearance. Taskbar typography has its own settings.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceStyle {
    #[default]
    RefinedNative,
    SoftSkeuomorphic,
    LiquidGlass,
}

impl InterfaceStyle {
    pub const ALL: [Self; 3] = [
        Self::RefinedNative,
        Self::SoftSkeuomorphic,
        Self::LiquidGlass,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RefinedNative => "精修原生",
            Self::SoftSkeuomorphic => "轻拟物质感",
            Self::LiquidGlass => "液态玻璃",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CornerStyle {
    #[default]
    Rounded,
    Square,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Skin {
    #[default]
    Standard,
    Code,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Palette {
    #[default]
    Ink,
    Mist,
    Ember,
    Ocean,
    Jade,
    Rose,
    Slate,
    Sand,
    Moon,
    Custom,
}

impl Palette {
    pub const ALL: [Self; 10] = [
        Self::Ink,
        Self::Mist,
        Self::Ember,
        Self::Ocean,
        Self::Jade,
        Self::Rose,
        Self::Slate,
        Self::Sand,
        Self::Moon,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ink => "墨蓝",
            Self::Mist => "雾紫",
            Self::Ember => "暖炭",
            Self::Ocean => "海蓝",
            Self::Jade => "松绿",
            Self::Rose => "蔷薇",
            Self::Slate => "石墨",
            Self::Sand => "沙金",
            Self::Moon => "月相",
            Self::Custom => "自定义",
        }
    }
}

/// RGB triples in channel order, independent of the Windows COLORREF layout.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomColors {
    pub foreground: [u8; 3],
    pub background: [u8; 3],
}

impl CustomColors {
    pub fn from_colorrefs(text: u32, bg: u32) -> Self {
        let channels = |color: u32| {
            let [r, g, b, _] = color.to_le_bytes();
            [r, g, b]
        };
        Self {
            foreground: channels(text),
            background: channels(bg),
        }
    }

    pub fn colorrefs(self) -> (u32, u32) {
        let color = |[r, g, b]: [u8; 3]| u32::from_le_bytes([r, g, b, 0]);
        (color(self.foreground), color(self.background))
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CalendarLayout {
    #[default]
    SideBySide,
    Stacked,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Navigation {
    #[default]
    Sidebar,
    Top,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PanelModule {
    Calendar,
    Weather,
    Lunar,
    Agenda,
    History,
    Almanac,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct PanelItem {
    pub module: PanelModule,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct PanelContent(pub [PanelItem; 6]);

impl Default for PanelContent {
    fn default() -> Self {
        use PanelModule::*;
        Self(
            [Calendar, Weather, Lunar, Agenda, History, Almanac].map(|module| PanelItem {
                module,
                visible: module != Almanac,
            }),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct InterfaceConfig {
    pub skin: Skin,
    pub palette: Palette,
    pub custom_light: Option<CustomColors>,
    pub custom_dark: Option<CustomColors>,
    pub calendar_layout: CalendarLayout,
    pub panel_content: PanelContent,
    pub navigation: Navigation,
    pub style: InterfaceStyle,
    pub corners: CornerStyle,
    /// Percent of the window tint removed to expose the system backdrop.
    pub transparency: u32,
    /// Percent of the fill of buttons and inputs under their sheen; glyphs
    /// stay opaque.
    pub card_clarity: u32,
    /// None follows the Windows message font, including after a theme change.
    pub font_family: Option<String>,
    /// Logical pixels at 96 DPI; the layout scales with the text.
    pub font_size: u32,
}

impl Default for InterfaceConfig {
    fn default() -> Self {
        Self {
            skin: Skin::Standard,
            palette: Palette::Ink,
            custom_light: None,
            custom_dark: None,
            calendar_layout: CalendarLayout::SideBySide,
            panel_content: PanelContent::default(),
            navigation: Navigation::Sidebar,
            style: InterfaceStyle::RefinedNative,
            corners: CornerStyle::Rounded,
            transparency: 60,
            card_clarity: 35,
            font_family: None,
            font_size: 14,
        }
    }
}

impl InterfaceConfig {
    pub fn custom_colors(&self, dark: bool) -> Option<CustomColors> {
        if self.palette != Palette::Custom {
            return None;
        }
        if dark {
            self.custom_dark
        } else {
            self.custom_light
        }
    }

    pub const MIN_FONT_SIZE: u32 = 12;
    pub const MAX_FONT_SIZE: u32 = 20;

    pub fn validate(&self) -> Result<(), String> {
        for (i, item) in self.panel_content.0.iter().enumerate() {
            if self.panel_content.0[..i]
                .iter()
                .any(|other| other.module == item.module)
            {
                return Err("时间弹层中有重复模块".into());
            }
        }
        if self.transparency > 100 || self.card_clarity > 100 {
            return Err("透明程度和控件清晰度应为 0–100%".into());
        }
        if !(Self::MIN_FONT_SIZE..=Self::MAX_FONT_SIZE).contains(&self.font_size) {
            return Err("界面字号应为 12–20".into());
        }
        if let Some(family) = &self.font_family {
            litetray_adapter_protocol::clock::validate_font_family(family)?;
            if family.chars().any(char::is_control) {
                return Err("界面字体名称不能包含控制字符".into());
            }
        }
        Ok(())
    }

    pub fn background_alpha(&self) -> u8 {
        // Desktop Acrylic can become very bright or dark behind small text.
        // Keep a tinted sheet even at the most transparent setting.
        (255 - self.transparency.min(100) * 78 / 100) as u8
    }

    pub fn card_alpha(&self) -> u8 {
        let sheet = u32::from(self.background_alpha());
        (sheet + (255 - sheet) * self.card_clarity.min(100) * 4 / 500) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn older_profiles_keep_native_appearance_and_taskbar_typography() {
        let config: Config = serde_json::from_str(
            r#"{"appearance":"dark","clock":{"font_family":"Microsoft YaHei UI","font_size":16},"start_with_windows":true}"#,
        )
        .unwrap();
        assert_eq!(config.interface, InterfaceConfig::default());
        assert_eq!(config.clock.font_family, "Microsoft YaHei UI");
        assert_eq!(config.clock.font_size, 16);
        assert!(config.start_with_windows);
        config.validate().unwrap();
    }

    #[test]
    fn appearance_round_trips_independent_transparency_and_font_choices() {
        let config = Config {
            interface: InterfaceConfig {
                skin: Skin::Code,
                palette: Palette::Mist,
                custom_light: Some(CustomColors {
                    foreground: [21, 35, 46],
                    background: [230, 245, 255],
                }),
                custom_dark: None,
                calendar_layout: CalendarLayout::Stacked,
                navigation: Navigation::Top,
                panel_content: PanelContent::default(),
                style: InterfaceStyle::LiquidGlass,
                corners: CornerStyle::Square,
                transparency: 85,
                card_clarity: 20,
                font_family: Some("Microsoft YaHei UI".into()),
                font_size: 20,
            },
            ..Default::default()
        };
        let restored: Config =
            serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!(restored.interface, config.interface);
        restored.validate().unwrap();
        let mut changed = restored.interface.clone();
        changed.transparency = 0;
        assert_ne!(
            changed.background_alpha(),
            restored.interface.background_alpha()
        );
        assert!(changed.card_alpha() > restored.interface.card_alpha());
        let transparent = restored.interface.card_alpha();
        changed.transparency = 85;
        changed.card_clarity = 100;
        assert!(changed.card_alpha() > transparent);
        assert_eq!(
            changed.background_alpha(),
            restored.interface.background_alpha()
        );
    }

    #[test]
    fn rejects_invalid_interface_values_before_saving() {
        for (size, transparency, clarity) in
            [(11, 45, 75), (21, 45, 75), (14, 101, 75), (14, 45, 101)]
        {
            let config = InterfaceConfig {
                font_size: size,
                transparency,
                card_clarity: clarity,
                ..Default::default()
            };
            assert!(config.validate().is_err());
        }
        for family in ["", " ", "bad\0font", "bad\nfont"] {
            let config = InterfaceConfig {
                font_family: Some(family.into()),
                ..Default::default()
            };
            assert!(config.validate().is_err(), "{family:?}");
        }
    }
}
