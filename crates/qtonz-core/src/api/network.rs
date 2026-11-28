//! Network status DTO shown in the status bar and the Network Settings page.

use qtonz_net::ifaces::NetInterface;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ListenPorts {
    pub discovery: u16,
    pub messaging: u16,
    pub file: u16,
}

/// Values are **measured**, never simulated. Counters that belong to services not yet
/// implemented (connected peers, pending messages, transfers) are zero until those
/// services exist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NetworkStatus {
    /// At least one eligible interface is up with an IPv4 address.
    pub lan_connected: bool,
    pub interfaces_total: u32,
    pub interfaces_eligible: u32,
    /// IPv4 of the default-route interface if eligible, else of the first eligible one.
    pub primary_ip: Option<String>,
    pub primary_interface: Option<String>,
    pub ports: ListenPorts,
    /// The UDP discovery engine is running.
    pub discovery_active: bool,
    /// The TCP control listener is bound on the messaging port.
    pub listener_bound: bool,
    /// Devices heard from within the online window (not authenticated peers).
    pub devices_online: u32,
    /// Devices known (heard from at any time or cached).
    pub devices_known: u32,
    /// Authenticated, connected peers (Phase 5+). Zero until then.
    pub peers_online: u32,
    pub pending_messages: u32,
    pub active_transfers: u32,
    #[ts(type = "number")]
    pub uptime_secs: u64,
    /// Cut down for a locked device: addresses, interface names, ports and device
    /// counts are withheld (see `crate::lock`).
    #[serde(default)]
    pub restricted: bool,
}

pub struct StatusInputs<'a> {
    pub ifaces: &'a [NetInterface],
    pub ports: ListenPorts,
    pub discovery_active: bool,
    pub listener_bound: bool,
    pub devices_online: u32,
    pub devices_known: u32,
    pub uptime_secs: u64,
}

pub fn compute_status(input: StatusInputs<'_>) -> NetworkStatus {
    let eligible: Vec<&NetInterface> = input.ifaces.iter().filter(|i| i.eligible).collect();
    let primary = eligible
        .iter()
        .find(|i| i.is_default)
        .or(eligible.first())
        .copied();
    NetworkStatus {
        lan_connected: !eligible.is_empty(),
        interfaces_total: input.ifaces.len() as u32,
        interfaces_eligible: eligible.len() as u32,
        primary_ip: primary.and_then(|i| i.ipv4).map(|a| a.to_string()),
        primary_interface: primary.map(|i| i.friendly_name.clone()),
        ports: input.ports,
        discovery_active: input.discovery_active,
        listener_bound: input.listener_bound,
        devices_online: input.devices_online,
        devices_known: input.devices_known,
        peers_online: 0,
        pending_messages: 0,
        active_transfers: 0,
        uptime_secs: input.uptime_secs,
        restricted: false,
    }
}
