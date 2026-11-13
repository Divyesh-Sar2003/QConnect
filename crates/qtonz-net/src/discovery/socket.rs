//! UDP socket set for discovery (`docs/03` §3).
//!
//! One wildcard socket (`0.0.0.0:port`) receives everything that is routed to us.
//! One additional socket per eligible interface, bound to that interface's address,
//! sends the directed and limited broadcasts so each subnet is announced from the
//! right source address. All sockets use `SO_REUSEADDR` (and `SO_REUSEPORT` where
//! available) so several instances can share a port on one host, and the receiver
//! reads from every socket because the OS may deliver an inbound datagram to either.

use crate::ifaces::NetInterface;
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{SocketAddr, SocketAddrV4};
use std::sync::Arc;
use tokio::net::UdpSocket;
use tracing::{debug, warn};

pub struct IfaceSocket {
    pub iface: NetInterface,
    pub socket: Arc<UdpSocket>,
}

pub struct SocketSet {
    port: u16,
    wildcard: Arc<UdpSocket>,
    per_iface: Vec<IfaceSocket>,
}

fn raw_udp(bind: SocketAddrV4, iface: Option<&NetInterface>) -> std::io::Result<Socket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
    s.set_reuse_port(true)?;
    s.set_broadcast(true)?;
    s.set_nonblocking(true)?;
    if let Some(i) = iface {
        // Make limited broadcasts leave through this NIC.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let _ = s.bind_device(Some(i.name.as_bytes()));
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let _ = s.bind_device_by_index_v4(std::num::NonZeroU32::new(i.index));
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios"
        )))]
        {
            let _ = i;
        }
    }
    s.bind(&SocketAddr::V4(bind).into())?;
    Ok(s)
}

fn to_tokio(s: Socket) -> std::io::Result<UdpSocket> {
    UdpSocket::from_std(s.into())
}

impl SocketSet {
    pub async fn bind(port: u16, ifaces: &[NetInterface]) -> std::io::Result<Self> {
        let wildcard = to_tokio(raw_udp(SocketAddrV4::new(crate::bind_ip(), port), None)?)?;
        let mut per_iface = Vec::new();
        for i in ifaces.iter().filter(|i| i.eligible) {
            let Some(ip) = i.ipv4 else { continue };
            match raw_udp(SocketAddrV4::new(ip, port), Some(i)).and_then(to_tokio) {
                Ok(s) => {
                    debug!(iface = %i.friendly_name, %ip, "bound per-interface discovery socket");
                    per_iface.push(IfaceSocket {
                        iface: i.clone(),
                        socket: Arc::new(s),
                    });
                }
                Err(e) => {
                    warn!(iface = %i.friendly_name, %ip, "per-interface bind failed, using wildcard: {e}")
                }
            }
        }
        Ok(Self {
            port,
            wildcard: Arc::new(wildcard),
            per_iface,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
    pub fn wildcard(&self) -> &Arc<UdpSocket> {
        &self.wildcard
    }
    pub fn per_iface(&self) -> &[IfaceSocket] {
        &self.per_iface
    }

    /// All sockets with a human-readable interface label (`None` = wildcard). The
    /// label is the friendly name (Windows reports a GUID as the OS name).
    pub fn all(&self) -> Vec<(Arc<UdpSocket>, Option<String>)> {
        let mut v = vec![(self.wildcard.clone(), None)];
        for s in &self.per_iface {
            v.push((s.socket.clone(), Some(s.iface.friendly_name.clone())));
        }
        v
    }

    /// Friendly name for an OS interface name (falls back to the OS name).
    pub fn friendly_name(&self, os_name: &str) -> String {
        self.per_iface
            .iter()
            .find(|s| s.iface.name == os_name)
            .map(|s| s.iface.friendly_name.clone())
            .unwrap_or_else(|| os_name.to_string())
    }

    /// Socket to use for a target that should leave via a given interface.
    pub fn socket_for(&self, via_iface: Option<&str>) -> Arc<UdpSocket> {
        match via_iface {
            Some(name) => self
                .per_iface
                .iter()
                .find(|s| s.iface.name == name)
                .map(|s| s.socket.clone())
                .unwrap_or_else(|| self.wildcard.clone()),
            None => self.wildcard.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn two_sets_can_share_a_port_and_exchange_unicast() {
        crate::BIND_LOOPBACK_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
        // Pick a free port, then bind two sets on it (what two instances on one PC do).
        let probe = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let a = SocketSet::bind(port, &[]).await.unwrap();
        let b = SocketSet::bind(port, &[]).await.unwrap();
        assert_eq!(a.port(), port);
        assert_eq!(a.all().len(), 1);
        // A loopback datagram reaches at least one of the two wildcard sockets.
        a.wildcard()
            .send_to(
                b"hi",
                SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)),
            )
            .await
            .unwrap();
        let mut buf_a = [0u8; 16];
        let mut buf_b = [0u8; 16];
        let got = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            tokio::select! {
                r = a.wildcard().recv_from(&mut buf_a) => r.map(|(n, _)| n),
                r = b.wildcard().recv_from(&mut buf_b) => r.map(|(n, _)| n),
            }
        })
        .await
        .expect("timed out")
        .unwrap();
        assert_eq!(got, 2);
    }
}
