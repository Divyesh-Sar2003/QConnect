//! Short Authentication String for enrollment (`docs/05` §4.1 step 7).
//!
//! `SAS = HKDF-SHA256(salt = "QTONZ-SAS-v1", ikm = exporter ‖ device_pubkey_N ‖
//! org_pubkey ‖ nonce_N ‖ nonce_A)` rendered as six decimal digits. Binding the TLS
//! exporter value makes the code specific to this very session.

use hkdf::Hkdf;
use sha2::Sha256;

pub const SAS_LABEL: &[u8] = b"qtonz-enroll";
const SALT: &[u8] = b"QTONZ-SAS-v1";

pub fn sas_code(
    exporter: &[u8],
    device_pubkey: &[u8],
    org_pubkey: &[u8],
    nonce_n: &[u8],
    nonce_a: &[u8],
) -> String {
    let mut ikm = Vec::with_capacity(
        exporter.len() + device_pubkey.len() + org_pubkey.len() + nonce_n.len() + nonce_a.len(),
    );
    ikm.extend_from_slice(exporter);
    ikm.extend_from_slice(device_pubkey);
    ikm.extend_from_slice(org_pubkey);
    ikm.extend_from_slice(nonce_n);
    ikm.extend_from_slice(nonce_a);
    let hk = Hkdf::<Sha256>::new(Some(SALT), &ikm);
    let mut okm = [0u8; 4];
    hk.expand(b"sas", &mut okm)
        .expect("4 bytes is a valid HKDF length");
    let n = u32::from_be_bytes(okm) % 1_000_000;
    format!("{n:06}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_six_digits_and_session_bound() {
        let a = sas_code(b"exporter", &[1; 32], &[2; 32], &[3; 16], &[4; 16]);
        assert_eq!(a.len(), 6);
        assert!(a.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(
            a,
            sas_code(b"exporter", &[1; 32], &[2; 32], &[3; 16], &[4; 16])
        );
        assert_ne!(
            a,
            sas_code(b"other-session", &[1; 32], &[2; 32], &[3; 16], &[4; 16])
        );
        assert_ne!(
            a,
            sas_code(b"exporter", &[9; 32], &[2; 32], &[3; 16], &[4; 16])
        );
    }
}
