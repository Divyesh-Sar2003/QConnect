//! # qtonz-files
//!
//! Attachments (`docs/02` §9, `docs/05` §9). A chat message carries only metadata;
//! the bytes are fetched on demand, directly from a device that has them, over TLS
//! on the file port.
//!
//! * [`blobs`] — content-addressed storage on disk: a file is identified by the
//!   SHA-256 of its bytes, so the same file sent twice is stored once and what was
//!   downloaded can always be checked against what the message named.
//! * [`server`] — serves a file to an authenticated, authorized device.
//! * [`client`] — fetches a file, resuming a partial download, and verifies it.
//! * [`safe`] — names that are safe on every OS, and which files are never opened
//!   directly.

pub mod blobs;
pub mod client;
pub mod error;
pub mod safe;
pub mod server;

pub use blobs::BlobStore;
pub use client::{fetch, FetchRequest};
pub use error::FilesError;
pub use server::{FileAuthority, FileServer, Served};

use std::time::Duration;

/// How long either side waits for the next frame before giving up.
pub const IO_TIMEOUT: Duration = Duration::from_secs(30);
/// Transfers served at once in total, and to one device.
pub const MAX_SERVED_TOTAL: usize = 16;
pub const MAX_SERVED_PER_PEER: usize = 4;
