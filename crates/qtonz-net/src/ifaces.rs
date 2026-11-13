//! Network interface detection (`docs/03-discovery-and-multi-vlan.md` §2).
//!
//! Enumerates the host's interfaces with `netdev`, classifies them (Ethernet / Wi-Fi /
//! virtual / loopback), computes netmask and directed-broadcast addresses, applies the
//! user's [`InterfaceSelection`], and provides an [`InterfaceWatcher`] that polls for
//! changes and broadcasts an [`IfaceChange`] whenever an address, link state or the set
//! of interfaces changes.

use crate::config::{InterfaceMode, InterfaceSelection};
use netdev::interface::state::OperState;
use netdev::interface::types::InterfaceType;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Notify, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, info};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum IfaceKind {
    Ethernet,
    Wifi,
    Virtual,
    Loopback,
    Other,
}

impl IfaceKind {
    pub fn label(self) -> &'static str {
        match self {
            IfaceKind::Ethernet => "Ethernet",
            IfaceKind::Wifi => "Wi-Fi",
            IfaceKind::Virtual => "Virtual",
            IfaceKind::Loopback => "Loopback",
            IfaceKind::Other => "Other",
        }
    }
}

/// One IPv4-capable network interface as shown in Network Settings ▸ Interfaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NetInterface {
    pub index: u32,
    /// OS name (`Ethernet`, `Wi-Fi`, `en0`, `enp3s0`, `{GUID}` on Windows).
    pub name: String,
    /// Human-friendly name where the OS provides one (Windows), else same as `name`.
    pub friendly_name: String,
    pub kind: IfaceKind,
    pub mac: Option<String>,
    #[ts(type = "string | null")]
    pub ipv4: Option<Ipv4Addr>,
    pub prefix_len: Option<u8>,
    #[ts(type = "string | null")]
    pub netmask: Option<Ipv4Addr>,
    #[ts(type = "string | null")]
    pub broadcast: Option<Ipv4Addr>,
    #[ts(type = "string | null")]
    pub gateway: Option<Ipv4Addr>,
    pub is_up: bool,
    /// The OS default route goes through this interface.
    pub is_default: bool,
    /// Whether discovery will use this interface under the current selection.
    pub eligible: bool,
    /// Why it is not eligible (for the UI), if applicable.
    pub ineligible_reason: Option<String>,
}

impl NetInterface {
    /// Key used to detect changes between polls.
    fn change_key(&self) -> (String, Option<Ipv4Addr>, Option<u8>, bool, bool) {
        (
            self.name.clone(),
            self.ipv4,
            self.prefix_len,
            self.is_up,
            self.eligible,
        )
    }
}

/// Netmask for a prefix length (0–32).
pub fn netmask_for(prefix_len: u8) -> Ipv4Addr {
    let p = prefix_len.min(32) as u32;
    let mask: u32 = if p == 0 { 0 } else { u32::MAX << (32 - p) };
    Ipv4Addr::from(mask)
}

/// Directed broadcast address for an address + prefix (`addr | !mask`).
pub fn broadcast_for(addr: Ipv4Addr, prefix_len: u8) -> Ipv4Addr {
    let mask = u32::from(netmask_for(prefix_len));
    Ipv4Addr::from(u32::from(addr) | !mask)
}

fn is_link_local(a: Ipv4Addr) -> bool {
    a.octets()[0] == 169 && a.octets()[1] == 254
}

/// Name heuristics for adapters the OS reports as "Ethernet" but which are virtual.
const VIRTUAL_NAME_HINTS: &[&str] = &[
    "vethernet",
    "virtualbox",
    "vmware",
    "vmnet",
    "hyper-v",
    "docker",
    "br-",
    "veth",
    "wsl",
    "tailscale",
    "zerotier",
    "wireguard",
    "wg",
    "tun",
    "tap",
    "utun",
    "openvpn",
    "nordlynx",
    "loopback",
    "pseudo",
    "bluetooth",
    "npcap",
    "wintun",
    "virbr",
    "lxc",
    "cni",
    "flannel",
    "vboxnet",
    "hamachi",
    "radmin",
    "teredo",
    "isatap",
    "virtual adapter",
    "kernel debug",
];

