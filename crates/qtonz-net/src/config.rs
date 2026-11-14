//! Discovery / networking configuration (`docs/03-discovery-and-multi-vlan.md` §9).
//!
//! These structs are persisted as the `discovery` section of `config.json` and are
//! exposed to the UI unchanged (TypeScript bindings via `ts-rs`).

use ipnet::Ipv4Net;
use qtonz_proto::consts::*;
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InterfaceMode {
    /// Use every up Ethernet/Wi-Fi interface (minus `disabled`).
    #[default]
    Auto,
    /// Use only the interfaces listed in `enabled`.
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct InterfaceSelection {
    pub mode: InterfaceMode,
    /// Also consider virtual adapters (Hyper-V, VirtualBox, WSL, VPN tunnels).
    pub include_virtual: bool,
    /// Interface names excluded in `Auto` mode.
    pub disabled: Vec<String>,
    /// Interface names included in `Manual` mode.
    pub enabled: Vec<String>,
}

impl Default for InterfaceSelection {
    fn default() -> Self {
        Self {
            mode: InterfaceMode::Auto,
            include_virtual: false,
            disabled: vec![],
            enabled: vec![],
        }
    }
}

/// A subnet whose directed-broadcast address we also announce to (multi-VLAN).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastTarget {
    pub label: String,
    /// CIDR, e.g. `192.168.20.0/24`.
    pub network: String,
    /// Directed broadcast address, e.g. `192.168.20.255`.
    #[ts(type = "string")]
    pub broadcast: Ipv4Addr,
    pub enabled: bool,
}

impl BroadcastTarget {
    pub fn parse_network(&self) -> Option<Ipv4Net> {
        self.network.trim().parse().ok()
    }
}

/// A peer entered by hand (IP or hostname).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct ManualPeer {
    pub label: String,
    pub host: String,
    pub msg_port: u16,
    pub file_port: u16,
    /// UDP port the peer listens on for discovery probes; `None` = same as ours.
    #[serde(default)]
    pub discovery_port: Option<u16>,
    pub enabled: bool,
}

impl Default for ManualPeer {
    fn default() -> Self {
        Self {
            label: String::new(),
            host: String::new(),
            msg_port: DEFAULT_MESSAGING_PORT,
            file_port: DEFAULT_FILE_PORT,
            discovery_port: None,
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct DiscoveryConfig {
    pub auto_discovery: bool,
    pub udp_broadcast: bool,
    pub reply_to_announce: bool,
    pub manual_discovery: bool,
    pub relay_enabled: bool,
    pub discovery_port: u16,
    pub messaging_port: u16,
    pub file_port: u16,
    #[ts(type = "number")]
    pub interval_secs: u64,
    pub interfaces: InterfaceSelection,
    pub broadcast_targets: Vec<BroadcastTarget>,
    pub manual_peers: Vec<ManualPeer>,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            auto_discovery: true,
            udp_broadcast: true,
            reply_to_announce: true,
            manual_discovery: true,
            relay_enabled: true,
            discovery_port: DEFAULT_DISCOVERY_PORT,
            messaging_port: DEFAULT_MESSAGING_PORT,
            file_port: DEFAULT_FILE_PORT,
            interval_secs: DEFAULT_DISCOVERY_INTERVAL_SECS,
            interfaces: InterfaceSelection::default(),
            broadcast_targets: default_broadcast_targets(),
            manual_peers: vec![],
        }
    }
}

/// The office networks every new installation announces itself to, besides the
/// network it is plugged into. Each is a /24 reached by directed broadcast, so the
/// routers between the networks must forward it (see `docs/ops/router-udp-relay.md`).
/// Users can switch any of them off or remove them in Network settings.
pub const DEFAULT_BROADCAST_NETWORKS: [[u8; 3]; 7] = [
    [192, 168, 2],
    [192, 168, 5],
    [10, 5, 50],
    [192, 168, 40],
    [192, 168, 50],
    [192, 168, 60],
    [192, 168, 70],
];

pub fn default_broadcast_targets() -> Vec<BroadcastTarget> {
    DEFAULT_BROADCAST_NETWORKS
        .iter()
        .map(|[a, b, c]| BroadcastTarget {
            label: format!("Office {a}.{b}.{c}.x"),
            network: format!("{a}.{b}.{c}.0/24"),
            broadcast: Ipv4Addr::new(*a, *b, *c, 255),
            enabled: true,
        })
        .collect()
}

/// One validation problem, addressed to a specific field so the UI can highlight it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConfigIssue {
    pub field: String,
    pub message: String,
}

