//! Qtonz Discovery Packet (QDP) — UDP, see `docs/03-discovery-and-multi-vlan.md` §3.
//!
//! Layout: 8-byte fixed header (`"QDP"`, version, type, 3 reserved bytes) followed by
//! a CBOR body. The whole datagram must stay ≤ [`QDP_MAX_PACKET`] bytes.

use crate::cbor;
use crate::consts::*;
use crate::error::ProtoError;
use crate::ids::{DeviceId, EmployeeId, OrgId};
use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum QdpType {
    Announce = 1,
    Probe = 2,
    AnnounceReply = 3,
    Relay = 4,
}

impl QdpType {
    pub fn from_u8(v: u8) -> Result<Self, ProtoError> {
        Ok(match v {
            1 => Self::Announce,
            2 => Self::Probe,
            3 => Self::AnnounceReply,
            4 => Self::Relay,
            other => return Err(ProtoError::UnknownType(other)),
        })
    }
}

/// Periodic presence announcement. Also used as the body of `AnnounceReply`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announce {
    /// Organization id; `OrgId::ZERO` while a device is not yet enrolled.
    pub org_id: OrgId,
    pub device_id: DeviceId,
    /// Raw Ed25519 public key (32 bytes). Receivers check `device_id == SHA-256(pubkey)`
    /// and verify `sig` with it. This proves possession of the key for `device_id`,
    /// **not** that the device is authorized (that needs the org-signed authorization).
    #[serde(with = "serde_bytes")]
    pub pubkey: Vec<u8>,
    #[serde(default)]
    pub employee_id: Option<EmployeeId>,
    pub display_name: String,
    pub msg_port: u16,
    pub file_port: u16,
    pub proto_version: u16,
    /// Random per-process id; lets receivers detect restarts and dedupe relays.
    pub boot_id: u64,
    pub ts_ms: u64,
    pub nonce: u64,
    /// Ed25519 signature by the device key over [`Announce::signing_bytes`].
    #[serde(with = "serde_bytes")]
    pub sig: Vec<u8>,
}

impl Announce {
    /// Bytes to sign/verify: the CBOR encoding of this announce with an empty `sig`.
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let mut c = self.clone();
        c.sig.clear();
        cbor::encode(&c)
    }
}

/// "Please reply directly to me with an `AnnounceReply`."
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    pub org_id: OrgId,
    pub device_id: DeviceId,
    #[serde(with = "serde_bytes")]
    pub pubkey: Vec<u8>,
    pub msg_port: u16,
    pub nonce: u64,
    #[serde(with = "serde_bytes")]
    pub sig: Vec<u8>,
}

impl Probe {
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let mut c = self.clone();
        c.sig.clear();
        cbor::encode(&c)
    }
}

/// An announce re-broadcast by a multi-homed device onto another subnet.
/// Never re-relayed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relay {
    pub org_id: OrgId,
    pub relayed_by: DeviceId,
    /// Source IPv4 address the relaying device received `inner` from, so receivers on
    /// the other subnet know where the original device can be reached.
    pub origin_ip: std::net::Ipv4Addr,
    pub inner: Announce,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QdpPacket {
    Announce(Announce),
    Probe(Probe),
    AnnounceReply(Announce),
    Relay(Relay),
}

impl QdpPacket {
    pub fn ty(&self) -> QdpType {
        match self {
            Self::Announce(_) => QdpType::Announce,
            Self::Probe(_) => QdpType::Probe,
            Self::AnnounceReply(_) => QdpType::AnnounceReply,
            Self::Relay(_) => QdpType::Relay,
        }
    }

    /// Serialize header + body. Fails if the datagram would exceed [`QDP_MAX_PACKET`].
    pub fn encode(&self) -> Result<Vec<u8>, ProtoError> {
        if let Self::Announce(a) | Self::AnnounceReply(a) = self {
            if a.display_name.chars().count() > QDP_MAX_DISPLAY_NAME {
                return Err(ProtoError::DisplayNameTooLong(QDP_MAX_DISPLAY_NAME));
            }
        }
        let body = match self {
            Self::Announce(a) | Self::AnnounceReply(a) => cbor::encode(a)?,
            Self::Probe(p) => cbor::encode(p)?,
            Self::Relay(r) => cbor::encode(r)?,
        };
        let mut out = Vec::with_capacity(QDP_HEADER_LEN + body.len());
        out.extend_from_slice(&QDP_MAGIC);
        out.push(QDP_VERSION);
        out.push(self.ty() as u8);
        out.extend_from_slice(&[0, 0, 0]); // reserved (header is exactly QDP_HEADER_LEN bytes)
        debug_assert_eq!(out.len(), QDP_HEADER_LEN);
        out.extend_from_slice(&body);
        if out.len() > QDP_MAX_PACKET {
            return Err(ProtoError::PacketTooLarge {
                len: out.len(),
                max: QDP_MAX_PACKET,
            });
        }
        Ok(out)
    }

