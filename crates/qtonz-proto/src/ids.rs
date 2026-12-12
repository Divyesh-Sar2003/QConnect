//! Identifier newtypes.
//!
//! 32-byte ids (`DeviceId`, `OrgId`, `ContentHash`) are SHA-256 outputs. They are
//! encoded as CBOR byte strings on the wire and as lowercase hex in JSON.

use crate::error::ProtoError;
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::fmt;

/// Format bytes as grouped uppercase hex: `A1B2 C3D4 …` (2 bytes per group).
pub fn fingerprint(bytes: &[u8]) -> String {
    bytes
        .chunks(2)
        .map(hex::encode_upper)
        .collect::<Vec<_>>()
        .join(" ")
}

macro_rules! bytes32_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub [u8; 32]);

        impl $name {
            pub const LEN: usize = 32;
            pub const ZERO: Self = Self([0u8; 32]);

            pub fn from_bytes(b: [u8; 32]) -> Self {
                Self(b)
            }
            pub fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }
            pub fn to_hex(&self) -> String {
                hex::encode(self.0)
            }
            pub fn from_hex(s: &str) -> Result<Self, ProtoError> {
                let v =
                    hex::decode(s.trim()).map_err(|_| ProtoError::InvalidId(stringify!($name)))?;
                Self::try_from(v.as_slice())
            }
            /// Human-checkable fingerprint of the first 16 bytes: 8 groups of 4 hex chars.
            pub fn fingerprint(&self) -> String {
                fingerprint(&self.0[..16])
            }
            /// Short 8-hex-char prefix for logs.
            pub fn short(&self) -> String {
                hex::encode_upper(&self.0[..4])
            }
            pub fn is_zero(&self) -> bool {
                self.0.iter().all(|b| *b == 0)
            }
            /// SHA-256 of arbitrary bytes.
            pub fn digest(data: &[u8]) -> Self {
                let out = Sha256::digest(data);
                let mut b = [0u8; 32];
                b.copy_from_slice(&out);
                Self(b)
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::ZERO
            }
        }

        impl TryFrom<&[u8]> for $name {
            type Error = ProtoError;
            fn try_from(v: &[u8]) -> Result<Self, ProtoError> {
                if v.len() != 32 {
                    return Err(ProtoError::InvalidId(stringify!($name)));
                }
                let mut b = [0u8; 32];
                b.copy_from_slice(v);
                Ok(Self(b))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.short())
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.to_hex())
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                if s.is_human_readable() {
                    s.serialize_str(&self.to_hex())
                } else {
                    s.serialize_bytes(&self.0)
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                struct V;
                impl<'de> de::Visitor<'de> for V {
                    type Value = $name;
                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        write!(f, "32 bytes or 64 hex chars")
                    }
                    fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<$name, E> {
                        $name::try_from(v).map_err(E::custom)
                    }
                    fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> Result<$name, E> {
                        $name::try_from(v.as_slice()).map_err(E::custom)
                    }
                    fn visit_str<E: de::Error>(self, v: &str) -> Result<$name, E> {
                        $name::from_hex(v).map_err(E::custom)
                    }
                    fn visit_seq<A: de::SeqAccess<'de>>(
                        self,
                        mut seq: A,
                    ) -> Result<$name, A::Error> {
                        let mut v = Vec::with_capacity(32);
                        while let Some(b) = seq.next_element::<u8>()? {
                            v.push(b);
                        }
                        $name::try_from(v.as_slice()).map_err(de::Error::custom)
                    }
                }
                if d.is_human_readable() {
                    d.deserialize_str(V)
                } else {
                    d.deserialize_bytes(V)
                }
            }
        }
    };
}

bytes32_id!(DeviceId, "SHA-256 of a device's Ed25519 public key.");
bytes32_id!(OrgId, "SHA-256 of the organization's Ed25519 public key.");
bytes32_id!(ContentHash, "SHA-256 of a file's content (attachment id).");

impl DeviceId {
    /// Derive the device id from a raw 32-byte Ed25519 public key.
    pub fn from_public_key(pk: &[u8; 32]) -> Self {
        Self::digest(pk)
    }
}
impl OrgId {
    pub fn from_public_key(pk: &[u8; 32]) -> Self {
        Self::digest(pk)
    }
}

/// Administrator-assigned employee identifier, e.g. `QT-0042`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EmployeeId(pub String);

impl EmployeeId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for EmployeeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EmployeeId({})", self.0)
    }
}
impl fmt::Display for EmployeeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

macro_rules! uuid_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub uuid::Uuid);

        impl $name {
            /// New time-ordered id.
            pub fn new() -> Self {
                Self(uuid::Uuid::now_v7())
            }
            pub fn as_uuid(&self) -> &uuid::Uuid {
                &self.0
            }
            pub fn as_bytes(&self) -> &[u8; 16] {
                self.0.as_bytes()
            }
            pub fn parse(s: &str) -> Result<Self, ProtoError> {
                uuid::Uuid::parse_str(s.trim())
                    .map(Self)
                    .map_err(|_| ProtoError::InvalidId(stringify!($name)))
            }
        }
        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

uuid_id!(
    ConversationId,
    "Conversation id (UUIDv7 for groups, UUIDv5 for DMs)."
);
uuid_id!(EventId, "Event id (UUIDv7).");