impl DiscoveryConfig {
    /// Validate; returns every problem found (empty = valid).
    pub fn validate(&self) -> Vec<ConfigIssue> {
        let mut issues = Vec::new();
        let issue = |issues: &mut Vec<ConfigIssue>, field: &str, msg: String| {
            issues.push(ConfigIssue {
                field: field.to_string(),
                message: msg,
            })
        };

        for (field, port) in [
            ("discovery_port", self.discovery_port),
            ("messaging_port", self.messaging_port),
            ("file_port", self.file_port),
        ] {
            if port < 1024 {
                issue(
                    &mut issues,
                    field,
                    format!("port {port} is privileged; use 1024–65535"),
                );
            }
        }
        if self.messaging_port == self.file_port {
            issue(
                &mut issues,
                "file_port",
                "messaging and file ports must differ".into(),
            );
        }

        let (lo, hi) = DISCOVERY_INTERVAL_RANGE_SECS;
        if self.interval_secs < lo || self.interval_secs > hi {
            issue(
                &mut issues,
                "interval_secs",
                format!("discovery interval must be between {lo} and {hi} seconds"),
            );
        }

        for (i, t) in self.broadcast_targets.iter().enumerate() {
            let field = format!("broadcast_targets[{i}]");
            match t.parse_network() {
                None => issue(
                    &mut issues,
                    &field,
                    format!("'{}' is not a valid CIDR", t.network),
                ),
                Some(net) => {
                    if net.prefix_len() > 30 {
                        issue(&mut issues, &field, "prefix must be /30 or wider".into());
                    } else if net.broadcast() != t.broadcast {
                        issue(
                            &mut issues,
                            &field,
                            format!(
                                "broadcast {} does not match network {} (expected {})",
                                t.broadcast,
                                t.network,
                                net.broadcast()
                            ),
                        );
                    }
                }
            }
        }

        for (i, p) in self.manual_peers.iter().enumerate() {
            let field = format!("manual_peers[{i}]");
            if p.host.trim().is_empty() {
                issue(&mut issues, &field, "host is empty".into());
            }
            if p.msg_port < 1024 || p.file_port < 1024 || p.discovery_port.is_some_and(|d| d < 1024)
            {
                issue(&mut issues, &field, "ports must be 1024–65535".into());
            }
        }
        issues
    }

    pub fn is_valid(&self) -> bool {
        self.validate().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_valid_and_uses_spec_ports() {
        let c = DiscoveryConfig::default();
        assert!(c.is_valid());
        assert_eq!(
            (c.discovery_port, c.messaging_port, c.file_port),
            (37020, 37021, 37022)
        );
        assert_eq!(c.interval_secs, 10);
    }

    #[test]
    fn broadcast_target_mismatch_is_reported() {
        let mut c = DiscoveryConfig::default();
        let last = c.broadcast_targets.len();
        c.broadcast_targets.push(BroadcastTarget {
            label: "VLAN 20".into(),
            network: "192.168.20.0/24".into(),
            broadcast: "192.168.20.254".parse().unwrap(),
            enabled: true,
        });
        let issues = c.validate();
        assert_eq!(issues.len(), 1);
        assert!(issues[0].message.contains("expected 192.168.20.255"));
        c.broadcast_targets[last].broadcast = "192.168.20.255".parse().unwrap();
        assert!(c.is_valid());
    }

    #[test]
    fn default_broadcast_targets_are_valid_directed_broadcasts() {
        let c = DiscoveryConfig::default();
        assert!(c.is_valid(), "{:?}", c.validate());
        let addrs: Vec<String> = c
            .broadcast_targets
            .iter()
            .map(|t| t.broadcast.to_string())
            .collect();
        assert_eq!(
            addrs,
            vec![
                "192.168.2.255",
                "192.168.5.255",
                "10.5.50.255",
                "192.168.40.255",
                "192.168.50.255",
                "192.168.60.255",
                "192.168.70.255"
            ]
        );
        assert!(c.broadcast_targets.iter().all(|t| t.enabled));
    }

    #[test]
    fn bad_ports_and_interval_are_reported() {
        let c = DiscoveryConfig {
            messaging_port: 80,
            file_port: 80,
            interval_secs: 1,
            ..DiscoveryConfig::default()
        };
        let fields: Vec<_> = c.validate().into_iter().map(|i| i.field).collect();
        assert!(fields.contains(&"messaging_port".to_string()));
        assert!(fields.contains(&"file_port".to_string()));
        assert!(fields.contains(&"interval_secs".to_string()));
    }

    #[test]
    fn config_roundtrips_json_with_missing_fields_defaulted() {
        let json = r#"{"discovery_port": 47020, "broadcast_targets": []}"#;
        let c: DiscoveryConfig = serde_json::from_str(json).unwrap();
        assert_eq!(c.discovery_port, 47020);
        assert_eq!(c.messaging_port, DEFAULT_MESSAGING_PORT);
        assert!(c.auto_discovery);
        let back: DiscoveryConfig =
            serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
