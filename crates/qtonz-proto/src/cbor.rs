//! CBOR encode/decode helpers shared by every wire type.

use crate::error::ProtoError;
use serde::{de::DeserializeOwned, Serialize};

/// Encode a value to CBOR bytes. Field order follows the struct definition, so the
/// output is deterministic for a given type and is what signatures cover.
pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, ProtoError> {
    let mut out = Vec::with_capacity(256);
    ciborium::ser::into_writer(value, &mut out).map_err(|e| ProtoError::Encode(e.to_string()))?;
    Ok(out)
}

/// Decode a value from CBOR bytes. Unknown map keys are ignored.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ProtoError> {
    ciborium::de::from_reader_with_recursion_limit(bytes, 32)
        .map_err(|e| ProtoError::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct V1 {
        a: u32,
        b: String,
    }
    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct V2 {
        a: u32,
        b: String,
        #[serde(default)]
        c: Option<u8>,
    }

    #[test]
    fn forward_compatible_unknown_and_missing_fields() {
        let v2 = V2 {
            a: 1,
            b: "x".into(),
            c: Some(9),
        };
        let bytes = encode(&v2).unwrap();
        // Older peer ignores `c`.
        let v1: V1 = decode(&bytes).unwrap();
        assert_eq!(
            v1,
            V1 {
                a: 1,
                b: "x".into()
            }
        );
        // Newer peer tolerates absence of `c`.
        let bytes = encode(&v1).unwrap();
        let back: V2 = decode(&bytes).unwrap();
        assert_eq!(back.c, None);
    }
}
