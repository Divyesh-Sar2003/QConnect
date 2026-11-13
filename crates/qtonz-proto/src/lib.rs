//! # qtonz-proto
//!
//! Wire-level data types for the Qtonz Connect Protocol (QCP) and the Qtonz
//! Discovery Packet (QDP). This crate contains **no networking code**: it only
//! defines what goes on the wire and how it is encoded (CBOR via `ciborium`).
//!
//! Encoding rules (see `docs/02-p2p-protocol.md` §2.3):
//! * CBOR, definite lengths, struct fields in declaration order (deterministic for
//!   a given struct definition, which is what signatures are computed over).
//! * Maps keyed by field name; unknown keys are ignored on decode so newer peers
//!   can add fields without breaking older ones.
//! * Byte strings (`[u8; 32]` ids, signatures) are encoded as CBOR byte strings,
//!   never as integer arrays. In human-readable formats (JSON for the UI) the
//!   32-byte ids become hex strings.

pub mod cbor;
pub mod consts;
pub mod diag;
pub mod discovery;
pub mod enroll;
pub mod ephemeral;
pub mod error;
pub mod events;
pub mod file;
pub mod frames;
pub mod hello;
pub mod ids;
pub mod peers;
pub mod policy;
pub mod sync;

pub use consts::*;
pub use error::ProtoError;
pub use frames::{Frame, FrameCodec, FrameType};
pub use ids::{ContentHash, ConversationId, DeviceId, EmployeeId, EventId, OrgId};
