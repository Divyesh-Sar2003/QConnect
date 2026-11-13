//! Discovered-device list shown in Network Devices.
//!
//! Every entry here was *heard from* (a validated discovery packet) or loaded from the
//! local cache. Until Phase 5 none of them is authorized, and the UI says so.

use qtonz_net::discovery::receiver::PacketKind;
use qtonz_net::discovery::{Candidate, CandidateSource};
use qtonz_proto::DeviceId;
use qtonz_store::repo::peers::UnknownDevice;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DeviceTrust {
    /// Seen on the network but not authorized by an administrator (all devices in Phase 3).
    Unauthorized,
    /// Reserved for Phase 5.
    Trusted,
    /// Reserved for Phase 5.
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeviceAddress {
    pub ip: String,
    pub msg_port: u16,
    pub file_port: u16,
    /// `direct`, `relayed` or `cached` (loaded from the database at start-up).
    pub source: String,
    #[ts(type = "number")]
    pub last_seen_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiscoveredDevice {
    /// Hex device id.
    pub device_id: String,
    pub fingerprint: String,
    pub display_name: String,
    pub employee_id: Option<String>,
    pub org_id: Option<String>,
    pub addresses: Vec<DeviceAddress>,
    #[ts(type = "number")]
    pub first_seen_ms: u64,
    #[ts(type = "number")]
    pub last_seen_ms: u64,
    pub seen_count: u32,
    pub last_kind: Option<PacketKind>,
    pub relayed_by: Option<String>,
    pub received_on: Option<String>,
    pub proto_version: Option<u16>,
    pub trust: DeviceTrust,
    /// Heard from within the online window (3 × discovery interval).
    pub online: bool,
    /// An authenticated TLS connection to this device is currently open.
    #[serde(default)]
    pub connected: bool,
}

impl DiscoveredDevice {
    pub fn from_cache(u: &UnknownDevice) -> Self {
        let addresses = match (&u.last_ip, u.last_msg_port, u.last_file_port) {
            (Some(ip), Some(m), Some(f)) => vec![DeviceAddress {
                ip: ip.clone(),
                msg_port: m,
                file_port: f,
                source: "cached".into(),
                last_seen_ms: u.last_seen_ms.max(0) as u64,
            }],
            _ => vec![],
        };
        Self {
            device_id: u.device_id.to_hex(),
            fingerprint: u.device_id.fingerprint(),
            display_name: u.claimed_name.clone().unwrap_or_default(),
            employee_id: u.claimed_employee.clone(),
            org_id: None,
            addresses,
            first_seen_ms: u.first_seen_ms.max(0) as u64,
            last_seen_ms: u.last_seen_ms.max(0) as u64,
            seen_count: u.seen_count,
            last_kind: None,
            relayed_by: None,
            received_on: None,
            proto_version: None,
            trust: DeviceTrust::Unauthorized,
            online: false,
            connected: false,
        }
    }

    pub fn from_candidate(c: &Candidate) -> Self {
        let mut d = Self {
            device_id: c.device_id.to_hex(),
            fingerprint: c.device_id.fingerprint(),
            display_name: String::new(),
            employee_id: None,
            org_id: None,
            addresses: vec![],
            first_seen_ms: c.received_ms,
            last_seen_ms: c.received_ms,
            seen_count: 0,
            last_kind: None,
            relayed_by: None,
            received_on: None,
            proto_version: None,
            trust: DeviceTrust::Unauthorized,
            online: true,
            connected: false,
        };
        d.merge(c);
        d
    }

    /// Fold a new sighting into this entry.
    pub fn merge(&mut self, c: &Candidate) {
        self.seen_count += 1;
        self.last_seen_ms = c.received_ms;
        self.last_kind = Some(c.kind);
        self.relayed_by = c.relayed_by.map(|d| d.to_hex());
        self.received_on = c.received_on.clone();
        self.proto_version = Some(c.proto_version);
        self.online = true;
        if !c.display_name.is_empty() {
            self.display_name = c.display_name.clone();
        }
        if c.employee_id.is_some() {
            self.employee_id = c.employee_id.as_ref().map(|e| e.to_string());
        }
        if !c.org_id.is_zero() {
            self.org_id = Some(c.org_id.to_hex());
        }
        // Probes carry no file port; keep a previously known one.
        let file_port = if c.file_port == 0 {
            self.addresses
                .iter()
                .find(|a| a.ip == c.ip.to_string())
                .map(|a| a.file_port)
                .unwrap_or(0)
        } else {
            c.file_port
        };
        let source = match c.source {
            CandidateSource::Direct => "direct",
            CandidateSource::Relayed => "relayed",
        };
        let ip = c.ip.to_string();
        match self
            .addresses
            .iter_mut()
            .find(|a| a.ip == ip && a.msg_port == c.msg_port)
        {
            Some(a) => {
                a.file_port = file_port;
                a.source = source.into();
                a.last_seen_ms = c.received_ms;
            }
            None => self.addresses.push(DeviceAddress {
                ip,
                msg_port: c.msg_port,
                file_port,
                source: source.into(),
                last_seen_ms: c.received_ms,
            }),
        }
        self.addresses
            .sort_by_key(|a| std::cmp::Reverse(a.last_seen_ms));
    }

    pub fn id(&self) -> Option<DeviceId> {
        DeviceId::from_hex(&self.device_id).ok()
    }
}
