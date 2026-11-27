//! Signed, versioned administrative documents (`docs/05` §7): the directory
//! snapshot, the revocation list and the policy bundle.

use crate::device_key::verify_signature;
use crate::error::IdentityError;
use crate::org_key::OrgKey;
use qtonz_proto::cbor;
use qtonz_proto::policy::PolicyKind;
use qtonz_proto::{DeviceId, OrgId};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use ts_rs::TS;

/// Envelope: the payload bytes are what the signature covers, together with the
/// header fields, so a document cannot be re-labelled with another kind or version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedDocument {
    pub kind: PolicyKind,
    pub version: u64,
    pub org_id: OrgId,
    pub issued_ms: u64,
    pub issued_by: DeviceId,
    #[serde(with = "serde_bytes")]
    pub payload: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub signature: Vec<u8>,
}

impl SignedDocument {
    pub fn sign<T: Serialize>(
        org: &OrgKey,
        kind: PolicyKind,
        version: u64,
        issued_by: DeviceId,
        issued_ms: u64,
        doc: &T,
    ) -> Result<Self, IdentityError> {
        let mut s = Self {
            kind,
            version,
            org_id: org.org_id(),
            issued_ms,
            issued_by,
            payload: cbor::encode(doc)?,
            signature: vec![],
        };
        s.signature = org.sign(&s.signing_bytes()?).to_vec();
        Ok(s)
    }

    fn signing_bytes(&self) -> Result<Vec<u8>, IdentityError> {
        let mut c = self.clone();
        c.signature.clear();
        Ok(cbor::encode(&c)?)
    }

    pub fn encode(&self) -> Result<Vec<u8>, IdentityError> {
        Ok(cbor::encode(self)?)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        Ok(cbor::decode(bytes)?)
    }

    /// Verify the signature under the pinned org key and decode the payload.
    pub fn verify_and_open<T: DeserializeOwned>(
        &self,
        org_pubkey: &[u8; 32],
        expect_kind: PolicyKind,
    ) -> Result<T, IdentityError> {
        if self.org_id != OrgId::from_public_key(org_pubkey) {
            return Err(IdentityError::WrongOrganization);
        }
        if self.kind != expect_kind {
            return Err(IdentityError::BadSignature);
        }
        if !verify_signature(org_pubkey, &self.signing_bytes()?, &self.signature) {
            return Err(IdentityError::BadSignature);
        }
        Ok(cbor::decode(&self.payload)?)
    }
}

/* ------------------------------------------------------------ directory */

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EmployeeRecord {
    pub employee_id: String,
    pub display_name: String,
    pub department_id: String,
    pub designation: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub is_admin: bool,
    /// `active` | `deactivated`
    #[serde(default = "default_active")]
    pub status: String,
}
fn default_active() -> String {
    "active".into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DepartmentRecord {
    pub department_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

/// A pre-authorization token issued by an admin (doc 05 §4.2): only its hash travels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreAuthRecord {
    pub employee_id: String,
    #[serde(with = "serde_bytes")]
    pub token_hash: Vec<u8>,
    pub expires_ms: u64,
    /// Filled by the admin so the auto-approved device gets the right fields.
    pub department_id: String,
    pub designation: String,
    pub display_name: String,
}

/// Permission to create department channels, granted by an administrator to one
/// employee (enhancement E4b).
///
/// A grant is never removed from the directory, only marked revoked, and a
/// deactivated employee keeps theirs. That is what lets every device decide the same
/// thing about a channel however late it first sees it: a channel is valid if its
/// creator held a grant at the time the creating event states.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChannelGrant {
    pub employee_id: String,
    #[ts(type = "number")]
    pub granted_ms: u64,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub revoked_ms: Option<u64>,
}

impl ChannelGrant {
    /// In force now (not: was in force at some earlier time).
    pub fn is_active(&self) -> bool {
        self.revoked_ms.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectorySnapshot {
    pub org_name: String,
    pub employees: Vec<EmployeeRecord>,
    pub departments: Vec<DepartmentRecord>,
    /// Encoded `DeviceAuthorization`s of every active device.
    pub authorizations: Vec<serde_bytes::ByteBuf>,
    #[serde(default)]
    pub preauth: Vec<PreAuthRecord>,
    /// Who may create department channels. Absent in directories signed before
    /// enhancement E4b, which then simply grant nobody.
    #[serde(default)]
    pub channel_grants: Vec<ChannelGrant>,
}

/* ------------------------------------------------------------ revocation */

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RevocationEntry {
    #[ts(type = "string")]
    pub serial: u64,
    pub device_id: String,
    pub employee_id: String,
    pub reason: String,
    #[ts(type = "number")]
    pub revoked_ms: u64,
}

/// Complete list (not deltas), so a single document is always authoritative.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevocationList {
    pub entries: Vec<RevocationEntry>,
}

/* ---------------------------------------------------------------- policy */

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct PolicyBundle {
    pub discovery_port: Option<u16>,
    pub messaging_port: Option<u16>,
    pub file_port: Option<u16>,
    pub broadcast_targets: Vec<String>,
    pub seed_peers: Vec<String>,
    /// Not enforced: files have no size limit. Kept so that documents signed by
    /// earlier versions still decode.
    pub max_file_mb: u32,
    /// Images up to this size are fetched without asking (0 = never).
    pub auto_download_mb: u32,
    pub share_history_on_join: bool,
    pub message_edit_window_min: u32,
    /// Administrators must enter a passphrase for org-key operations.
    pub require_admin_passphrase: bool,
    /// Devices accept enrollment connections only when an admin is present.
    pub enrollment_requires_admin_online: bool,
}

impl Default for PolicyBundle {
    fn default() -> Self {
        Self {
            discovery_port: None,
            messaging_port: None,
            file_port: None,
            broadcast_targets: vec![],
            seed_peers: vec![],
            max_file_mb: 0,
            auto_download_mb: 10,
            share_history_on_join: false,
            message_edit_window_min: 60,
            require_admin_passphrase: false,
            enrollment_requires_admin_online: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qtonz_proto::DeviceId;

    #[test]
    fn sign_verify_open_and_relabel_rejected() {
        let org = OrgKey::create();
        let dir = DirectorySnapshot {
            org_name: "Qtonz".into(),
            ..Default::default()
        };
        let admin = DeviceId::from_bytes([1; 32]);
        let s =
            SignedDocument::sign(&org, PolicyKind::DirectorySnapshot, 3, admin, 10, &dir).unwrap();
        let bytes = s.encode().unwrap();
        let back = SignedDocument::decode(&bytes).unwrap();
        let opened: DirectorySnapshot = back
            .verify_and_open(&org.public_key_bytes(), PolicyKind::DirectorySnapshot)
            .unwrap();
        assert_eq!(opened, dir);
        assert!(back
            .verify_and_open::<DirectorySnapshot>(&org.public_key_bytes(), PolicyKind::PolicyBundle)
            .is_err());
        let mut relabelled = back.clone();
        relabelled.version = 99;
        assert!(matches!(
            relabelled.verify_and_open::<DirectorySnapshot>(
                &org.public_key_bytes(),
                PolicyKind::DirectorySnapshot
            ),
            Err(IdentityError::BadSignature)
        ));
        assert!(matches!(
            back.verify_and_open::<DirectorySnapshot>(
                &OrgKey::create().public_key_bytes(),
                PolicyKind::DirectorySnapshot
            ),
            Err(IdentityError::WrongOrganization)
        ));
    }
}
