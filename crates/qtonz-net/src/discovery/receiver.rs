//! Pure packet validation and classification (`docs/03` §3.2). No I/O here, so the
//! rules are unit-testable; the engine performs the resulting actions.

use qtonz_identity::{verify_announce, verify_probe};
use qtonz_proto::consts::PROTOCOL_VERSION;
use qtonz_proto::discovery::{Announce, Probe, QdpPacket};
use qtonz_proto::{DeviceId, EmployeeId, OrgId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PacketKind {
    Announce,
    Probe,
    Reply,
    Relay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    Malformed,
    ForeignOrg,
    BadSignature,
    OwnEcho,
    Duplicate,
    RateLimited,
    IncompatibleVersion,
}

/// What the receiver knows about itself.
pub struct Context {
    pub our_device_id: DeviceId,
    pub our_org: OrgId,
    pub reply_to_announce: bool,
}

/// Fields extracted from a valid packet about the *other* device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub kind: PacketKind,
    pub device_id: DeviceId,
    pub pubkey: Vec<u8>,
    pub org_id: OrgId,
    pub employee_id: Option<EmployeeId>,
    pub display_name: String,
    /// Address the device can be reached at. For relayed packets this is the
    /// *inner* device's address as carried in the announce, not the relay's.
    pub ip: Ipv4Addr,
    pub msg_port: u16,
    pub file_port: u16,
    pub proto_version: u16,
    pub boot_id: u64,
    pub nonce: u64,
    pub relayed_by: Option<DeviceId>,
    /// Send an `AnnounceReply` back to the sender.
    pub reply: bool,
    /// Announce body to re-broadcast on other subnets (relay candidates).
    pub relay: Option<Announce>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Seen(Box<Seen>),
    OwnEcho {
        kind: PacketKind,
    },
    Drop {
        kind: Option<PacketKind>,
        reason: DropReason,
    },
}

/// Does a packet's org belong to us? Unenrolled devices (`ZERO`) and enrolled devices
/// must still be able to find each other for enrollment (doc 05 §4), so `ZERO` is
/// accepted on both sides; two different non-zero organizations never mix.
pub fn org_matches(ours: &OrgId, theirs: &OrgId) -> bool {
    ours.is_zero() || theirs.is_zero() || ours == theirs
}

/// Classify a datagram received from `src_ip`.
pub fn classify(buf: &[u8], src_ip: Ipv4Addr, ctx: &Context) -> Verdict {
    let pkt = match QdpPacket::decode(buf) {
        Ok(p) => p,
        Err(_) => {
            return Verdict::Drop {
                kind: None,
                reason: DropReason::Malformed,
            }
        }
    };
    match pkt {
        QdpPacket::Announce(a) => announce(a, src_ip, PacketKind::Announce, None, ctx),
        QdpPacket::AnnounceReply(a) => announce(a, src_ip, PacketKind::Reply, None, ctx),
        QdpPacket::Relay(r) => {
            if r.relayed_by == ctx.our_device_id {
                return Verdict::OwnEcho {
                    kind: PacketKind::Relay,
                };
            }
            if !org_matches(&ctx.our_org, &r.org_id) {
                return Verdict::Drop {
                    kind: Some(PacketKind::Relay),
                    reason: DropReason::ForeignOrg,
                };
            }
            // The relay tells us where it received the announce from; that is the
            // address the original device can be reached at (routed unicast).
            let _ = src_ip;
            announce(
                r.inner,
                r.origin_ip,
                PacketKind::Relay,
                Some(r.relayed_by),
                ctx,
            )
        }
        QdpPacket::Probe(p) => probe(p, ctx),
    }
}

fn announce(
    a: Announce,
    src_ip: Ipv4Addr,
    kind: PacketKind,
    relayed_by: Option<DeviceId>,
    ctx: &Context,
) -> Verdict {
    if a.device_id == ctx.our_device_id {
        return Verdict::OwnEcho { kind };
    }
    if !org_matches(&ctx.our_org, &a.org_id) {
        return Verdict::Drop {
            kind: Some(kind),
            reason: DropReason::ForeignOrg,
        };
    }
    if a.proto_version != PROTOCOL_VERSION {
        return Verdict::Drop {
            kind: Some(kind),
            reason: DropReason::IncompatibleVersion,
        };
    }
    if verify_announce(&a).is_err() {
        return Verdict::Drop {
            kind: Some(kind),
            reason: DropReason::BadSignature,
        };
    }
    let reply = kind == PacketKind::Announce && ctx.reply_to_announce;
    let relay = if kind == PacketKind::Announce {
        Some(a.clone())
    } else {
        None
    };
    Verdict::Seen(Box::new(Seen {
        kind,
        device_id: a.device_id,
        pubkey: a.pubkey,
        org_id: a.org_id,
        employee_id: a.employee_id,
        display_name: a.display_name,
        ip: src_ip,
        msg_port: a.msg_port,
        file_port: a.file_port,
        proto_version: a.proto_version,
        boot_id: a.boot_id,
        nonce: a.nonce,
        relayed_by,
        reply,
        relay,
    }))
}

