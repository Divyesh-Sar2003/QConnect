//! Organization Signing Key (`docs/05` §3.2, §3.4).
//!
//! Lives only on administrator devices, encrypted via the keystore. Exported as a
//! `.qtk` file protected by an Argon2id-derived key so it can be kept offline and
//! imported on another administrator device.

use crate::error::IdentityError;
use crate::keystore::{self, Keystore, Protection};
use argon2::{Algorithm, Argon2, Params, Version};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use qtonz_proto::OrgId;
use rand::RngCore;
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const ORG_KEY_FILE_ENC: &str = "org.key.enc";
pub const KEYSTORE_ENTRY: &str = "org-key";
const EXPORT_MAGIC: &[u8; 6] = b"QTKX01";
const SALT_LEN: usize = 16;
/// Argon2id parameters (doc 05 §2): m = 64 MiB, t = 3, p = 1.
const ARGON_M_KIB: u32 = 64 * 1024;
const ARGON_T: u32 = 3;
const ARGON_P: u32 = 1;

/// Secret material persisted for the org key.
#[derive(Serialize, Deserialize)]
struct OrgSecret {
    #[serde(with = "serde_bytes")]
    seed: Vec<u8>,
    /// Partitions the authorization serial space between admin devices.
    admin_index: u16,
    /// Next admin_index to hand out when exporting (only meaningful on the exporter).
    next_admin_index: u16,
    /// Next serial counter for this admin device.
    next_counter: u64,
}

#[derive(Clone)]
pub struct OrgKey {
    signing: SigningKey,
    admin_index: u16,
    next_admin_index: u16,
    next_counter: u64,
}

impl std::fmt::Debug for OrgKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "OrgKey({}, admin_index={})",
            self.org_id().short(),
            self.admin_index
        )
    }
}

