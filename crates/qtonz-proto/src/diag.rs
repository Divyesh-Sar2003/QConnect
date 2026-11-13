//! Diagnostics frames (doc 03 §8). `DiagPortCheck` asks a peer to connect back to us.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagPortCheck {
    pub request_id: Uuid,
    pub ports: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortCheckResult {
    pub port: u16,
    pub reachable: bool,
    pub latency_ms: Option<u32>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagPortResult {
    pub request_id: Uuid,
    pub results: Vec<PortCheckResult>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagAuditPull {
    pub request_id: Uuid,
    pub since_ms: u64,
    pub max_rows: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagAuditResult {
    pub request_id: Uuid,
    /// JSON array of audit rows (opaque to the protocol).
    pub rows_json: String,
}