/// Classify an interface from the OS-reported type and its names.
pub fn classify(name: &str, friendly_name: &str, if_type: InterfaceType) -> IfaceKind {
    use InterfaceType as T;
    if matches!(if_type, T::Loopback) {
        return IfaceKind::Loopback;
    }
    let lname = name.to_ascii_lowercase();
    let lfriendly = friendly_name.to_ascii_lowercase();
    if lname == "lo" || lname.starts_with("lo0") {
        return IfaceKind::Loopback;
    }
    if VIRTUAL_NAME_HINTS
        .iter()
        .any(|h| lname.contains(h) || lfriendly.contains(h))
    {
        return IfaceKind::Virtual;
    }
    if matches!(
        if_type,
        T::ProprietaryVirtual | T::Bridge | T::Tunnel | T::Ppp | T::Slip
    ) {
        return IfaceKind::Virtual;
    }
    match if_type {
        T::Wireless80211 => IfaceKind::Wifi,
        T::Ethernet
        | T::GigabitEthernet
        | T::FastEthernetT
        | T::FastEthernetFx
        | T::Ethernet3Megabit => {
            // Linux often reports Wi-Fi as Ethernet; fall back to naming conventions.
            if lname.starts_with("wl")
                || lname.starts_with("wlan")
                || lfriendly.contains("wi-fi")
                || lfriendly.contains("wireless")
            {
                IfaceKind::Wifi
            } else {
                IfaceKind::Ethernet
            }
        }
        _ => {
            if lname.starts_with("en") || lname.starts_with("eth") {
                IfaceKind::Ethernet
            } else if lname.starts_with("wl") {
                IfaceKind::Wifi
            } else {
                IfaceKind::Other
            }
        }
    }
}

/// Decide eligibility under a selection; returns `(eligible, reason_if_not)`.
pub fn eligibility(
    name: &str,
    friendly_name: &str,
    kind: IfaceKind,
    is_up: bool,
    has_ipv4: bool,
    sel: &InterfaceSelection,
) -> (bool, Option<String>) {
    let matches_name = |list: &[String]| list.iter().any(|n| n == name || n == friendly_name);
    if kind == IfaceKind::Loopback {
        return (false, Some("loopback".into()));
    }
    if !is_up {
        return (false, Some("interface is down".into()));
    }
    if !has_ipv4 {
        return (false, Some("no IPv4 address".into()));
    }
    match sel.mode {
        InterfaceMode::Manual => {
            if matches_name(&sel.enabled) {
                (true, None)
            } else {
                (false, Some("not in the enabled list".into()))
            }
        }
        InterfaceMode::Auto => {
            if matches_name(&sel.disabled) {
                return (false, Some("disabled by user".into()));
            }
            match kind {
                IfaceKind::Ethernet | IfaceKind::Wifi => (true, None),
                IfaceKind::Virtual if sel.include_virtual => (true, None),
                IfaceKind::Virtual => (false, Some("virtual adapter (enable in settings)".into())),
                IfaceKind::Other => (false, Some("unknown interface type".into())),
                IfaceKind::Loopback => (false, Some("loopback".into())),
            }
        }
    }
}

/// Enumerate interfaces right now.
pub fn enumerate(sel: &InterfaceSelection) -> Vec<NetInterface> {
    let mut out: Vec<NetInterface> = netdev::get_interfaces()
        .into_iter()
        .map(|i| {
            let friendly = i.friendly_name.clone().unwrap_or_else(|| i.name.clone());
            let kind = classify(&i.name, &friendly, i.if_type);
            // First non-link-local IPv4.
            let v4 = i
                .ipv4
                .iter()
                .find(|n| !is_link_local(n.addr()))
                .or(i.ipv4.first());
            let (ipv4, prefix_len) = match v4 {
                Some(n) => (Some(n.addr()), Some(n.prefix_len())),
                None => (None, None),
            };
            // Prefer the OS operational state (cable unplugged → LowerLayerDown even though
            // the adapter keeps the administrative UP flag); fall back to flags.
            let is_up = match i.oper_state {
                OperState::Up => true,
                OperState::Unknown => i.is_up(),
                _ => false,
            };
            let (eligible, reason) =
                eligibility(&i.name, &friendly, kind, is_up, ipv4.is_some(), sel);
            NetInterface {
                index: i.index,
                name: i.name.clone(),
                friendly_name: friendly,
                kind,
                mac: i.mac_addr.map(|m| m.to_string()),
                ipv4,
                prefix_len,
                netmask: prefix_len.map(netmask_for),
                broadcast: ipv4.zip(prefix_len).map(|(a, p)| broadcast_for(a, p)),
                gateway: i.gateway.as_ref().and_then(|g| g.ipv4.first().copied()),
                is_up,
                is_default: i.default,
                eligible,
                ineligible_reason: reason,
            }
        })
        .collect();
    // Stable, useful order: eligible first, then default, then by name.
    out.sort_by(|a, b| {
        b.eligible
            .cmp(&a.eligible)
            .then(b.is_default.cmp(&a.is_default))
            .then(a.friendly_name.cmp(&b.friendly_name))
    });
    out
}

