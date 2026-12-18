//! foenixZones - a zone-based window manager utility for macOS.
//!
//! Feature-for-feature macOS take on the Microsoft PowerToys FancyZones workflow.

pub const VERSION: &str = "1.0.0";
pub const APP_NAME: &str = "foenixZones";
pub const APP_ID: &str = "com.foenix.Zones";

pub mod config;
pub mod daemon;
pub mod draw;
pub mod editor;
pub mod input_monitor;
pub mod keys;
pub mod launcher;
pub mod layouts;
pub mod macos;
pub mod mainloop;
pub mod monitors;
pub mod overlay;
pub mod settings_window;
pub mod spaces;
pub mod ui;
pub mod wm;