impl OrgKey {
    /// Create a brand-new organization key (first administrator).
    pub fn create() -> Self {
        Self {
            signing: SigningKey::generate(&mut OsRng),
            admin_index: 0,
            next_admin_index: 1,
            next_counter: 1,
        }
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }
    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing.verifying_key()
    }
    pub fn org_id(&self) -> OrgId {
        OrgId::from_public_key(&self.public_key_bytes())
    }
    pub fn admin_index(&self) -> u16 {
        self.admin_index
    }
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }

    /// Allocate the next authorization serial: `(admin_index << 48) | counter`.
    pub fn next_serial(&mut self) -> u64 {
        let serial = ((self.admin_index as u64) << 48) | (self.next_counter & 0xFFFF_FFFF_FFFF);
        self.next_counter += 1;
        serial
    }

    /* ----------------------------------------------------------- keystore */

    pub fn load(ks: &Keystore) -> Result<Option<(Self, Protection)>, IdentityError> {
        let Some((plain, protection)) = ks.open_from_file(KEYSTORE_ENTRY, ORG_KEY_FILE_ENC)? else {
            return Ok(None);
        };
        let secret: OrgSecret = qtonz_proto::cbor::decode(&plain)
            .map_err(|e| IdentityError::CorruptKeyFile(e.to_string()))?;
        Ok(Some((Self::from_secret(secret)?, protection)))
    }

    pub fn save(&self, ks: &Keystore) -> Result<Protection, IdentityError> {
        let secret = self.to_secret();
        let bytes = Zeroizing::new(qtonz_proto::cbor::encode(&secret)?);
        ks.seal_to_file(KEYSTORE_ENTRY, ORG_KEY_FILE_ENC, &bytes)
    }

    pub fn remove(ks: &Keystore) -> Result<(), IdentityError> {
        ks.remove_file(ORG_KEY_FILE_ENC)
    }

    fn to_secret(&self) -> OrgSecret {
        OrgSecret {
            seed: self.signing.to_bytes().to_vec(),
            admin_index: self.admin_index,
            next_admin_index: self.next_admin_index,
            next_counter: self.next_counter,
        }
    }

    fn from_secret(s: OrgSecret) -> Result<Self, IdentityError> {
        let seed: [u8; 32] = s
            .seed
            .as_slice()
            .try_into()
            .map_err(|_| IdentityError::CorruptKeyFile("seed length".into()))?;
        Ok(Self {
            signing: SigningKey::from_bytes(&seed),
            admin_index: s.admin_index,
            next_admin_index: s.next_admin_index.max(s.admin_index + 1),
            next_counter: s.next_counter.max(1),
        })
    }

    /* ------------------------------------------------------------- export */

    /// Export for another administrator device (or offline backup). The exported copy
    /// gets its own `admin_index` so serials never collide; this device's
    /// `next_admin_index` advances (call [`OrgKey::save`] afterwards).
    pub fn export(&mut self, passphrase: &str) -> Result<Vec<u8>, IdentityError> {
        let assigned = self.next_admin_index;
        self.next_admin_index = self.next_admin_index.saturating_add(1);
        let secret = OrgSecret {
            seed: self.signing.to_bytes().to_vec(),
            admin_index: assigned,
            next_admin_index: 0, // the importer continues from its own index space only
            next_counter: 1,
        };
        let plain = Zeroizing::new(qtonz_proto::cbor::encode(&secret)?);
        let mut salt = [0u8; SALT_LEN];
        rand::rngs::OsRng.fill_bytes(&mut salt);
        let key = derive_key(passphrase, &salt)?;
        let sealed = keystore::seal(&key, EXPORT_MAGIC, &plain)?;
        let mut out = Vec::with_capacity(6 + SALT_LEN + sealed.len());
        out.extend_from_slice(EXPORT_MAGIC);
        out.extend_from_slice(&salt);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    pub fn import(bytes: &[u8], passphrase: &str) -> Result<Self, IdentityError> {
        if bytes.len() < 6 + SALT_LEN + 46 || &bytes[..6] != EXPORT_MAGIC {
            return Err(IdentityError::InvalidExport(
                "not a QTONZ CONNECT key export".into(),
            ));
        }
        let salt = &bytes[6..6 + SALT_LEN];
        let key = derive_key(passphrase, salt)?;
        let plain = keystore::open(&key, EXPORT_MAGIC, &bytes[6 + SALT_LEN..])?;
        let secret: OrgSecret = qtonz_proto::cbor::decode(&plain)
            .map_err(|e| IdentityError::InvalidExport(e.to_string()))?;
        Self::from_secret(secret)
    }
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, IdentityError> {
    let params = Params::new(ARGON_M_KIB, ARGON_T, ARGON_P, Some(32))
        .map_err(|e| IdentityError::Keystore(format!("argon2 params: {e}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, &mut *out)
        .map_err(|e| IdentityError::Keystore(format!("argon2: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_save_load_and_serials() {
        let dir = tempfile::tempdir().unwrap();
        let ks = Keystore::new(dir.path(), "t").without_keychain();
        assert!(OrgKey::load(&ks).unwrap().is_none());
        let mut k = OrgKey::create();
        let s1 = k.next_serial();
        let s2 = k.next_serial();
        assert_eq!(s1, 1);
        assert_eq!(s2, 2);
        k.save(&ks).unwrap();
        let (mut loaded, _) = OrgKey::load(&ks).unwrap().unwrap();
        assert_eq!(loaded.org_id(), k.org_id());
        assert_eq!(loaded.next_serial(), 3, "counter persisted");
    }

    #[test]
    fn export_import_roundtrip_and_wrong_passphrase() {
        let mut k = OrgKey::create();
        let bytes = k.export("correct horse").unwrap();
        let mut imported = OrgKey::import(&bytes, "correct horse").unwrap();
        assert_eq!(imported.org_id(), k.org_id());
        assert_eq!(imported.admin_index(), 1);
        assert_eq!(
            imported.next_serial(),
            (1u64 << 48) | 1,
            "partitioned serial space"
        );
        assert!(matches!(
            OrgKey::import(&bytes, "wrong"),
            Err(IdentityError::Decrypt)
        ));
        assert!(matches!(
            OrgKey::import(b"garbage", "x"),
            Err(IdentityError::InvalidExport(_))
        ));
        // A second export gets a different admin index.
        let bytes2 = k.export("p").unwrap();
        assert_eq!(OrgKey::import(&bytes2, "p").unwrap().admin_index(), 2);
    }
}
