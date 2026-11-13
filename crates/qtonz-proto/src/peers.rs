//! Peer exchange (PEX) — addresses only, never trust (doc 02 §10).

use crate::ids::{DeviceId, EmployeeId};
use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};
use std::net::Ipv4Addr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum PeerSource {
    Direct = 1,
    Relayed = 2,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerAddr {
    pub ip: Ipv4Addr,
    pub msg_port: u16,
    pub file_port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerEntry {
    pub device_id: DeviceId,
    #[serde(default)]
    pub employee_id: Option<EmployeeId>,
    pub addrs: Vec<PeerAddr>,
    pub last_seen_ms: u64,
    pub source: PeerSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peers {
    pub entries: Vec<PeerEntry>,
}
