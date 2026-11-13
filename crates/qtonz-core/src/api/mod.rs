//! High-level operations and DTOs the UI calls. One module per area; the Tauri
//! commands are thin wrappers over these.

pub mod devices;
pub mod identity;
pub mod messaging;
pub mod network;
pub mod session;
pub mod transport;
