//! Announce schedule and target-set construction (`docs/03` §3.3).

use crate::config::DiscoveryConfig;
use crate::ifaces::NetInterface;
use ipnet::Ipv4Net;
use qtonz_proto::consts::DISCOVERY_BURST_OFFSETS_SECS;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Duration;

/// One destination for an announce/probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub label: String,
    pub addr: SocketAddrV4,
    /// Subnet the target covers (for attributing replies in the broadcast test).
    pub net: Option<Ipv4Net>,
    /// Send via this interface's socket (limited broadcast must leave the right NIC).
    pub via_iface: Option<String>,
    pub kind: TargetKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    /// Directed broadcast of a local interface's subnet.
    LocalSubnet,
    /// 255.255.255.255 on a specific interface.
    Limited,
    /// Administrator-configured broadcast address of another subnet.
    Configured,
    /// Unicast (manual peer or cached address).
    Unicast,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetKind::LocalSubnet => "local_subnet",
            TargetKind::Limited => "limited",
            TargetKind::Configured => "configured",
            TargetKind::Unicast => "unicast",
        }
    }
}

/// Which targets a reply from `ip` should be credited to: the most specific match
/// (unicast or a subnet); the limited broadcast only when nothing else matches.
pub fn attribute(targets: &[Target], ip: Ipv4Addr) -> Vec<&Target> {
    let specific: Vec<&Target> = targets
        .iter()
        .filter(|t| t.kind != TargetKind::Limited && t.contains(ip))
        .collect();
    if !specific.is_empty() {
        return specific;
    }
    targets
        .iter()
        .filter(|t| t.kind == TargetKind::Limited)
        .collect()
}

impl Target {
    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        match (self.kind, self.net) {
            (TargetKind::Unicast, _) => *self.addr.ip() == ip,
            (_, Some(n)) => n.contains(&ip),
            (TargetKind::Limited, None) => true,
            _ => false,
        }
    }
}

/// Build the deduplicated target set for one send round.
///
/// Order: local subnet broadcasts, limited broadcasts, configured targets, unicast.
pub fn build_targets(
    cfg: &DiscoveryConfig,
    ifaces: &[NetInterface],
    unicast: &[SocketAddrV4],
) -> Vec<Target> {
    let port = cfg.discovery_port;
    let mut out: Vec<Target> = Vec::new();
    let mut push = |t: Target| {
        if !out
            .iter()
            .any(|x| x.addr == t.addr && x.via_iface == t.via_iface)
        {
            out.push(t);
        }
    };

    if cfg.auto_discovery && cfg.udp_broadcast {
        for i in ifaces.iter().filter(|i| i.eligible) {
            if let (Some(ip), Some(prefix), Some(bc)) = (i.ipv4, i.prefix_len, i.broadcast) {
                push(Target {
                    label: i.friendly_name.clone(),
                    addr: SocketAddrV4::new(bc, port),
                    net: Ipv4Net::new(ip, prefix).ok(),
                    via_iface: Some(i.name.clone()),
                    kind: TargetKind::LocalSubnet,
                });
                push(Target {
                    label: format!("{} (limited)", i.friendly_name),
                    addr: SocketAddrV4::new(Ipv4Addr::BROADCAST, port),
                    net: None,
                    via_iface: Some(i.name.clone()),
                    kind: TargetKind::Limited,
                });
            }
        }
        for t in cfg.broadcast_targets.iter().filter(|t| t.enabled) {
            push(Target {
                label: t.label.clone(),
                addr: SocketAddrV4::new(t.broadcast, port),
                net: t.parse_network(),
                via_iface: None,
                kind: TargetKind::Configured,
            });
        }
    }
    if cfg.manual_discovery {
        for a in unicast {
            push(Target {
                label: a.to_string(),
                addr: *a,
                net: None,
                via_iface: None,
                kind: TargetKind::Unicast,
            });
        }
    }
    out
}

/// Interval with ±15 % jitter so many devices never synchronize their announces.
pub fn jittered(interval_secs: u64) -> Duration {
    let base = interval_secs.max(1) as f64;
    let factor = 0.85 + rand::random::<f64>() * 0.30;
    Duration::from_secs_f64(base * factor)
}

