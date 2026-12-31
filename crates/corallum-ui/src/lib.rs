//! Corallum UI layer built on GPUI Kit (`gpui` + `gpui-component`).

pub mod app_state;
pub mod dialogs;
pub mod i18n;
pub mod main_shell;
pub mod plugin_bridge;
pub mod refresh_scheduler;
pub mod repo_entity;
pub mod repo_view;
pub mod ui_kit;
pub mod widgets;

pub use main_shell::{MainShell, open_main_window, open_secondary_window, run_app};