fn probe(p: Probe, ctx: &Context) -> Verdict {
    if p.device_id == ctx.our_device_id {
        return Verdict::OwnEcho {
            kind: PacketKind::Probe,
        };
    }
    if !org_matches(&ctx.our_org, &p.org_id) {
        return Verdict::Drop {
            kind: Some(PacketKind::Probe),
            reason: DropReason::ForeignOrg,
        };
    }
    if verify_probe(&p).is_err() {
        return Verdict::Drop {
            kind: Some(PacketKind::Probe),
            reason: DropReason::BadSignature,
        };
    }
    // A probe tells us only that a device with this key exists at the source; it
    // carries no display name or file port. We still surface it so the UI can list
    // the device, and we always reply.
    Verdict::Seen(Box::new(Seen {
        kind: PacketKind::Probe,
        device_id: p.device_id,
        pubkey: p.pubkey,
        org_id: p.org_id,
        employee_id: None,
        display_name: String::new(),
        ip: Ipv4Addr::UNSPECIFIED, // filled from the socket source by the engine
        msg_port: p.msg_port,
        file_port: 0,
        proto_version: PROTOCOL_VERSION,
        boot_id: 0,
        nonce: p.nonce,
        relayed_by: None,
        reply: true,
        relay: None,
    }))
}

/// Per-source-IP limiter: at most `max_per_window` packets per `window`.
pub struct RateLimiter {
    window: Duration,
    max_per_window: u32,
    buckets: HashMap<Ipv4Addr, (Instant, u32)>,
    last_prune: Instant,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(Duration::from_secs(1), 20)
    }
}

impl RateLimiter {
    pub fn new(window: Duration, max_per_window: u32) -> Self {
        Self {
            window,
            max_per_window,
            buckets: HashMap::new(),
            last_prune: Instant::now(),
        }
    }

