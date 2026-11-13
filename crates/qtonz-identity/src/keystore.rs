//! Key-at-rest protection (`docs/05` §3.1).
//!
//! Secrets (the device key seed, the organization key seed) are encrypted with
//! XChaCha20-Poly1305 under a random 256-bit *wrapping key* that lives in the OS
//! keychain (Windows Credential Manager, macOS Keychain, Linux Secret Service).
//!
//! When no keychain is available (headless Linux, locked-down service accounts) the
//! wrapping key is kept in a file next to the secret with owner-only permissions.
//! That protects against casual copying but not against the same OS user; the
//! [`Keystore::protection`] level is surfaced in the UI and the audit log so
//! administrators know which case applies.

use crate::error::IdentityError;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tracing::warn;
use ts_rs::TS;
use zeroize::Zeroizing;

const SERVICE: &str = "com.qtonz.connect";
const SEALED_MAGIC: &[u8; 6] = b"QTSEAL";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Protection {
    /// Wrapping key in the OS keychain.
    OsKeychain,
    /// Wrapping key in a local file (no keychain available).
    LocalFile,
}

/// Decrypted secret plus where its wrapping key lives.
pub type Opened = (Zeroizing<Vec<u8>>, Protection);

#[derive(Clone, Debug)]
pub struct Keystore {
    identity_dir: PathBuf,
    /// Keychain account prefix so several instances on one PC do not share entries.
    scope: String,
    allow_keychain: bool,
}

impl Keystore {
    /// `scope` distinguishes installations sharing one OS user (e.g. test instances);
    /// the production app uses `"default"`.
    pub fn new(identity_dir: impl Into<PathBuf>, scope: impl Into<String>) -> Self {
        Self {
            identity_dir: identity_dir.into(),
            scope: scope.into(),
            allow_keychain: true,
        }
    }

    /// Never touch the OS keychain (tests, CI).
    pub fn without_keychain(mut self) -> Self {
        self.allow_keychain = false;
        self
    }

    pub fn identity_dir(&self) -> &Path {
        &self.identity_dir
    }

    fn account(&self, entry: &str) -> String {
        format!("{}:{}", self.scope, entry)
    }

    fn wrap_file(&self, entry: &str) -> PathBuf {
        self.identity_dir.join(format!("{entry}.wrap"))
    }

    /// Get (or create) the wrapping key for `entry` and report where it lives.
    fn wrapping_key(
        &self,
        entry: &str,
    ) -> Result<(Zeroizing<[u8; 32]>, Protection), IdentityError> {
        if self.allow_keychain {
            match keyring::Entry::new(SERVICE, &self.account(entry)) {
                Ok(kc) => match kc.get_password() {
                    Ok(hexkey) => {
                        if let Ok(bytes) = hex::decode(hexkey.trim()) {
                            if bytes.len() == 32 {
                                let mut k = Zeroizing::new([0u8; 32]);
                                k.copy_from_slice(&bytes);
                                return Ok((k, Protection::OsKeychain));
                            }
                        }
                        warn!(
                            entry,
                            "keychain entry is corrupt; generating a new wrapping key"
                        );
                        let k = Self::random_key();
                        if kc.set_password(&hex::encode(*k)).is_ok() {
                            return Ok((k, Protection::OsKeychain));
                        }
                    }
                    Err(keyring::Error::NoEntry) => {
                        let k = Self::random_key();
                        match kc.set_password(&hex::encode(*k)) {
                            Ok(()) => return Ok((k, Protection::OsKeychain)),
                            Err(e) => warn!(
                                entry,
                                "keychain write failed, falling back to a local file: {e}"
                            ),
                        }
                    }
                    Err(e) => warn!(
                        entry,
                        "keychain unavailable, falling back to a local file: {e}"
                    ),
                },
                Err(e) => warn!(
                    entry,
                    "keychain unavailable, falling back to a local file: {e}"
                ),
            }
        }
        // Local-file fallback.
        let path = self.wrap_file(entry);
        match std::fs::read(&path) {
            Ok(bytes) if bytes.len() == 32 => {
                let mut k = Zeroizing::new([0u8; 32]);
                k.copy_from_slice(&bytes);
                Ok((k, Protection::LocalFile))
            }
            Ok(_) => Err(IdentityError::Keystore(format!(
                "{} is corrupt",
                path.display()
            ))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(&self.identity_dir)?;
                let k = Self::random_key();
                write_private(&path, &*k)?;
                Ok((k, Protection::LocalFile))
            }
            Err(e) => Err(e.into()),
        }
    }

