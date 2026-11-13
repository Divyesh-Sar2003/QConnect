//! Handshake frames (doc 02 §3.1–3.2) and shared presence enum.

use crate::ids::{DeviceId, OrgId};
use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum Presence {
    #[default]
    Online = 0,
    Away = 1,
    Busy = 2,
    DoNotDisturb = 3,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenPorts {
    pub msg: u16,
    pub file: u16,
}

/// First frame on every connection, sent by both sides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u16,
    pub device_id: DeviceId,
    /// CBOR `DeviceAuthorization` signed by the org key (doc 05 §3.3). Empty during enrollment.
    #[serde(with = "serde_bytes")]
    pub auth_cert: Vec<u8>,
    pub org_id: OrgId,
    pub app_version: String,
    pub capabilities: Vec<String>,
    pub listen_ports: ListenPorts,
    pub now_ms: u64,
    pub policy_version: u64,
    pub revocation_version: u64,
    pub directory_version: u64,
    pub presence: Presence,
    #[serde(with = "serde_bytes")]
    pub nonce: Vec<u8>,
    /// Ed25519 over the CBOR of this struct with `signature` empty, concatenated with the
    /// TLS exporter value for label `qtonz-hello` (channel binding).
    #[serde(with = "serde_bytes")]
    pub signature: Vec<u8>,
}

impl Hello {
    pub fn signing_bytes(&self) -> Result<Vec<u8>, crate::ProtoError> {
        let mut c = self.clone();
        c.signature.clear();
        crate::cbor::encode(&c)
    }
}

/// Sent after a `Hello` has been verified. Same shape as `Hello` minus the auth cert.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthOk {
    pub device_id: DeviceId,
    pub app_version: String,
    pub capabilities: Vec<String>,
    pub listen_ports: ListenPorts,
    pub now_ms: u64,
    pub policy_version: u64,
    pub revocation_version: u64,
    pub directory_version: u64,
    pub presence: Presence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum AuthFailReason {
    IncompatibleVersion = 1,
    UnknownDevice = 2,
    OrgMismatch = 3,
    BadAuthCert = 4,
    Revoked = 5,
    EmployeeDeactivated = 6,
    BadSignature = 7,
    DeviceIdMismatch = 8,
    RateLimited = 9,
    EnrollmentNotAccepted = 10,
    Internal = 99,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthFail {
    pub reason: AuthFailReason,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ping {
    pub seq: u32,
    pub presence: Presence,
    pub now_ms: u64,
}

pub type Pong = Ping;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum ByeReason {
    AppExit = 1,
    Reconfig = 2,
    DuplicateConnection = 3,
    RevokedYou = 4,
    ProtocolError = 5,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bye {
    pub reason: ByeReason,
}
