//! Discovery counters for the Diagnostics page (`docs/03` §8, "Discovery packet status").

use super::receiver::{DropReason, PacketKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use ts_rs::TS;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PacketCounts {
    #[ts(type = "number")]
    pub announce: u64,
    #[ts(type = "number")]
    pub probe: u64,
    #[ts(type = "number")]
    pub reply: u64,
    #[ts(type = "number")]
    pub relay: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DropCounts {
    #[ts(type = "number")]
    pub malformed: u64,
    #[ts(type = "number")]
    pub foreign_org: u64,
    #[ts(type = "number")]
    pub bad_signature: u64,
    #[ts(type = "number")]
    pub own_echo: u64,
    #[ts(type = "number")]
    pub duplicate: u64,
    #[ts(type = "number")]
    pub rate_limited: u64,
    #[ts(type = "number")]
    pub incompatible_version: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct InterfaceStat {
    pub name: String,
    #[ts(type = "number")]
    pub rx: u64,
    #[ts(type = "number")]
    pub tx: u64,
    #[ts(type = "number")]
    pub last_rx_ms: u64,
    #[ts(type = "number")]
    pub last_tx_ms: u64,
}

/// Per-destination statistics (`docs/03` §5.2: "per-target last reply received").
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TargetStat {
    pub label: String,
    /// `ip:port` as sent to.
    pub target: String,
    pub kind: String,
    #[ts(type = "number")]
    pub sent: u64,
    #[ts(type = "number")]
    pub replies: u64,
    #[ts(type = "number")]
    pub last_sent_ms: u64,
    #[ts(type = "number")]
    pub last_reply_ms: u64,
}

/// Snapshot handed to the UI / CLI.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiscoveryStats {
    pub running: bool,
    pub port: u16,
    #[ts(type = "number")]
    pub started_ms: u64,
    pub sent: PacketCounts,
    pub received: PacketCounts,
    pub dropped: DropCounts,
    #[ts(type = "number")]
    pub last_tx_ms: u64,
    #[ts(type = "number")]
    pub last_rx_ms: u64,
    pub interfaces: Vec<InterfaceStat>,
    pub targets: Vec<TargetStat>,
}

#[derive(Default)]
pub struct Stats {
    running: AtomicBool,
    port: AtomicU64,
    started_ms: AtomicU64,
    sent: [AtomicU64; 4],
    received: [AtomicU64; 4],
    dropped: [AtomicU64; 7],
    last_tx_ms: AtomicU64,
    last_rx_ms: AtomicU64,
    per_iface: Mutex<BTreeMap<String, InterfaceStat>>,
    per_target: Mutex<BTreeMap<String, TargetStat>>,
}

fn kind_idx(k: PacketKind) -> usize {
    match k {
        PacketKind::Announce => 0,
        PacketKind::Probe => 1,
        PacketKind::Reply => 2,
        PacketKind::Relay => 3,
    }
}

fn drop_idx(r: DropReason) -> usize {
    match r {
        DropReason::Malformed => 0,
        DropReason::ForeignOrg => 1,
        DropReason::BadSignature => 2,
        DropReason::OwnEcho => 3,
        DropReason::Duplicate => 4,
        DropReason::RateLimited => 5,
        DropReason::IncompatibleVersion => 6,
    }
}

impl Stats {
    pub fn set_started(&self, now_ms: u64, port: u16) {
        self.running.store(true, Ordering::Relaxed);
        self.port.store(port as u64, Ordering::Relaxed);
        self.started_ms.store(now_ms, Ordering::Relaxed);
    }
    pub fn set_stopped(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
    pub fn inc_sent(&self, kind: PacketKind, iface: Option<&str>, now_ms: u64) {
        self.sent[kind_idx(kind)].fetch_add(1, Ordering::Relaxed);
        self.last_tx_ms.store(now_ms, Ordering::Relaxed);
        if let Some(name) = iface {
            let mut m = self.per_iface.lock().unwrap();
            let e = m.entry(name.to_string()).or_insert_with(|| InterfaceStat {
                name: name.to_string(),
                ..Default::default()
            });
            e.tx += 1;
            e.last_tx_ms = now_ms;
        }
    }
    pub fn inc_received(&self, kind: PacketKind, iface: Option<&str>, now_ms: u64) {
        self.received[kind_idx(kind)].fetch_add(1, Ordering::Relaxed);
        self.last_rx_ms.store(now_ms, Ordering::Relaxed);
        if let Some(name) = iface {
            let mut m = self.per_iface.lock().unwrap();
            let e = m.entry(name.to_string()).or_insert_with(|| InterfaceStat {
                name: name.to_string(),
                ..Default::default()
            });
            e.rx += 1;
            e.last_rx_ms = now_ms;
        }
    }
    pub fn inc_dropped(&self, reason: DropReason) {
        self.dropped[drop_idx(reason)].fetch_add(1, Ordering::Relaxed);
    }

    /// A packet was sent to a target.
    pub fn target_sent(&self, label: &str, target: &str, kind: &str, now_ms: u64) {
        let mut m = self.per_target.lock().unwrap();
        let e = m.entry(target.to_string()).or_insert_with(|| TargetStat {
            label: label.to_string(),
            target: target.to_string(),
            kind: kind.to_string(),
            ..Default::default()
        });
        e.label = label.to_string();
        e.sent += 1;
        e.last_sent_ms = now_ms;
    }

    /// A packet from a device inside the target's subnet arrived.
    pub fn target_reply(&self, target: &str, now_ms: u64) {
        if let Some(e) = self.per_target.lock().unwrap().get_mut(target) {
            e.replies += 1;
            e.last_reply_ms = now_ms;
        }
    }

    /// Drop stats for targets that are no longer configured.
    pub fn retain_targets(&self, keep: &[String]) {
        self.per_target
            .lock()
            .unwrap()
            .retain(|k, _| keep.contains(k));
    }

    pub fn snapshot(&self) -> DiscoveryStats {
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        DiscoveryStats {
            running: self.running.load(Ordering::Relaxed),
            port: self.port.load(Ordering::Relaxed) as u16,
            started_ms: g(&self.started_ms),
            sent: PacketCounts {
                announce: g(&self.sent[0]),
                probe: g(&self.sent[1]),
                reply: g(&self.sent[2]),
                relay: g(&self.sent[3]),
            },
            received: PacketCounts {
                announce: g(&self.received[0]),
                probe: g(&self.received[1]),
                reply: g(&self.received[2]),
                relay: g(&self.received[3]),
            },
            dropped: DropCounts {
                malformed: g(&self.dropped[0]),
                foreign_org: g(&self.dropped[1]),
                bad_signature: g(&self.dropped[2]),
                own_echo: g(&self.dropped[3]),
                duplicate: g(&self.dropped[4]),
                rate_limited: g(&self.dropped[5]),
                incompatible_version: g(&self.dropped[6]),
            },
            last_tx_ms: g(&self.last_tx_ms),
            last_rx_ms: g(&self.last_rx_ms),
            interfaces: self.per_iface.lock().unwrap().values().cloned().collect(),
            targets: self.per_target.lock().unwrap().values().cloned().collect(),
        }
    }
}
