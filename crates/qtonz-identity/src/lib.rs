//! # qtonz-identity
//!
//! Device keys, organization signing key, Device Authorization documents, signed
//! directory/revocation/policy documents, TLS certificates, SAS derivation,
//! pre-authorization tokens and key-at-rest protection (`docs/05-security-model.md`).
//!
//! No custom cryptography: Ed25519 (`ed25519-dalek`), XChaCha20-Poly1305
//! (`chacha20poly1305`), Argon2id (`argon2`), HKDF-SHA256 (`hkdf`), self-signed X.509
//! via `rcgen`, OS keychains via `keyring`.

pub mod authorization;
pub mod device_key;
pub mod documents;
pub mod error;
pub mod keystore;
pub mod name_change;
pub mod org_key;
pub mod preauth;
pub mod sas;
pub mod settings_password;
pub mod tls_cert;
pub mod verify;

pub use authorization::DeviceAuthorization;
pub use device_key::DeviceKey;
pub use documents::{DirectorySnapshot, PolicyBundle, RevocationList, SignedDocument};
pub use error::IdentityError;
pub use keystore::Keystore;
pub use org_key::OrgKey;
pub use verify::{verify_announce, verify_probe, VerifyError};

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
