//! Pre-authorization tokens (`docs/05` §4.2): single-use, time-limited, per employee.
//! Only `SHA-256(token)` is published in the directory.

use rand::RngCore;
use sha2::{Digest, Sha256};

/// Crockford base32 without ambiguous characters.
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTVWXYZ23456789";
pub const TOKEN_LEN: usize = 12;

/// e.g. `K7PQ-M2XN-4RTV`
pub fn generate_token() -> String {
    let mut bytes = [0u8; TOKEN_LEN];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let raw: String = bytes
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect();
    format!("{}-{}-{}", &raw[0..4], &raw[4..8], &raw[8..12])
}

/// Canonical form: uppercase, dashes and spaces removed.
pub fn normalize(token: &str) -> String {
    token
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(normalize(token).as_bytes()).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_unique_and_hash_is_format_insensitive() {
        let a = generate_token();
        let b = generate_token();
        assert_ne!(a, b);
        assert_eq!(normalize(&a).len(), TOKEN_LEN);
        assert_eq!(
            token_hash(&a),
            token_hash(&a.to_lowercase().replace('-', " "))
        );
        assert_ne!(token_hash(&a), token_hash(&b));
    }
}
