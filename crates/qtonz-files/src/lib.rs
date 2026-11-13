//! # qtonz-files
//!
//! Chunked, resumable, content-addressed file transfer over the TLS file port
//! (`docs/02-p2p-protocol.md` §9).
//!
//! **Phase 9 module.** Placeholder so the workspace compiles.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum FilesError {
    #[error("not implemented until Phase 9")]
    NotImplemented,
}
