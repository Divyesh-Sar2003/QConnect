//! Signed administrative documents carried between peers (doc 02 §11, doc 05 §7).
//! The payload is opaque here; `qtonz-identity` defines and verifies its contents.

use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum PolicyKind {
    PolicyBundle = 1,
    RevocationList = 2,
    DirectorySnapshot = 3,
}

impl PolicyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PolicyKind::PolicyBundle => "policy_bundle",
            PolicyKind::RevocationList => "revocation_list",
            PolicyKind::DirectorySnapshot => "directory_snapshot",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub kind: PolicyKind,
    pub version: u64,
    /// CBOR document signed by the organization key.
    #[serde(with = "serde_bytes")]
    pub payload: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyAck {
    pub kind: PolicyKind,
    pub version: u64,
}

/// Display-name changes, each an encoded record signed by one of the employee's own
/// devices. Opaque here; `qtonz-identity` defines and verifies the records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameChanges {
    pub records: Vec<serde_bytes::ByteBuf>,
}
