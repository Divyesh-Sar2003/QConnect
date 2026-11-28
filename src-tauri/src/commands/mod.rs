//! `#[tauri::command]` wrappers. Naming: `area_verb`. Each is a thin call into
//! `qtonz_core::AppCore`; no business logic lives here.

//!
//! Commands marked `#[cfg(feature = "admin")]`, and the two modules marked so here,
//! exist only in the Admin application (see `lib.rs`).

#[cfg(feature = "admin")]
pub mod devices;
pub mod identity;
pub mod messaging;
pub mod network;
pub mod session;
pub mod settings;
#[cfg(feature = "admin")]
pub mod transport;
pub mod update;