/// Offsets of the start-up burst.
pub fn burst_offsets() -> Vec<Duration> {
    DISCOVERY_BURST_OFFSETS_SECS
        .iter()
        .map(|s| Duration::from_secs(*s))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BroadcastTarget;
    use crate::ifaces::{broadcast_for, netmask_for, IfaceKind};

    fn iface(name: &str, ip: [u8; 4], prefix: u8, eligible: bool) -> NetInterface {
        let ip = Ipv4Addr::from(ip);
        NetInterface {
            index: 1,
            name: name.into(),
            friendly_name: name.into(),
            kind: IfaceKind::Ethernet,
            mac: None,
            ipv4: Some(ip),
            prefix_len: Some(prefix),
            netmask: Some(netmask_for(prefix)),
            broadcast: Some(broadcast_for(ip, prefix)),
            gateway: None,
            is_up: true,
            is_default: false,
            eligible,
            ineligible_reason: None,
        }
    }

    #[test]
    fn targets_cover_all_layers_and_dedupe() {
        let cfg = DiscoveryConfig {
            broadcast_targets: vec![
                BroadcastTarget {
                    label: "VLAN 20".into(),
                    network: "192.168.20.0/24".into(),
                    broadcast: Ipv4Addr::new(192, 168, 20, 255),
                    enabled: true,
                },
                BroadcastTarget {
                    label: "disabled".into(),
                    network: "192.168.30.0/24".into(),
                    broadcast: Ipv4Addr::new(192, 168, 30, 255),
                    enabled: false,
                },
            ],
            ..DiscoveryConfig::default()
        };
        let ifaces = vec![
            iface("eth0", [192, 168, 10, 5], 24, true),
            iface("virt", [172, 17, 0, 1], 16, false),
        ];
        let unicast = vec![
            SocketAddrV4::new(Ipv4Addr::new(192, 168, 20, 15), 37020),
            SocketAddrV4::new(Ipv4Addr::new(192, 168, 20, 15), 37020), // duplicate
        ];
        let t = build_targets(&cfg, &ifaces, &unicast);
        let addrs: Vec<String> = t.iter().map(|x| x.addr.to_string()).collect();
        assert_eq!(
            addrs,
            vec![
                "192.168.10.255:37020",
                "255.255.255.255:37020",
                "192.168.20.255:37020",
                "192.168.20.15:37020"
            ]
        );
        assert!(t[0].contains(Ipv4Addr::new(192, 168, 10, 200)));
        assert!(!t[0].contains(Ipv4Addr::new(192, 168, 20, 200)));
        assert!(t[2].contains(Ipv4Addr::new(192, 168, 20, 200)));
        assert!(t[3].contains(Ipv4Addr::new(192, 168, 20, 15)));

        // Attribution: subnet match beats limited broadcast; unicast + subnet both credited.
        let a = attribute(&t, Ipv4Addr::new(192, 168, 10, 200));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].kind, TargetKind::LocalSubnet);
        let a = attribute(&t, Ipv4Addr::new(192, 168, 20, 15));
        assert_eq!(a.len(), 2); // configured VLAN 20 target and the unicast entry
        let a = attribute(&t, Ipv4Addr::new(10, 9, 9, 9));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].kind, TargetKind::Limited);
    }

    #[test]
    fn toggles_remove_layers() {
        let ifaces = vec![iface("eth0", [10, 0, 0, 2], 24, true)];
        let unicast = vec![SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 9), 37020)];
        let mut cfg = DiscoveryConfig {
            udp_broadcast: false,
            ..DiscoveryConfig::default()
        };
        let t = build_targets(&cfg, &ifaces, &unicast);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].kind, TargetKind::Unicast);
        cfg.manual_discovery = false;
        assert!(build_targets(&cfg, &ifaces, &unicast).is_empty());
    }

    #[test]
    fn jitter_stays_within_bounds() {
        for _ in 0..100 {
            let d = jittered(10).as_secs_f64();
            assert!((8.5..=11.5).contains(&d), "{d}");
        }
        assert_eq!(
            burst_offsets(),
            vec![
                Duration::from_secs(0),
                Duration::from_secs(1),
                Duration::from_secs(3)
            ]
        );
    }
}
