//! Verification of signed discovery packets.
//!
//! A valid signature proves the sender holds the private key for `device_id`. It does
//! **not** make the device trusted (`docs/03-discovery-and-multi-vlan.md` §1).

use crate::device_key::verify_signature;
use qtonz_proto::discovery::{Announce, Probe};
use qtonz_proto::DeviceId;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum VerifyError {
    #[error("public key is not 32 bytes")]
    BadPublicKey,
    #[error("device_id does not match public key")]
    DeviceIdMismatch,
    #[error("signature invalid")]
    BadSignature,
}

fn check_binding(pubkey: &[u8], device_id: &DeviceId) -> Result<[u8; 32], VerifyError> {
    let pk = <[u8; 32]>::try_from(pubkey).map_err(|_| VerifyError::BadPublicKey)?;
    if DeviceId::from_public_key(&pk) != *device_id {
        return Err(VerifyError::DeviceIdMismatch);
    }
    Ok(pk)
}

pub fn verify_announce(a: &Announce) -> Result<(), VerifyError> {
    let pk = check_binding(&a.pubkey, &a.device_id)?;
    let msg = a.signing_bytes().map_err(|_| VerifyError::BadSignature)?;
    if verify_signature(&pk, &msg, &a.sig) {
        Ok(())
    } else {
        Err(VerifyError::BadSignature)
    }
}

pub fn verify_probe(p: &Probe) -> Result<(), VerifyError> {
    let pk = check_binding(&p.pubkey, &p.device_id)?;
    let msg = p.signing_bytes().map_err(|_| VerifyError::BadSignature)?;
    if verify_signature(&pk, &msg, &p.sig) {
        Ok(())
    } else {
        Err(VerifyError::BadSignature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceKey;
    use qtonz_proto::{OrgId, PROTOCOL_VERSION};

    fn signed_announce(k: &DeviceKey) -> Announce {
        let mut a = Announce {
            org_id: OrgId::ZERO,
            device_id: k.device_id(),
            pubkey: k.public_key_bytes().to_vec(),
            employee_id: None,
            display_name: "test".into(),
            msg_port: 37021,
            file_port: 37022,
            proto_version: PROTOCOL_VERSION,
            boot_id: 1,
            ts_ms: 2,
            nonce: 3,
            sig: vec![],
        };
        a.sig = k.sign(&a.signing_bytes().unwrap()).to_vec();
        a
    }

    #[test]
    fn announce_verification() {
        let k = DeviceKey::generate();
        let a = signed_announce(&k);
        assert_eq!(verify_announce(&a), Ok(()));

        let mut tampered = a.clone();
        tampered.display_name = "evil".into();
        assert_eq!(verify_announce(&tampered), Err(VerifyError::BadSignature));

        let mut wrong_id = a.clone();
        wrong_id.device_id = DeviceId::from_bytes([9; 32]);
        assert_eq!(
            verify_announce(&wrong_id),
            Err(VerifyError::DeviceIdMismatch)
        );

        let mut short = a.clone();
        short.pubkey.truncate(10);
        assert_eq!(verify_announce(&short), Err(VerifyError::BadPublicKey));

        // Another device cannot sign for this device_id.
        let other = DeviceKey::generate();
        let mut forged = a.clone();
        forged.sig = other.sign(&forged.signing_bytes().unwrap()).to_vec();
        assert_eq!(verify_announce(&forged), Err(VerifyError::BadSignature));
    }
}
