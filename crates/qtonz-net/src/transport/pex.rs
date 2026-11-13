//! Peer-exchange helpers (`docs/02` §10, `docs/03` §5.4).
//!
//! PEX never introduces trust. Entries we *send* describe devices we heard from
//! directly within the last ten minutes; entries we *receive* become unicast probe
//! targets, and only a signed probe reply makes a device appear in the list.

use qtonz_proto::peers::{PeerAddr, PeerEntry, PeerSource, Peers};
use qtonz_proto::DeviceId;
use std::net::{Ipv4Addr, SocketAddrV4};

/// How old a direct sighting may be to still be shared.
pub const SHARE_WINDOW_MS: u64 = 10 * 60 * 1000;
/// Upper bound on entries per frame (keeps the frame small).
pub const MAX_ENTRIES: usize = 500;

/// Minimal description of a device we can share.
#[derive(Clone, Debug)]
pub struct Shareable {
    pub device_id: DeviceId,
    pub employee_id: Option<String>,
    pub ip: Ipv4Addr,
    pub msg_port: u16,
    pub file_port: u16,
    pub last_seen_ms: u64,
    pub direct: bool,
}

/// Build the `PEERS` frame from what we know. `now_ms` filters stale entries.
pub fn build(known: &[Shareable], now_ms: u64) -> Peers {
    let mut entries: Vec<PeerEntry> = known
        .iter()
        .filter(|d| now_ms.saturating_sub(d.last_seen_ms) <= SHARE_WINDOW_MS)
        .map(|d| PeerEntry {
            device_id: d.device_id,
            employee_id: d.employee_id.clone().map(qtonz_proto::EmployeeId::new),
            addrs: vec![PeerAddr {
                ip: d.ip,
                msg_port: d.msg_port,
                file_port: d.file_port,
            }],
            last_seen_ms: d.last_seen_ms,
            source: if d.direct {
                PeerSource::Direct
            } else {
                PeerSource::Relayed
            },
        })
        .collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.last_seen_ms));
    entries.truncate(MAX_ENTRIES);
    Peers { entries }
}

/// Unicast discovery targets derived from received entries (excluding ourselves and
/// private/invalid addresses). `discovery_port` is ours: an organization uses one port.
pub fn probe_targets(peers: &Peers, ours: DeviceId, discovery_port: u16) -> Vec<SocketAddrV4> {
    let mut out = Vec::new();
    for e in peers.entries.iter().filter(|e| e.device_id != ours) {
        for a in &e.addrs {
            if a.ip.is_unspecified()
                || a.ip.is_loopback()
                || a.ip.is_broadcast()
                || a.ip.is_multicast()
            {
                continue;
            }
            let t = SocketAddrV4::new(a.ip, discovery_port);
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_filters_stale_and_sorts_newest_first() {
        let d = |n: u8, seen: u64| Shareable {
            device_id: DeviceId::from_bytes([n; 32]),
            employee_id: None,
            ip: Ipv4Addr::new(10, 0, 0, n),
            msg_port: 37021,
            file_port: 37022,
            last_seen_ms: seen,
            direct: true,
        };
        let now = 1_000_000;
        let p = build(
            &[d(1, now - 1000), d(2, now - SHARE_WINDOW_MS - 1), d(3, now)],
            now,
        );
        let ids: Vec<u8> = p.entries.iter().map(|e| e.device_id.0[0]).collect();
        assert_eq!(ids, vec![3, 1]);
    }

    #[test]
    fn probe_targets_skip_self_and_bad_addresses() {
        let me = DeviceId::from_bytes([9; 32]);
        let mk = |id: u8, ip: [u8; 4]| PeerEntry {
            device_id: DeviceId::from_bytes([id; 32]),
            employee_id: None,
            addrs: vec![PeerAddr {
                ip: Ipv4Addr::from(ip),
                msg_port: 37021,
                file_port: 37022,
            }],
            last_seen_ms: 1,
            source: PeerSource::Direct,
        };
        let peers = Peers {
            entries: vec![
                mk(9, [10, 0, 0, 9]), // ourselves
                mk(1, [10, 0, 0, 1]),
                mk(1, [10, 0, 0, 1]),        // duplicate
                mk(2, [127, 0, 0, 1]),       // loopback
                mk(3, [255, 255, 255, 255]), // broadcast
                mk(4, [0, 0, 0, 0]),         // unspecified
            ],
        };
        let t = probe_targets(&peers, me, 37020);
        assert_eq!(
            t,
            vec![SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 37020)]
        );
    }
}