    fn random_key() -> Zeroizing<[u8; 32]> {
        let mut k = Zeroizing::new([0u8; 32]);
        rand::rngs::OsRng.fill_bytes(&mut *k);
        k
    }

    /// Encrypt `plaintext` for `entry` and write it to `<identity_dir>/<file>`.
    pub fn seal_to_file(
        &self,
        entry: &str,
        file: &str,
        plaintext: &[u8],
    ) -> Result<Protection, IdentityError> {
        let (key, protection) = self.wrapping_key(entry)?;
        let sealed = seal(&key, entry.as_bytes(), plaintext)?;
        std::fs::create_dir_all(&self.identity_dir)?;
        write_private(&self.identity_dir.join(file), &sealed)?;
        Ok(protection)
    }

    /// Read and decrypt `<identity_dir>/<file>` for `entry`. `Ok(None)` if absent.
    pub fn open_from_file(&self, entry: &str, file: &str) -> Result<Option<Opened>, IdentityError> {
        let path = self.identity_dir.join(file);
        let sealed = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let (key, protection) = self.wrapping_key(entry)?;
        let plain = open(&key, entry.as_bytes(), &sealed)?;
        Ok(Some((plain, protection)))
    }

    /// Current protection level for an entry (creates the wrapping key if needed).
    pub fn protection(&self, entry: &str) -> Result<Protection, IdentityError> {
        Ok(self.wrapping_key(entry)?.1)
    }

    pub fn remove_file(&self, file: &str) -> Result<(), IdentityError> {
        let path = self.identity_dir.join(file);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// `QTSEAL` ‖ nonce(24) ‖ ciphertext. `aad` binds the blob to its purpose.
pub fn seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, IdentityError> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            chacha20poly1305::aead::Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| IdentityError::Keystore("encryption failed".into()))?;
    let mut out = Vec::with_capacity(6 + 24 + ct.len());
    out.extend_from_slice(SEALED_MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn open(
    key: &[u8; 32],
    aad: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
    if sealed.len() < 6 + 24 + 16 || &sealed[..6] != SEALED_MAGIC {
        return Err(IdentityError::CorruptKeyFile("bad sealed header".into()));
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = XNonce::from_slice(&sealed[6..30]);
    let plain = cipher
        .decrypt(
            nonce,
            chacha20poly1305::aead::Payload {
                msg: &sealed[30..],
                aad,
            },
        )
        .map_err(|_| IdentityError::Decrypt)?;
    Ok(Zeroizing::new(plain))
}

/// Write a file readable only by the owner (where the OS supports it), atomically.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrip_and_tamper() {
        let key = [7u8; 32];
        let sealed = seal(&key, b"ctx", b"secret").unwrap();
        assert_eq!(&*open(&key, b"ctx", &sealed).unwrap(), b"secret");
        assert!(matches!(
            open(&key, b"other", &sealed),
            Err(IdentityError::Decrypt)
        ));
        let mut bad = sealed.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(matches!(
            open(&key, b"ctx", &bad),
            Err(IdentityError::Decrypt)
        ));
        assert!(matches!(
            open(&[1u8; 32], b"ctx", &sealed),
            Err(IdentityError::Decrypt)
        ));
    }

    #[test]
    fn file_fallback_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let ks = Keystore::new(dir.path(), "test").without_keychain();
        assert!(ks
            .open_from_file("device", "device.key.enc")
            .unwrap()
            .is_none());
        let p = ks
            .seal_to_file("device", "device.key.enc", b"seed-bytes")
            .unwrap();
        assert_eq!(p, Protection::LocalFile);
        let (plain, p) = ks
            .open_from_file("device", "device.key.enc")
            .unwrap()
            .unwrap();
        assert_eq!(&*plain, b"seed-bytes");
        assert_eq!(p, Protection::LocalFile);
        assert!(dir.path().join("device.wrap").exists());
        ks.remove_file("device.key.enc").unwrap();
        assert!(ks
            .open_from_file("device", "device.key.enc")
            .unwrap()
            .is_none());
    }
}
