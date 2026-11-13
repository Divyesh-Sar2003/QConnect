//! TLS control transport on the messaging port (`docs/02` §2–§3, `docs/05` §5).
//!
//! Every connection is TLS 1.3 with mutual authentication. Certificates are
//! self-signed; trust comes from **pinning** the peer's Ed25519 public key against the
//! local trust table (the [`tls::TrustOracle`]) and from the org-signed
//! `DeviceAuthorization` carried in a channel-bound, signed `HELLO`
//! ([`handshake`]). Two session kinds exist:
//!
//! * **Established** — a trusted device; long-lived, heart-beated ([`connection`]),
//!   managed by [`manager::PeerManager`], carries all application frames.
//! * **Restricted** — an unknown device talking to an administrator device that
//!   accepts enrollment; only `ENROLL_*` frames, bounded lifetime ([`enroll`]).

pub mod connection;
pub mod enroll;
pub mod framed;
pub mod handshake;
pub mod manager;
pub mod pex;
pub mod probe;
pub mod tls;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use handshake::{Authenticator, HandshakeOutcome, PeerInfo};
pub use manager::{AddressBook, PeerEvent, PeerManager};
pub use probe::{probe_secure, ProbeOutcome, ProbeStep};
pub use tls::{TlsConfigs, TrustDecision, TrustOracle};

/// Capability string advertised when peer exchange is enabled.
pub const CAP_PEX: &str = "pex";

/// What the other side presented. `verified` is true only for an Established
/// session (pinned key + valid org-signed authorization).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ClaimedPeer {
    pub device_id: String,
    pub fingerprint: String,
    pub org_id: String,
    pub employee_id: Option<String>,
    pub display_name: Option<String>,
    pub app_version: String,
    pub protocol_version: u16,
    pub msg_port: u16,
    pub file_port: u16,
    pub capabilities: Vec<String>,
    pub verified: bool,
}

/// One connection attempt, inbound or outbound, as recorded in the connection log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConnectionRecord {
    pub direction: String,
    pub remote_addr: String,
    /// Last phase reached: `tcp`, `tls`, `hello`, `established`, `restricted`, `closed`.
    pub phase: String,
    pub ok: bool,
    pub detail: Option<String>,
    pub claimed: Option<ClaimedPeer>,
    pub duration_ms: u32,
}
