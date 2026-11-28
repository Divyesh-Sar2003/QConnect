//! A display-name change made by an employee themself (`docs/09` §2.8).
//!
//! The record is signed with the key of one of the employee's own authorized
//! devices. A device accepts it only after checking that signature against the
//! public key it holds for that device, and that the device is authorized for the
//! very employee the record names. The record has no field for an employee ID
//! change, a role, a department or a device: nothing but the name can be changed
//! with it.

use crate::device_key::{verify_signature, DeviceKey};
use crate::error::IdentityError;
use qtonz_proto::cbor;
use qtonz_proto::{DeviceId, OrgId};
use serde::{Deserialize, Serialize};

pub const NAME_MIN: usize = 2;
pub const NAME_MAX: usize = 60;
/// Signed together with the fields, so that the signature cannot be taken for a
/// signature over anything else this key signs.
const DOMAIN: &str = "qtonz-connect/name-change/v1";

/// The name as it is stored: trimmed, inner runs of white space made one space.
pub fn clean_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Why `name` cannot be a display name, or `None`. Applied to the name as typed.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.chars().any(|c| c.is_control()) {
        return Some("the name contains a character that cannot be shown");
    }
    let n = clean_name(name).chars().count();
    if n < NAME_MIN {
        Some("the name needs at least 2 characters")
    } else if n > NAME_MAX {
        Some("the name can have at most 60 characters")
    } else {
        None
    }
}

/// Two names are the same name: compared without case and without regard to spacing.
pub fn same_name(a: &str, b: &str) -> bool {
    clean_name(a).to_lowercase() == clean_name(b).to_lowercase()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameChange {
    pub org_id: OrgId,
    pub employee_id: String,
    pub display_name: String,
    /// Counts up per employee; the highest one is the name in force.
    pub revision: u64,
    pub changed_ms: u64,
    /// The device that made the change and signed it.
    pub device_id: DeviceId,
    #[serde(with = "serde_bytes")]
    pub signature: Vec<u8>,
}

impl NameChange {
    pub fn sign(
        key: &DeviceKey,
        org_id: OrgId,
        employee_id: &str,
        display_name: &str,
        revision: u64,
        changed_ms: u64,
    ) -> Result<Self, IdentityError> {
        let mut c = Self {
            org_id,
            employee_id: employee_id.to_string(),
            display_name: clean_name(display_name),
            revision,
            changed_ms,
            device_id: key.device_id(),
            signature: vec![],
        };
        c.signature = key.sign(&c.signing_bytes()?).to_vec();
        Ok(c)
    }

    fn signing_bytes(&self) -> Result<Vec<u8>, IdentityError> {
        Ok(cbor::encode(&(
            DOMAIN,
            &self.org_id,
            &self.employee_id,
            &self.display_name,
            self.revision,
            self.changed_ms,
            &self.device_id,
        ))?)
    }

    /// The signature is that of `device_pubkey`, and that key is the device the
    /// record names. Whether that device may speak for the employee is the
    /// caller's check.
    pub fn verify(&self, device_pubkey: &[u8; 32]) -> bool {
        if DeviceId::from_public_key(device_pubkey) != self.device_id {
            return false;
        }
        match self.signing_bytes() {
            Ok(bytes) => verify_signature(device_pubkey, &bytes, &self.signature),
            Err(_) => false,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, IdentityError> {
        Ok(cbor::encode(self)?)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        Ok(cbor::decode(bytes)?)
    }

    /// Which of two changes of one employee is in force: the higher revision; for
    /// equal revisions (two of their devices changed the name at the same moment)
    /// the later time, then the device id, so that every device picks the same one.
    pub fn beats(&self, revision: u64, changed_ms: u64, device: &DeviceId) -> bool {
        (self.revision, self.changed_ms, self.device_id.to_hex())
            > (revision, changed_ms, device.to_hex())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> DeviceKey {
        DeviceKey::generate()
    }

    #[test]
    fn names_are_cleaned_and_checked() {
        assert_eq!(clean_name("  Asha \t  Patel "), "Asha Patel");
        assert!(name_problem("A").is_some());
        assert!(name_problem(" A ").is_some());
        assert!(name_problem("Al").is_none());
        assert!(name_problem(&"x".repeat(60)).is_none());
        assert!(name_problem(&"x".repeat(61)).is_some());
        assert!(name_problem("Asha\nPatel").is_some());
        assert!(name_problem("આશા પટેલ").is_none());
        assert!(same_name("Ravi  Shah", "ravi shah"));
        assert!(!same_name("Ravi Shah", "Ravi Shahani"));
    }

    #[test]
    fn a_change_verifies_only_under_the_key_that_signed_it() {
        let (k, other) = (key(), key());
        let org = OrgId::from_public_key(&[9; 32]);
        let c = NameChange::sign(&k, org, "QPL002", "  Asha   Patel ", 3, 1000).unwrap();
        assert_eq!(c.display_name, "Asha Patel");
        assert!(c.verify(&k.public_key_bytes()));
        assert!(!c.verify(&other.public_key_bytes()));
        let back = NameChange::decode(&c.encode().unwrap()).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn nothing_in_a_signed_change_can_be_altered() {
        let k = key();
        let org = OrgId::from_public_key(&[9; 32]);
        let c = NameChange::sign(&k, org, "QPL002", "Asha Patel", 3, 1000).unwrap();
        let pk = k.public_key_bytes();
        for tamper in [
            |c: &mut NameChange| c.employee_id = "QPL001".into(),
            |c: &mut NameChange| c.display_name = "Administrator".into(),
            |c: &mut NameChange| c.revision = 99,
            |c: &mut NameChange| c.changed_ms = 5,
            |c: &mut NameChange| c.org_id = OrgId::from_public_key(&[8; 32]),
        ] {
            let mut t = c.clone();
            tamper(&mut t);
            assert!(!t.verify(&pk));
        }
        // Signed by another device but claiming this one: refused by the id check.
        let other = key();
        let mut forged = NameChange::sign(&other, org, "QPL002", "Asha Patel", 4, 2000).unwrap();
        forged.device_id = k.device_id();
        assert!(!forged.verify(&other.public_key_bytes()));
        assert!(!forged.verify(&pk));
    }

    #[test]
    fn the_higher_revision_is_in_force_and_ties_are_settled_the_same_everywhere() {
        let (a, b) = (key(), key());
        let org = OrgId::from_public_key(&[9; 32]);
        let x = NameChange::sign(&a, org, "QPL002", "First", 2, 1000).unwrap();
        let y = NameChange::sign(&b, org, "QPL002", "Second", 3, 900).unwrap();
        assert!(y.beats(x.revision, x.changed_ms, &x.device_id));
        assert!(!x.beats(y.revision, y.changed_ms, &y.device_id));
        // Same revision from two devices: one of them wins on both sides.
        let p = NameChange::sign(&a, org, "QPL002", "From A", 5, 1000).unwrap();
        let q = NameChange::sign(&b, org, "QPL002", "From B", 5, 1000).unwrap();
        assert_ne!(
            p.beats(q.revision, q.changed_ms, &q.device_id),
            q.beats(p.revision, p.changed_ms, &p.device_id)
        );
        assert!(
            !p.beats(p.revision, p.changed_ms, &p.device_id),
            "not itself"
        );
    }
}
