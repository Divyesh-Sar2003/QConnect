//! Self-signed X.509 certificate wrapping the device's Ed25519 key (`docs/02` §2.1).
//! Validity and names are irrelevant to trust: peers pin the public key.

use crate::device_key::DeviceKey;
use crate::error::IdentityError;
use qtonz_proto::DeviceId;
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair, PKCS_ED25519};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

pub struct TlsIdentity {
    pub cert_der: CertificateDer<'static>,
    pub key_der: PrivateKeyDer<'static>,
}

/// Build the certificate + private key for TLS from the device key.
pub fn make_tls_identity(key: &DeviceKey) -> Result<TlsIdentity, IdentityError> {
    let pkcs8 = key.to_pkcs8_der()?;
    let kp = KeyPair::from_pkcs8_der_and_sign_algo(
        &PrivatePkcs8KeyDer::from(pkcs8.to_vec()),
        &PKCS_ED25519,
    )
    .map_err(|e| IdentityError::Certificate(e.to_string()))?;
    let mut params = CertificateParams::new(vec![key.device_id().to_hex()])
        .map_err(|e| IdentityError::Certificate(e.to_string()))?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, key.device_id().to_hex());
    dn.push(DnType::OrganizationName, "QTONZ CONNECT device");
    params.distinguished_name = dn;
    let cert = params
        .self_signed(&kp)
        .map_err(|e| IdentityError::Certificate(e.to_string()))?;
    Ok(TlsIdentity {
        cert_der: cert.der().clone(),
        key_der: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.to_vec())),
    })
}

/// Extract the raw Ed25519 public key from a peer's certificate.
pub fn public_key_from_cert(cert: &[u8]) -> Result<[u8; 32], IdentityError> {
    let (_, parsed) = x509_parser::parse_x509_certificate(cert)
        .map_err(|e| IdentityError::Certificate(format!("parse: {e}")))?;
    let spki = parsed.public_key();
    let raw = spki.subject_public_key.data.as_ref();
    <[u8; 32]>::try_from(raw)
        .map_err(|_| IdentityError::Certificate("public key is not 32 bytes".into()))
}

/// Device id derived from a peer certificate's public key.
pub fn device_id_from_cert(cert: &[u8]) -> Result<DeviceId, IdentityError> {
    Ok(DeviceId::from_public_key(&public_key_from_cert(cert)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cert_carries_the_device_public_key() {
        let key = DeviceKey::generate();
        let id = make_tls_identity(&key).unwrap();
        assert_eq!(
            public_key_from_cert(&id.cert_der).unwrap(),
            key.public_key_bytes()
        );
        assert_eq!(device_id_from_cert(&id.cert_der).unwrap(), key.device_id());
        assert!(public_key_from_cert(b"not a cert").is_err());
    }
}