    /// Parse a datagram. Does **not** verify signatures (that needs key material).
    pub fn decode(buf: &[u8]) -> Result<Self, ProtoError> {
        if buf.len() < QDP_HEADER_LEN {
            return Err(ProtoError::TooShort(buf.len()));
        }
        if buf[..3] != QDP_MAGIC {
            return Err(ProtoError::InvalidMagic);
        }
        if buf[3] != QDP_VERSION {
            return Err(ProtoError::UnsupportedVersion(buf[3]));
        }
        if buf.len() > QDP_MAX_PACKET {
            return Err(ProtoError::PacketTooLarge {
                len: buf.len(),
                max: QDP_MAX_PACKET,
            });
        }
        let ty = QdpType::from_u8(buf[4])?;
        let body = &buf[QDP_HEADER_LEN..];
        Ok(match ty {
            QdpType::Announce => Self::Announce(cbor::decode(body)?),
            QdpType::AnnounceReply => Self::AnnounceReply(cbor::decode(body)?),
            QdpType::Probe => Self::Probe(cbor::decode(body)?),
            QdpType::Relay => Self::Relay(cbor::decode(body)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_announce() -> Announce {
        Announce {
            org_id: OrgId::from_bytes([1; 32]),
            device_id: DeviceId::from_bytes([2; 32]),
            pubkey: vec![5u8; 32],
            employee_id: Some(EmployeeId::new("QT-0042")),
            display_name: "Siddharth Patel (Development)".into(), // 29 chars
            msg_port: 37021,
            file_port: 37022,
            proto_version: PROTOCOL_VERSION,
            boot_id: 0xDEADBEEF,
            ts_ms: 1_730_000_000_000,
            nonce: u64::MAX,
            sig: vec![9u8; 64],
        }
    }

    #[test]
    fn announce_roundtrip_and_size_budget() {
        let pkt = QdpPacket::Announce(sample_announce());
        let bytes = pkt.encode().unwrap();
        assert_eq!(&bytes[..3], b"QDP");
        assert_eq!(bytes[3], QDP_VERSION);
        assert_eq!(bytes[4], QdpType::Announce as u8);
        assert!(
            bytes.len() <= QDP_MAX_PACKET,
            "announce is {} bytes",
            bytes.len()
        );
        // Leave headroom: a worst-case announce must stay well under the cap.
        assert!(bytes.len() < 360, "announce is {} bytes", bytes.len());
        assert_eq!(QdpPacket::decode(&bytes).unwrap(), pkt);
    }

    #[test]
    fn relay_wrapping_an_announce_fits() {
        let pkt = QdpPacket::Relay(Relay {
            org_id: OrgId::from_bytes([1; 32]),
            relayed_by: DeviceId::from_bytes([3; 32]),
            origin_ip: std::net::Ipv4Addr::new(192, 168, 10, 77),
            inner: sample_announce(),
        });
        let bytes = pkt.encode().unwrap();
        assert!(
            bytes.len() <= QDP_MAX_PACKET,
            "relay is {} bytes",
            bytes.len()
        );
        assert_eq!(QdpPacket::decode(&bytes).unwrap(), pkt);
    }

    #[test]
    fn signing_bytes_exclude_signature() {
        let a = sample_announce();
        let mut b = a.clone();
        b.sig = vec![0u8; 64];
        assert_eq!(a.signing_bytes().unwrap(), b.signing_bytes().unwrap());
        assert_ne!(cbor::encode(&a).unwrap(), cbor::encode(&b).unwrap());
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(
            QdpPacket::decode(b"QDP"),
            Err(ProtoError::TooShort(3))
        ));
        assert!(matches!(
            QdpPacket::decode(b"XYZ\x01\x01\0\0\0"),
            Err(ProtoError::InvalidMagic)
        ));
        assert!(matches!(
            QdpPacket::decode(b"QDP\x09\x01\0\0\0"),
            Err(ProtoError::UnsupportedVersion(9))
        ));
        assert!(matches!(
            QdpPacket::decode(b"QDP\x01\x77\0\0\0"),
            Err(ProtoError::UnknownType(0x77))
        ));
        assert!(matches!(
            QdpPacket::decode(b"QDP\x01\x01\0\0\0\xff"),
            Err(ProtoError::Decode(_))
        ));
    }

    #[test]
    fn display_name_limit_enforced() {
        let mut a = sample_announce();
        a.display_name = "x".repeat(QDP_MAX_DISPLAY_NAME + 1);
        assert!(matches!(
            QdpPacket::Announce(a).encode(),
            Err(ProtoError::DisplayNameTooLong(_))
        ));
    }
}