/// Difference between two polls.
#[derive(Clone, Debug, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct IfaceChange {
    pub added: Vec<NetInterface>,
    pub removed: Vec<NetInterface>,
    pub changed: Vec<NetInterface>,
    /// Full current list (eligible first).
    pub all: Vec<NetInterface>,
}

impl IfaceChange {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

/// Compute the change set between two snapshots (keyed by interface name).
pub fn diff(prev: &[NetInterface], next: &[NetInterface]) -> IfaceChange {
    let p: BTreeMap<&str, &NetInterface> = prev.iter().map(|i| (i.name.as_str(), i)).collect();
    let n: BTreeMap<&str, &NetInterface> = next.iter().map(|i| (i.name.as_str(), i)).collect();
    let mut ch = IfaceChange {
        all: next.to_vec(),
        ..Default::default()
    };
    for (name, ni) in &n {
        match p.get(name) {
            None => ch.added.push((*ni).clone()),
            Some(pi) if pi.change_key() != ni.change_key() => ch.changed.push((*ni).clone()),
            _ => {}
        }
    }
    for (name, pi) in &p {
        if !n.contains_key(name) {
            ch.removed.push((*pi).clone());
        }
    }
    ch
}

/// Background poller. Re-enumerates every `interval` (default 10 s) or on
/// [`InterfaceWatcher::refresh_now`], and broadcasts an [`IfaceChange`] when
/// anything relevant changed.
pub struct InterfaceWatcher {
    selection: Arc<RwLock<InterfaceSelection>>,
    current: Arc<RwLock<Vec<NetInterface>>>,
    tx: broadcast::Sender<IfaceChange>,
    kick: Arc<Notify>,
    handle: JoinHandle<()>,
}

impl InterfaceWatcher {
    /// Start polling. Performs one synchronous enumeration so `current()` is
    /// populated immediately.
    pub fn start(selection: InterfaceSelection, interval: Duration) -> Self {
        let initial = enumerate(&selection);
        info!(
            count = initial.len(),
            eligible = initial.iter().filter(|i| i.eligible).count(),
            "network interfaces enumerated"
        );
        let selection = Arc::new(RwLock::new(selection));
        let current = Arc::new(RwLock::new(initial));
        let (tx, _) = broadcast::channel(16);
        let kick = Arc::new(Notify::new());

        let handle = {
            let selection = selection.clone();
            let current = current.clone();
            let tx = tx.clone();
            let kick = kick.clone();
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(interval);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                ticker.tick().await; // first tick fires immediately; skip (already enumerated)
                loop {
                    tokio::select! {
                        _ = ticker.tick() => {}
                        _ = kick.notified() => {}
                    }
                    let sel = selection.read().await.clone();
                    let next = tokio::task::spawn_blocking(move || enumerate(&sel))
                        .await
                        .unwrap_or_default();
                    let change = {
                        let prev = current.read().await;
                        diff(&prev, &next)
                    };
                    if !change.is_empty() {
                        debug!(
                            added = change.added.len(),
                            removed = change.removed.len(),
                            changed = change.changed.len(),
                            "interface change detected"
                        );
                        *current.write().await = next;
                        let _ = tx.send(change);
                    }
                }
            })
        };
        Self {
            selection,
            current,
            tx,
            kick,
            handle,
        }
    }

    /// Subscribe to change notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<IfaceChange> {
        self.tx.subscribe()
    }

    /// Latest snapshot.
    pub async fn current(&self) -> Vec<NetInterface> {
        self.current.read().await.clone()
    }

    /// Replace the selection and re-evaluate immediately.
    pub async fn set_selection(&self, sel: InterfaceSelection) {
        *self.selection.write().await = sel;
        self.refresh_now();
    }

    /// Trigger an immediate re-enumeration (e.g. on wake from sleep or user click).
    pub fn refresh_now(&self) {
        self.kick.notify_one();
    }

    /// Re-enumerate synchronously and return the fresh list (also publishes changes).
    pub async fn refresh_and_get(&self) -> Vec<NetInterface> {
        let sel = self.selection.read().await.clone();
        let next = tokio::task::spawn_blocking(move || enumerate(&sel))
            .await
            .unwrap_or_default();
        let change = {
            let prev = self.current.read().await;
            diff(&prev, &next)
        };
        if !change.is_empty() {
            *self.current.write().await = next.clone();
            let _ = self.tx.send(change);
        }
        next
    }

    pub fn stop(&self) {
        self.handle.abort();
    }
}

