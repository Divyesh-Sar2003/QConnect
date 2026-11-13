//! Events emitted by the networking engine to the rest of the application.

use crate::discovery::DiscoveryEvent;
use crate::ifaces::IfaceChange;
use crate::transport::PeerEvent;

#[derive(Clone, Debug)]
pub enum NetEvent {
    /// The set of network interfaces (or their addresses/state) changed.
    InterfacesChanged(IfaceChange),
    /// Something happened in the discovery engine.
    Discovery(DiscoveryEvent),
    /// Something happened on the TLS peer transport.
    Peer(PeerEvent),
}
