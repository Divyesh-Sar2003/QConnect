//! Relay rule for multi-homed hosts (`docs/03` §5.4): an announce received on one
//! subnet is re-broadcast on every *other* eligible subnet of this host, once.

use crate::ifaces::NetInterface;
use ipnet::Ipv4Net;
use std::net::Ipv4Addr;

fn subnet_of(i: &NetInterface) -> Option<Ipv4Net> {
    Ipv4Net::new(i.ipv4?, i.prefix_len?).ok()
}

/// Eligible interfaces whose subnet does **not** contain `src`, i.e. where the
/// original sender's broadcast could not have arrived on its own.
pub fn relay_interfaces(src: Ipv4Addr, ifaces: &[NetInterface]) -> Vec<&NetInterface> {
    ifaces
        .iter()
        .filter(|i| i.eligible && i.broadcast.is_some())
        .filter(|i| subnet_of(i).map(|n| !n.contains(&src)).unwrap_or(false))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn relays_only_to_other_subnets() {
        let ifaces = vec![
            iface("eth0", [192, 168, 10, 5], 24, true),
            iface("wlan0", [192, 168, 20, 5], 24, true),
            iface("docker0", [172, 17, 0, 1], 16, false),
        ];
        let out = relay_interfaces(Ipv4Addr::new(192, 168, 10, 77), &ifaces);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "wlan0");
        // Single-homed host relays nowhere.
        let one = vec![iface("eth0", [192, 168, 10, 5], 24, true)];
        assert!(relay_interfaces(Ipv4Addr::new(192, 168, 10, 77), &one).is_empty());
    }
}
