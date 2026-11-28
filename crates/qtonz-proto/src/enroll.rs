//! Enrollment frames exchanged on a RESTRICTED connection (doc 05 §4).

use crate::ids::{DeviceId, EmployeeId, OrgId};
use serde::{Deserialize, Serialize};
pub use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollRequest {
    pub request_id: Uuid,
    #[serde(with = "serde_bytes")]
    pub device_pubkey: Vec<u8>,
    pub employee_id: EmployeeId,
    pub display_name: String,
    pub device_name: String,
    pub platform: String,
    #[serde(with = "serde_bytes")]
    pub nonce: Vec<u8>,
    /// Optional single-use pre-authorization token (doc 05 §4.2).
    #[serde(default)]
    pub token: Option<String>,
    /// The designation the person gave when signing up (`docs/10` §3). Empty from
    /// versions that did not ask for it; what the administrator's device does with
    /// it is its own decision.
    #[serde(default)]
    pub designation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollChallenge {
    pub request_id: Uuid,
    pub org_id: OrgId,
    #[serde(with = "serde_bytes")]
    pub org_pubkey: Vec<u8>,
    pub admin_device_id: DeviceId,
    #[serde(with = "serde_bytes")]
    pub nonce: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollApproved {
    pub request_id: Uuid,
    #[serde(with = "serde_bytes")]
    pub auth_cert: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub directory_snapshot: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub policy_bundle: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub revocation_list: Vec<u8>,
    #[serde(default)]
    pub seed_peers: Vec<crate::peers::PeerEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollRejected {
    pub request_id: Uuid,
    pub reason: String,
}
