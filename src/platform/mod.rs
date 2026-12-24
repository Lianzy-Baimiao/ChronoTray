pub mod adapter;
mod adaptive;
pub mod app_icon;
pub mod classic_clock;
pub mod clock_preview;
pub mod credentials;
pub mod diagnostics;
pub mod displays;
mod dll;
pub mod lunar;
pub mod probe;
pub mod sound;
pub mod startup;
pub mod symbols;
pub mod taskbar_clock;
mod taskbar_environment;
pub mod time_sync;
pub mod volume;
pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
