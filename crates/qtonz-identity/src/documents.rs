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
    /// How often the display name has been changed. A name change signed by the
    /// employee is in force only while its revision is above this one.
    #[serde(default)]
    #[ts(type = "number", optional)]
    pub name_revision: u64,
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

/* ------------------------------------------------- employee registration */

/// Employee IDs are allocated, never typed (`docs/09` §2.4): `QPL001`, `QPL002`, …
/// Three digits at least; after `QPL999` comes `QPL1000`.
pub const EMPLOYEE_ID_PREFIX: &str = "QPL";

pub fn format_employee_id(seq: u64) -> String {
    format!("{EMPLOYEE_ID_PREFIX}{seq:03}")
}

/// The number inside an allocated ID; `None` for anything not written exactly as
/// [`format_employee_id`] writes it.
pub fn employee_seq(id: &str) -> Option<u64> {
    let digits = id.strip_prefix(EMPLOYEE_ID_PREFIX)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seq: u64 = digits.parse().ok()?;
    (seq >= 1 && format_employee_id(seq) == id).then_some(seq)
}

/// Proof that an ID was allocated once, by the registration authority. The random
/// `registration_id` is what tells two allocations of the same ID apart: a device
/// that has seen one refuses a directory that carries another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RegistrationRecord {
    pub employee_id: String,
    pub registration_id: String,
    #[ts(type = "number")]
    pub registered_ms: u64,
    /// Device id (hex) of the registration authority that allocated it.
    pub registered_by: String,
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
    /// The number the next new employee gets. Only ever grows.
    #[serde(default)]
    pub next_employee_seq: u64,
    /// The one administrator device (hex id) that may allocate employee IDs.
    #[serde(default)]
    pub registration_authority: Option<String>,
    /// One record per ID ever allocated, including those of deactivated employees.
    #[serde(default)]
    pub registrations: Vec<RegistrationRecord>,
}

impl DirectorySnapshot {
    /// The number the next allocation uses: never one that an existing ID holds,
    /// whatever the stored counter says.
    pub fn next_seq(&self) -> u64 {
        let highest = self
            .registrations
            .iter()
            .map(|r| r.employee_id.as_str())
            .chain(self.employees.iter().map(|e| e.employee_id.as_str()))
            .filter_map(employee_seq)
            .max()
            .unwrap_or(0);
        self.next_employee_seq.max(highest + 1).max(1)
    }

    pub fn is_registered(&self, employee_id: &str) -> bool {
        self.registrations
            .iter()
            .any(|r| r.employee_id == employee_id)
    }

    /// Allocate the next ID and record it. The caller signs and publishes the
    /// directory; until then nothing has been allocated.
    pub fn register_employee(&mut self, by: &DeviceId, now_ms: u64) -> RegistrationRecord {
        use rand::RngCore;
        let seq = self.next_seq();
        let mut id = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut id);
        let rec = RegistrationRecord {
            employee_id: format_employee_id(seq),
            registration_id: hex::encode(id),
            registered_ms: now_ms,
            registered_by: by.to_hex(),
        };
        self.registrations.push(rec.clone());
        self.next_employee_seq = seq + 1;
        rec
    }

    /// What is wrong with the registrations of this directory, or `None`. Checked by
    /// every device before a directory is accepted.
    pub fn registration_problem(&self) -> Option<String> {
        let mut seen = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        let mut highest = 0;
        for r in &self.registrations {
            let Some(seq) = employee_seq(&r.employee_id) else {
                return Some(format!(
                    "`{}` is not an allocated employee ID",
                    r.employee_id
                ));
            };
            if !seen.insert(r.employee_id.as_str()) {
                return Some(format!("employee ID {} is registered twice", r.employee_id));
            }
            if r.registration_id.is_empty() || !ids.insert(r.registration_id.as_str()) {
                return Some(format!(
                    "the registration of {} is not unique",
                    r.employee_id
                ));
            }
            highest = highest.max(seq);
        }
        if !self.registrations.is_empty() && self.next_employee_seq <= highest {
            return Some(format!(
                "the next employee number ({}) is not above the highest one in use ({highest})",
                self.next_employee_seq
            ));
        }
        let mut people = std::collections::HashSet::new();
        for e in &self.employees {
            if !people.insert(e.employee_id.as_str()) {
                return Some(format!("employee {} is listed twice", e.employee_id));
            }
            if !seen.contains(e.employee_id.as_str()) {
                return Some(format!("employee {} has no registration", e.employee_id));
            }
        }
        None
    }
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
    /// Argon2id hash (PHC string) of the administrator's settings password, which
    /// opens Network Settings and Network Devices on any device. `None` until an
    /// administrator sets one. Absent in policies signed before module F2.
    pub settings_password_hash: Option<String>,
    /// Minutes without administrator activity after which those screens lock again.
    pub settings_lock_minutes: u32,
}