impl ConversationId {
    /// Deterministic DM conversation id for two employees (order-independent).
    pub fn for_dm(a: &EmployeeId, b: &EmployeeId) -> Self {
        let (x, y) = if a <= b { (a, b) } else { (b, a) };
        let name = format!("{}:{}", x.0, y.0);
        Self(uuid::Uuid::new_v5(
            &crate::consts::DM_NAMESPACE,
            name.as_bytes(),
        ))
    }

    /// Deterministic id of an employee's Notes to Self conversation: the same on
    /// every device of that employee, and never the id of a direct conversation
    /// (another namespace).
    pub fn for_notes(owner: &EmployeeId) -> Self {
        Self(uuid::Uuid::new_v5(
            &crate::consts::NOTES_NAMESPACE,
            owner.0.as_bytes(),
        ))
    }

    /// Whether this id is computed from names rather than drawn when a conversation
    /// is created: a UUID of version 5, as [`Self::for_dm`] and [`Self::for_notes`]
    /// make them. Anybody can compute such an id, so a conversation that is brought
    /// into being by an event (a group, a broadcast, a channel) never has one.
    pub fn is_derived(&self) -> bool {
        self.0.get_version_num() == 5
    }
}

/// SQLite bindings: 32-byte ids and UUIDs are stored as BLOBs, employee ids as TEXT.
#[cfg(feature = "sqlite")]
mod sqlite_impls {
    use super::*;
    use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

    macro_rules! blob32 {
        ($name:ident) => {
            impl ToSql for $name {
                fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                    Ok(ToSqlOutput::Borrowed(ValueRef::Blob(&self.0)))
                }
            }
            impl FromSql for $name {
                fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
                    let b = v.as_blob()?;
                    $name::try_from(b).map_err(|_| FromSqlError::InvalidBlobSize {
                        expected_size: 32,
                        blob_size: b.len(),
                    })
                }
            }
        };
    }
    blob32!(DeviceId);
    blob32!(OrgId);
    blob32!(ContentHash);

    macro_rules! blob16 {
        ($name:ident) => {
            impl ToSql for $name {
                fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                    Ok(ToSqlOutput::Borrowed(ValueRef::Blob(self.0.as_bytes())))
                }
            }
            impl FromSql for $name {
                fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
                    let b = v.as_blob()?;
                    uuid::Uuid::from_slice(b).map($name).map_err(|_| {
                        FromSqlError::InvalidBlobSize {
                            expected_size: 16,
                            blob_size: b.len(),
                        }
                    })
                }
            }
        };
    }
    blob16!(ConversationId);
    blob16!(EventId);

    impl ToSql for EmployeeId {
        fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
            Ok(ToSqlOutput::Borrowed(ValueRef::Text(self.0.as_bytes())))
        }
    }
    impl FromSql for EmployeeId {
        fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
            v.as_str().map(EmployeeId::new)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_hex_roundtrip_and_fingerprint() {
        let id = DeviceId::from_public_key(&[7u8; 32]);
        let hex = id.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(DeviceId::from_hex(&hex).unwrap(), id);
        let fp = id.fingerprint();
        assert_eq!(fp.split(' ').count(), 8);
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit() || c == ' '));
    }

    #[test]
    fn device_id_is_bytes_in_cbor_and_hex_in_json() {
        let id = DeviceId::from_bytes([0xAB; 32]);
        let cbor = crate::cbor::encode(&id).unwrap();
        // CBOR byte string header for 32 bytes = 0x58 0x20
        assert_eq!(&cbor[..2], &[0x58, 0x20]);
        assert_eq!(cbor.len(), 34);
        let back: DeviceId = crate::cbor::decode(&cbor).unwrap();
        assert_eq!(back, id);

        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{}\"", "ab".repeat(32)));
        let back: DeviceId = serde_json::from_str(&json).unwrap();
        assert_eq!(back, id);
    }

    #[test]
    fn dm_conversation_id_is_order_independent() {
        let a = EmployeeId::new("QT-0001");
        let b = EmployeeId::new("QT-0002");
        assert_eq!(
            ConversationId::for_dm(&a, &b),
            ConversationId::for_dm(&b, &a)
        );
        assert_ne!(
            ConversationId::for_dm(&a, &b),
            ConversationId::for_dm(&a, &EmployeeId::new("QT-0003"))
        );
    }

    #[test]
    fn notes_conversation_id_is_per_employee_and_never_a_dm_id() {
        let a = EmployeeId::new("QT-0001");
        let b = EmployeeId::new("QT-0002");
        assert_eq!(ConversationId::for_notes(&a), ConversationId::for_notes(&a));
        assert_ne!(ConversationId::for_notes(&a), ConversationId::for_notes(&b));
        // Not the direct conversation of the employee with themself, nor with anyone.
        assert_ne!(
            ConversationId::for_notes(&a),
            ConversationId::for_dm(&a, &a)
        );
        assert_ne!(
            ConversationId::for_notes(&a),
            ConversationId::for_dm(&a, &b)
        );
    }

    #[test]
    fn computed_ids_are_told_from_ids_drawn_at_creation() {
        let a = EmployeeId::new("QT-0001");
        let b = EmployeeId::new("QT-0002");
        assert!(ConversationId::for_notes(&a).is_derived());
        assert!(ConversationId::for_dm(&a, &b).is_derived());
        assert!(!ConversationId::new().is_derived());
        // What a group, a broadcast or a channel is created with.
        assert!(!ConversationId(EventId::new().0).is_derived());
    }
}
