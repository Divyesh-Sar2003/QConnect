//! # qtonz-net
//!
//! The networking engine of QTONZ CONNECT: configuration types, network-interface
//! detection (Phase 2) and the UDP discovery engine (Phase 3). Later phases add the
//! TLS peer transport, peer exchange over TCP and the remaining diagnostics.
//!
//! Nothing in this crate talks to a central server; every function operates on the
//! local host's interfaces or on direct peer sockets.

pub mod config;
pub mod discovery;
pub mod error;
pub mod events;
pub mod ifaces;
pub mod transport;

pub use config::{BroadcastTarget, DiscoveryConfig, InterfaceMode, InterfaceSelection, ManualPeer};
pub use discovery::{Candidate, DiscoveryEngine, DiscoveryEvent, DiscoveryStats, LocalInfo};
pub use error::NetError;
pub use events::NetEvent;
pub use ifaces::{IfaceChange, IfaceKind, InterfaceWatcher, NetInterface};

/// Test hook: when set, listeners and discovery sockets bind `127.0.0.1` instead of
/// `0.0.0.0`. Production never sets this; test suites do, so that rebuilt test
/// binaries do not trigger the Windows Firewall prompt on every run.
pub static BIND_LOOPBACK_ONLY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Address to bind wildcard listeners to (see [`BIND_LOOPBACK_ONLY`]).
pub fn bind_ip() -> std::net::Ipv4Addr {
    if BIND_LOOPBACK_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
        std::net::Ipv4Addr::LOCALHOST
    } else {
        std::net::Ipv4Addr::UNSPECIFIED
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
