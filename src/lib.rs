pub mod almanac;
pub mod clock;
pub mod cloud;
pub mod compatibility;
pub mod config;
pub mod event_log;
pub mod festivals;
pub mod holidays;
pub mod http;
pub mod i18n;
pub mod location;
pub mod monitors;
pub mod organizer;
pub mod pe;
#[cfg(windows)]
pub mod platform;
pub mod popup;
pub mod recovery;
#[cfg(all(test, windows))]
#[path = "../tests/support/windows_registry.rs"]
mod registry_test_support;
pub mod routing;
pub mod solar_terms;
pub mod taskbar_safety;
pub mod taskbar_service;
pub mod time_sync;
pub mod update;
pub mod weather;
