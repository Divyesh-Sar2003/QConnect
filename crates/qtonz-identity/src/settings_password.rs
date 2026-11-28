//! The administrator's settings password (`docs/09` §2.1).
//!
//! Only an Argon2id hash in PHC string format ever leaves this module: it is what the
//! signed policy carries to every device. The password itself is never stored and
//! never sent. Verification reads the parameters and the salt from the hash.

use crate::error::IdentityError;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use rand::RngCore;

pub const MIN_LEN: usize = 10;
pub const MAX_LEN: usize = 128;

/// m = 64 MiB, t = 3, p = 1: the hash is present on every device, so each offline
/// guess has to be expensive.
const M_COST_KIB: u32 = 64 * 1024;
const T_COST: u32 = 3;

/// Why a new password is not acceptable, or `None`.
pub fn problem(password: &str) -> Option<&'static str> {
    let n = password.chars().count();
    if n < MIN_LEN {
        Some("the password must have at least 10 characters")
    } else if n > MAX_LEN {
        Some("the password must have at most 128 characters")
    } else if password.trim() != password {
        Some("the password must not begin or end with a space")
    } else {
        None
    }
}

fn hasher(m_cost_kib: u32, t_cost: u32) -> Result<Argon2<'static>, IdentityError> {
    let params = Params::new(m_cost_kib, t_cost, 1, None)
        .map_err(|e| IdentityError::Keystore(format!("argon2 params: {e}")))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

/// Hash with the production parameters and a fresh random salt.
pub fn hash(password: &str) -> Result<String, IdentityError> {
    hash_with(password, M_COST_KIB, T_COST)
}

/// As [`hash`], with chosen cost. Tests use a small cost; verification accepts any.
pub fn hash_with(password: &str, m_cost_kib: u32, t_cost: u32) -> Result<String, IdentityError> {
    let mut salt = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    let salt = SaltString::encode_b64(&salt)
        .map_err(|e| IdentityError::Keystore(format!("argon2 salt: {e}")))?;
    Ok(hasher(m_cost_kib, t_cost)?
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| IdentityError::Keystore(format!("argon2: {e}")))?
        .to_string())
}

/// `true` only when `password` produces `phc`. A hash that does not parse, or that
/// names another algorithm, verifies nothing.
pub fn verify(password: &str, phc: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc) else {
        return false;
    };
    if parsed.algorithm != argon2::ARGON2ID_IDENT {
        return false;
    }
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_verifies_only_its_own_password() {
        let h = hash_with("correct horse 42", 1024, 1).unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(!h.contains("correct horse"));
        assert!(verify("correct horse 42", &h));
        assert!(!verify("correct horse 43", &h));
        assert!(!verify("", &h));
    }

    #[test]
    fn two_hashes_of_one_password_differ() {
        let a = hash_with("correct horse 42", 1024, 1).unwrap();
        let b = hash_with("correct horse 42", 1024, 1).unwrap();
        assert_ne!(a, b, "the salt is random");
        assert!(verify("correct horse 42", &b));
    }

    #[test]
    fn garbage_and_other_algorithms_verify_nothing() {
        assert!(!verify("x", ""));
        assert!(!verify("x", "not a hash"));
        assert!(!verify("password", "password"));
        let h = hash_with("correct horse 42", 1024, 1).unwrap();
        let other = h.replacen("$argon2id$", "$argon2i$", 1);
        assert!(!verify("correct horse 42", &other));
    }

    #[test]
    fn new_passwords_are_checked() {
        assert!(problem("short").is_some());
        assert!(problem("123456789").is_some());
        assert!(problem("1234567890").is_none());
        assert!(problem(" 1234567890").is_some());
        assert!(problem(&"x".repeat(129)).is_some());
    }
}
