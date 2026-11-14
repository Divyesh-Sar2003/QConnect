//! `#[tauri::command]` wrappers. Naming: `area_verb`. Each is a thin call into
//! `qtonz_core::AppCore`; no business logic lives here.

pub mod devices;
pub mod identity;
pub mod messaging;
pub mod network;
pub mod session;
pub mod settings;
pub mod transport;
pub mod update;