/// Bounds of `settings_lock_minutes`.
pub const SETTINGS_LOCK_MIN: u32 = 1;
pub const SETTINGS_LOCK_MAX: u32 = 60;
pub const SETTINGS_LOCK_DEFAULT: u32 = 5;

impl PolicyBundle {
    /// The lock time in force: the stored value brought inside its bounds (a policy
    /// signed before F2 decodes with the default).
    pub fn lock_minutes(&self) -> u32 {
        if self.settings_lock_minutes == 0 {
            SETTINGS_LOCK_DEFAULT
        } else {
            self.settings_lock_minutes
                .clamp(SETTINGS_LOCK_MIN, SETTINGS_LOCK_MAX)
        }
    }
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
            settings_password_hash: None,
            settings_lock_minutes: SETTINGS_LOCK_DEFAULT,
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

    #[test]
    fn employee_ids_are_written_one_way_only() {
        assert_eq!(format_employee_id(1), "QPL001");
        assert_eq!(format_employee_id(42), "QPL042");
        assert_eq!(format_employee_id(999), "QPL999");
        assert_eq!(format_employee_id(1000), "QPL1000");
        assert_eq!(employee_seq("QPL001"), Some(1));
        assert_eq!(employee_seq("QPL1000"), Some(1000));
        for bad in [
            "QPL1", "QPL0001", "QPL000", "qpl001", "QPL", "QT-0001", "QPL00a", "QPL001 ",
        ] {
            assert_eq!(employee_seq(bad), None, "{bad}");
        }
    }

    fn person(id: &str) -> EmployeeRecord {
        EmployeeRecord {
            employee_id: id.into(),
            display_name: id.into(),
            department_id: "IT".into(),
            designation: String::new(),
            email: String::new(),
            is_admin: false,
            status: "active".into(),
            name_revision: 0,
        }
    }

    #[test]
    fn allocation_counts_up_and_never_reuses_a_number() {
        let dev = DeviceId::from_bytes([7; 32]);
        let mut dir = DirectorySnapshot::default();
        let a = dir.register_employee(&dev, 10);
        let b = dir.register_employee(&dev, 11);
        assert_eq!(
            (a.employee_id.as_str(), b.employee_id.as_str()),
            ("QPL001", "QPL002")
        );
        assert_ne!(a.registration_id, b.registration_id);
        assert_eq!(a.registered_by, dev.to_hex());
        assert_eq!(dir.next_employee_seq, 3);
        // Nobody of number 2 is employed any more: the number stays taken.
        dir.employees.push(person("QPL001"));
        assert_eq!(dir.register_employee(&dev, 12).employee_id, "QPL003");
        // A counter that fell behind (a damaged or hand-made directory) is not trusted.
        dir.next_employee_seq = 1;
        assert_eq!(dir.next_seq(), 4);
        assert_eq!(dir.register_employee(&dev, 13).employee_id, "QPL004");
        assert!(dir.registration_problem().is_none());
    }

    #[test]
    fn a_directory_with_bad_registrations_is_named() {
        let dev = DeviceId::from_bytes([7; 32]);
        let mut good = DirectorySnapshot::default();
        good.register_employee(&dev, 1);
        good.employees.push(person("QPL001"));
        assert!(good.registration_problem().is_none());

        let mut twice = good.clone();
        let mut dup = twice.registrations[0].clone();
        dup.registration_id = "other".into();
        twice.registrations.push(dup);
        assert!(twice.registration_problem().unwrap().contains("twice"));

        let mut unregistered = good.clone();
        unregistered.employees.push(person("QPL002"));
        assert!(unregistered
            .registration_problem()
            .unwrap()
            .contains("no registration"));

        let mut typed = good.clone();
        typed.registrations[0].employee_id = "QT-0001".into();
        assert!(typed.registration_problem().is_some());

        let mut behind = good.clone();
        behind.next_employee_seq = 1;
        assert!(behind.registration_problem().unwrap().contains("not above"));
    }
}
