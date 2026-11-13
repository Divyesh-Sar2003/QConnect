//! The device's Ed25519 identity key.
//!
//! `device_id = SHA-256(public key)`. The private key never leaves the device. The
//! seed is stored encrypted (`device.key.enc`) via [`Keystore`]; a plain `device.key`
//! left by Phase 3 builds is migrated on first load and removed.

use crate::error::IdentityError;
use crate::keystore::{Keystore, Protection};
use ed25519_dalek::pkcs8::EncodePrivateKey;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use qtonz_proto::DeviceId;
use rand_core::OsRng;
use std::path::Path;
use tracing::{info, warn};
use zeroize::Zeroizing;

pub const KEY_FILE_ENC: &str = "device.key.enc";
pub const LEGACY_KEY_FILE: &str = "device.key";
pub const KEYSTORE_ENTRY: &str = "device-key";
const LEGACY_MAGIC: &[u8; 8] = b"QTONZDK1";

#[derive(Clone)]
pub struct DeviceKey {
    signing: SigningKey,
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DeviceKey({})", self.device_id().short())
    }
}

impl DeviceKey {
    /// Generate a fresh random key.
    pub fn generate() -> Self {
        Self {
            signing: SigningKey::generate(&mut OsRng),
        }
    }

    /// Reconstruct from a 32-byte seed.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(seed),
        }
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing.verifying_key()
    }

    pub fn device_id(&self) -> DeviceId {
        DeviceId::from_public_key(&self.public_key_bytes())
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }

    /// PKCS#8 DER of the private key (for the TLS certificate's signing key).
    pub fn to_pkcs8_der(&self) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
        let doc = self
            .signing
            .to_pkcs8_der()
            .map_err(|e| IdentityError::Certificate(format!("pkcs8: {e}")))?;
        Ok(Zeroizing::new(doc.as_bytes().to_vec()))
    }

    /// Load the key through the keystore, migrating a legacy plain file if present,
    /// or create a new one. Returns `(key, created, protection)`.
    pub fn load_or_create(ks: &Keystore) -> Result<(Self, bool, Protection), IdentityError> {
        if let Some((plain, protection)) = ks.open_from_file(KEYSTORE_ENTRY, KEY_FILE_ENC)? {
            if plain.len() != 32 {
                return Err(IdentityError::CorruptKeyFile(format!(
                    "{} bytes",
                    plain.len()
                )));
            }
            let mut seed = Zeroizing::new([0u8; 32]);
            seed.copy_from_slice(&plain);
            return Ok((Self::from_seed(&seed), false, protection));
        }
        // Legacy plain file from Phase 3 builds.
        let legacy = ks.identity_dir().join(LEGACY_KEY_FILE);
        if let Ok(bytes) = std::fs::read(&legacy) {
            if bytes.len() == 8 + 32 && &bytes[..8] == LEGACY_MAGIC {
                let mut seed = Zeroizing::new([0u8; 32]);
                seed.copy_from_slice(&bytes[8..]);
                let key = Self::from_seed(&seed);
                let protection = ks.seal_to_file(KEYSTORE_ENTRY, KEY_FILE_ENC, &*seed)?;
                if let Err(e) = std::fs::remove_file(&legacy) {
                    warn!("could not remove legacy key file: {e}");
                }
                info!(device_id = %key.device_id().fingerprint(), ?protection, "migrated device key to encrypted storage");
                return Ok((key, false, protection));
            }
            return Err(IdentityError::CorruptKeyFile(format!(
                "{} bytes",
                bytes.len()
            )));
        }
        let key = Self::generate();
        let protection = ks.seal_to_file(KEYSTORE_ENTRY, KEY_FILE_ENC, &key.signing.to_bytes())?;
        info!(device_id = %key.device_id().fingerprint(), ?protection, "generated new device key");
        Ok((key, true, protection))
    }

    /// Convenience for tests and tools: file-only keystore in `identity_dir`.
    pub fn load_or_create_in(identity_dir: &Path) -> Result<(Self, bool), IdentityError> {
        let ks = Keystore::new(identity_dir, "default").without_keychain();
        let (k, created, _) = Self::load_or_create(&ks)?;
        Ok((k, created))
    }
}

/// Verify an Ed25519 signature with a raw 32-byte public key.
pub fn verify_signature(pubkey: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let Ok(pk_bytes) = <[u8; 32]>::try_from(pubkey) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pk_bytes) else {
        return false;
    };
    let Ok(sig) = Signature::from_slice(signature) else {
        return false;
    };
    vk.verify(message, &sig).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_and_device_id() {
        let k = DeviceKey::generate();
        let msg = b"hello";
        let sig = k.sign(msg);
        assert!(verify_signature(&k.public_key_bytes(), msg, &sig));
        assert!(!verify_signature(&k.public_key_bytes(), b"hellx", &sig));
        let other = DeviceKey::generate();
        assert!(!verify_signature(&other.public_key_bytes(), msg, &sig));
        assert_eq!(k.device_id(), DeviceId::digest(&k.public_key_bytes()));
        assert!(!verify_signature(&[0u8; 31], msg, &sig));
        assert!(k.to_pkcs8_der().unwrap().len() > 32);
    }

    #[test]
    fn load_or_create_persists_encrypted_and_migrates_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let ks = Keystore::new(dir.path(), "t").without_keychain();
        let (k1, created, p) = DeviceKey::load_or_create(&ks).unwrap();
        assert!(created);
        assert_eq!(p, Protection::LocalFile);
        assert!(dir.path().join(KEY_FILE_ENC).exists());
        let (k2, created, _) = DeviceKey::load_or_create(&ks).unwrap();
        assert!(!created);
        assert_eq!(k1.device_id(), k2.device_id());

        // Legacy plain file is migrated and removed.
        let dir2 = tempfile::tempdir().unwrap();
        let legacy = DeviceKey::generate();
        let mut bytes = LEGACY_MAGIC.to_vec();
        bytes.extend_from_slice(&legacy.signing.to_bytes());
        std::fs::write(dir2.path().join(LEGACY_KEY_FILE), bytes).unwrap();
        let ks2 = Keystore::new(dir2.path(), "t").without_keychain();
        let (k3, created, _) = DeviceKey::load_or_create(&ks2).unwrap();
        assert!(!created);
        assert_eq!(k3.device_id(), legacy.device_id());
        assert!(!dir2.path().join(LEGACY_KEY_FILE).exists());
        assert!(dir2.path().join(KEY_FILE_ENC).exists());
    }
}