    /// Returns `true` if the packet may be processed.
    pub fn allow(&mut self, ip: Ipv4Addr, now: Instant) -> bool {
        if now.duration_since(self.last_prune) > self.window * 10 {
            let w = self.window;
            self.buckets
                .retain(|_, (start, _)| now.duration_since(*start) < w * 10);
            self.last_prune = now;
        }
        let entry = self.buckets.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= self.window {
            *entry = (now, 0);
        }
        entry.1 += 1;
        entry.1 <= self.max_per_window
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qtonz_identity::DeviceKey;
    use qtonz_proto::discovery::Relay;

    fn ctx(key: &DeviceKey, org: OrgId) -> Context {
        Context {
            our_device_id: key.device_id(),
            our_org: org,
            reply_to_announce: true,
        }
    }

    fn announce_from(key: &DeviceKey, org: OrgId) -> Announce {
        let mut a = Announce {
            org_id: org,
            device_id: key.device_id(),
            pubkey: key.public_key_bytes().to_vec(),
            employee_id: Some(EmployeeId::new("QT-7")),
            display_name: "Other PC".into(),
            msg_port: 37021,
            file_port: 37022,
            proto_version: PROTOCOL_VERSION,
            boot_id: 42,
            ts_ms: 1,
            nonce: 99,
            sig: vec![],
        };
        a.sig = key.sign(&a.signing_bytes().unwrap()).to_vec();
        a
    }

    #[test]
    fn valid_announce_is_seen_with_reply_and_relay() {
        let me = DeviceKey::generate();
        let them = DeviceKey::generate();
        let bytes = QdpPacket::Announce(announce_from(&them, OrgId::ZERO))
            .encode()
            .unwrap();
        match classify(&bytes, Ipv4Addr::new(10, 0, 0, 9), &ctx(&me, OrgId::ZERO)) {
            Verdict::Seen(s) => {
                assert_eq!(s.device_id, them.device_id());
                assert_eq!(s.ip, Ipv4Addr::new(10, 0, 0, 9));
                assert!(s.reply);
                assert!(s.relay.is_some());
                assert_eq!(s.display_name, "Other PC");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn own_packets_are_echoes_and_garbage_is_malformed() {
        let me = DeviceKey::generate();
        let bytes = QdpPacket::Announce(announce_from(&me, OrgId::ZERO))
            .encode()
            .unwrap();
        assert_eq!(
            classify(&bytes, Ipv4Addr::LOCALHOST, &ctx(&me, OrgId::ZERO)),
            Verdict::OwnEcho {
                kind: PacketKind::Announce
            }
        );
        assert!(matches!(
            classify(b"nonsense", Ipv4Addr::LOCALHOST, &ctx(&me, OrgId::ZERO)),
            Verdict::Drop {
                reason: DropReason::Malformed,
                ..
            }
        ));
    }

    #[test]
    fn tampered_or_wrong_org_or_wrong_version_is_dropped() {
        let me = DeviceKey::generate();
        let them = DeviceKey::generate();
        let mut a = announce_from(&them, OrgId::ZERO);
        a.display_name = "changed".into();
        let bytes = QdpPacket::Announce(a).encode().unwrap();
        assert!(matches!(
            classify(&bytes, Ipv4Addr::LOCALHOST, &ctx(&me, OrgId::ZERO)),
            Verdict::Drop {
                reason: DropReason::BadSignature,
                ..
            }
        ));

        let bytes = QdpPacket::Announce(announce_from(&them, OrgId::from_bytes([1; 32])))
            .encode()
            .unwrap();
        assert!(matches!(
            classify(
                &bytes,
                Ipv4Addr::LOCALHOST,
                &ctx(&me, OrgId::from_bytes([2; 32]))
            ),
            Verdict::Drop {
                reason: DropReason::ForeignOrg,
                ..
            }
        ));
        // Unenrolled receiver accepts any org; enrolled receiver accepts unenrolled senders.
        assert!(matches!(
            classify(&bytes, Ipv4Addr::LOCALHOST, &ctx(&me, OrgId::ZERO)),
            Verdict::Seen(_)
        ));
        let bytes = QdpPacket::Announce(announce_from(&them, OrgId::ZERO))
            .encode()
            .unwrap();
        assert!(matches!(
            classify(
                &bytes,
                Ipv4Addr::LOCALHOST,
                &ctx(&me, OrgId::from_bytes([2; 32]))
            ),
            Verdict::Seen(_)
        ));

        // An older build (for example version 1, before broadcasts) and a newer one
        // are both ignored: devices with different versions do not connect.
        for other in [PROTOCOL_VERSION - 1, PROTOCOL_VERSION + 1] {
            let mut a = announce_from(&them, OrgId::ZERO);
            a.proto_version = other;
            a.sig = them.sign(&a.signing_bytes().unwrap()).to_vec();
            let bytes = QdpPacket::Announce(a).encode().unwrap();
            assert!(matches!(
                classify(&bytes, Ipv4Addr::LOCALHOST, &ctx(&me, OrgId::ZERO)),
                Verdict::Drop {
                    reason: DropReason::IncompatibleVersion,
                    ..
                }
            ));
        }
    }

    #[test]
    fn reply_and_relay_packets_do_not_trigger_replies() {
        let me = DeviceKey::generate();
        let them = DeviceKey::generate();
        let relay = DeviceKey::generate();
        let bytes = QdpPacket::AnnounceReply(announce_from(&them, OrgId::ZERO))
            .encode()
            .unwrap();
        match classify(&bytes, Ipv4Addr::LOCALHOST, &ctx(&me, OrgId::ZERO)) {
            Verdict::Seen(s) => {
                assert!(!s.reply);
                assert!(s.relay.is_none());
                assert_eq!(s.kind, PacketKind::Reply);
            }
            other => panic!("unexpected {other:?}"),
        }
        let bytes = QdpPacket::Relay(Relay {
            org_id: OrgId::ZERO,
            relayed_by: relay.device_id(),
            origin_ip: Ipv4Addr::new(10, 0, 0, 9),
            inner: announce_from(&them, OrgId::ZERO),
        })
        .encode()
        .unwrap();
        match classify(&bytes, Ipv4Addr::new(10, 0, 1, 1), &ctx(&me, OrgId::ZERO)) {
            Verdict::Seen(s) => {
                assert_eq!(s.kind, PacketKind::Relay);
                assert_eq!(s.ip, Ipv4Addr::new(10, 0, 0, 9), "origin, not the relay");
                assert_eq!(s.relayed_by, Some(relay.device_id()));
                assert!(!s.reply);
                assert!(s.relay.is_none(), "relays are never re-relayed");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn probe_is_seen_and_always_replied() {
        let me = DeviceKey::generate();
        let them = DeviceKey::generate();
        let mut p = Probe {
            org_id: OrgId::ZERO,
            device_id: them.device_id(),
            pubkey: them.public_key_bytes().to_vec(),
            msg_port: 37021,
            nonce: 5,
            sig: vec![],
        };
        p.sig = them.sign(&p.signing_bytes().unwrap()).to_vec();
        let bytes = QdpPacket::Probe(p).encode().unwrap();
        match classify(&bytes, Ipv4Addr::LOCALHOST, &ctx(&me, OrgId::ZERO)) {
            Verdict::Seen(s) => {
                assert!(s.reply);
                assert_eq!(s.kind, PacketKind::Probe);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn rate_limiter_caps_per_window() {
        let mut rl = RateLimiter::new(Duration::from_secs(1), 3);
        let t0 = Instant::now();
        let ip = Ipv4Addr::new(10, 0, 0, 1);
        assert!(rl.allow(ip, t0));
        assert!(rl.allow(ip, t0));
        assert!(rl.allow(ip, t0));
        assert!(!rl.allow(ip, t0));
        assert!(rl.allow(Ipv4Addr::new(10, 0, 0, 2), t0)); // other IP unaffected
        assert!(rl.allow(ip, t0 + Duration::from_millis(1100))); // window rolled
    }
}