impl Drop for InterfaceWatcher {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InterfaceType as T;

    #[test]
    fn netmask_and_broadcast_math() {
        assert_eq!(netmask_for(24), Ipv4Addr::new(255, 255, 255, 0));
        assert_eq!(netmask_for(22), Ipv4Addr::new(255, 255, 252, 0));
        assert_eq!(netmask_for(30), Ipv4Addr::new(255, 255, 255, 252));
        assert_eq!(netmask_for(32), Ipv4Addr::new(255, 255, 255, 255));
        assert_eq!(netmask_for(0), Ipv4Addr::new(0, 0, 0, 0));
        assert_eq!(netmask_for(8), Ipv4Addr::new(255, 0, 0, 0));

        assert_eq!(
            broadcast_for(Ipv4Addr::new(192, 168, 10, 37), 24),
            Ipv4Addr::new(192, 168, 10, 255)
        );
        assert_eq!(
            broadcast_for(Ipv4Addr::new(10, 1, 5, 9), 22),
            Ipv4Addr::new(10, 1, 7, 255)
        );
        assert_eq!(
            broadcast_for(Ipv4Addr::new(172, 16, 0, 1), 30),
            Ipv4Addr::new(172, 16, 0, 3)
        );
        assert_eq!(
            broadcast_for(Ipv4Addr::new(192, 168, 50, 200), 25),
            Ipv4Addr::new(192, 168, 50, 255)
        );
        assert_eq!(
            broadcast_for(Ipv4Addr::new(192, 168, 50, 10), 25),
            Ipv4Addr::new(192, 168, 50, 127)
        );
        assert_eq!(
            broadcast_for(Ipv4Addr::new(10, 0, 0, 1), 8),
            Ipv4Addr::new(10, 255, 255, 255)
        );
    }

    #[test]
    fn classification() {
        assert_eq!(
            classify("Ethernet", "Ethernet", T::Ethernet),
            IfaceKind::Ethernet
        );
        assert_eq!(
            classify("Wi-Fi", "Wi-Fi", T::Wireless80211),
            IfaceKind::Wifi
        );
        assert_eq!(classify("wlan0", "wlan0", T::Ethernet), IfaceKind::Wifi);
        assert_eq!(
            classify("enp3s0", "enp3s0", T::Ethernet),
            IfaceKind::Ethernet
        );
        assert_eq!(classify("en0", "en0", T::Unknown), IfaceKind::Ethernet);
        assert_eq!(classify("lo", "lo", T::Loopback), IfaceKind::Loopback);
        assert_eq!(
            classify("{GUID}", "vEthernet (WSL)", T::Ethernet),
            IfaceKind::Virtual
        );
        assert_eq!(
            classify("docker0", "docker0", T::Ethernet),
            IfaceKind::Virtual
        );
        assert_eq!(classify("utun3", "utun3", T::Tunnel), IfaceKind::Virtual);
        assert_eq!(
            classify("{GUID}", "VirtualBox Host-Only Network", T::Ethernet),
            IfaceKind::Virtual
        );
        assert_eq!(
            classify("{GUID}", "Tailscale", T::Ethernet),
            IfaceKind::Virtual
        );
    }

