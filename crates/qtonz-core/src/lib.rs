//! # qtonz-core
//!
//! Composition root shared by the Tauri desktop shell and the headless CLI. Owns the
//! configuration, OS paths, the event bus that feeds the UI, and the long-running
//! services: interface watcher, UDP discovery, the TLS peer manager, enrollment and
//! policy distribution.

pub mod actions;
pub mod admin;
pub mod api;
pub mod app;
pub mod broadcasts;
pub mod bus;
pub mod channels;
pub mod chat;
pub mod config;
pub mod deletion;
pub mod diag;
pub mod employees;
pub mod enrollment;
pub mod files;
pub mod groups;
pub mod install;
pub mod lock;
pub mod logging;
pub mod messaging;
pub mod names;
pub mod notifications;
pub mod paths;
pub mod platform;
pub mod policy;
pub mod received;
pub mod signup;
pub mod source;
pub mod startup;
pub mod trust;

pub use app::AppCore;
pub use bus::{CoreEvent, EventBus};
pub use config::{AppConfig, Theme, UiConfig};
pub use paths::AppPaths;

/// Stands in for the name of someone the directory no longer lists. An employee ID
/// is never shown outside Administration (`docs/09` §2.5).
pub const UNKNOWN_EMPLOYEE: &str = "Former employee";

/// Application version (from the workspace manifest).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    qtonz_net::now_ms()
}