    #[test]
    fn eligibility_rules() {
        let auto = InterfaceSelection::default();
        assert_eq!(
            eligibility(
                "Ethernet",
                "Ethernet",
                IfaceKind::Ethernet,
                true,
                true,
                &auto
            ),
            (true, None)
        );
        assert!(
            !eligibility(
                "Ethernet",
                "Ethernet",
                IfaceKind::Ethernet,
                false,
                true,
                &auto
            )
            .0
        );
        assert!(
            !eligibility(
                "Ethernet",
                "Ethernet",
                IfaceKind::Ethernet,
                true,
                false,
                &auto
            )
            .0
        );
        assert!(
            !eligibility(
                "v",
                "vEthernet (WSL)",
                IfaceKind::Virtual,
                true,
                true,
                &auto
            )
            .0
        );
        assert!(!eligibility("lo", "lo", IfaceKind::Loopback, true, true, &auto).0);

        let with_virtual = InterfaceSelection {
            include_virtual: true,
            ..Default::default()
        };
        assert!(
            eligibility(
                "v",
                "vEthernet (WSL)",
                IfaceKind::Virtual,
                true,
                true,
                &with_virtual
            )
            .0
        );

        let disabled = InterfaceSelection {
            disabled: vec!["Wi-Fi".into()],
            ..Default::default()
        };
        assert!(!eligibility("{GUID}", "Wi-Fi", IfaceKind::Wifi, true, true, &disabled).0);

        let manual = InterfaceSelection {
            mode: InterfaceMode::Manual,
            enabled: vec!["Ethernet 2".into()],
            ..Default::default()
        };
        assert!(
            eligibility(
                "Ethernet 2",
                "Ethernet 2",
                IfaceKind::Ethernet,
                true,
                true,
                &manual
            )
            .0
        );
        assert!(
            !eligibility(
                "Ethernet",
                "Ethernet",
                IfaceKind::Ethernet,
                true,
                true,
                &manual
            )
            .0
        );
    }

    fn fake(name: &str, ip: [u8; 4], up: bool) -> NetInterface {
        NetInterface {
            index: 1,
            name: name.into(),
            friendly_name: name.into(),
            kind: IfaceKind::Ethernet,
            mac: None,
            ipv4: Some(Ipv4Addr::from(ip)),
            prefix_len: Some(24),
            netmask: Some(netmask_for(24)),
            broadcast: Some(broadcast_for(Ipv4Addr::from(ip), 24)),
            gateway: None,
            is_up: up,
            is_default: false,
            eligible: up,
            ineligible_reason: None,
        }
    }

    #[test]
    fn diff_detects_add_remove_change() {
        let prev = vec![
            fake("a", [10, 0, 0, 1], true),
            fake("b", [10, 0, 1, 1], true),
        ];
        let next = vec![
            fake("a", [10, 0, 0, 2], true),
            fake("c", [10, 0, 2, 1], true),
        ];
        let d = diff(&prev, &next);
        assert_eq!(d.added.len(), 1);
        assert_eq!(d.added[0].name, "c");
        assert_eq!(d.removed.len(), 1);
        assert_eq!(d.removed[0].name, "b");
        assert_eq!(d.changed.len(), 1);
        assert_eq!(d.changed[0].ipv4, Some(Ipv4Addr::new(10, 0, 0, 2)));
        assert!(diff(&next, &next).is_empty());
        let down = vec![
            fake("a", [10, 0, 0, 2], false),
            fake("c", [10, 0, 2, 1], true),
        ];
        assert_eq!(diff(&next, &down).changed.len(), 1);
    }

    #[test]
    fn enumerate_runs_on_this_host() {
        // Real enumeration: we only assert it does not panic and that loopback is never eligible.
        let list = enumerate(&InterfaceSelection::default());
        for i in &list {
            if i.kind == IfaceKind::Loopback {
                assert!(!i.eligible);
            }
            if let (Some(a), Some(p)) = (i.ipv4, i.prefix_len) {
                assert_eq!(i.broadcast, Some(broadcast_for(a, p)));
                assert_eq!(i.netmask, Some(netmask_for(p)));
            }
        }
    }

    #[tokio::test]
    async fn watcher_starts_and_exposes_snapshot() {
        let w = InterfaceWatcher::start(InterfaceSelection::default(), Duration::from_secs(60));
        let first = w.current().await;
        let again = w.refresh_and_get().await;
        assert_eq!(first.len(), again.len());
        w.stop();
    }
}
