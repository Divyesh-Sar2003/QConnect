use thiserror::Error;

#[derive(Debug, Error)]
pub enum IdentityError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("key file is corrupt ({0})")]
    CorruptKeyFile(String),
    #[error("protocol: {0}")]
    Proto(#[from] qtonz_proto::ProtoError),
    #[error("keystore: {0}")]
    Keystore(String),
    #[error("decryption failed (wrong passphrase or corrupt data)")]
    Decrypt,
    #[error("invalid export file: {0}")]
    InvalidExport(String),
    #[error("signature invalid")]
    BadSignature,
    #[error("document is not for this organization")]
    WrongOrganization,
    #[error("authorization expired")]
    Expired,
    #[error("authorization does not bind this device")]
    DeviceMismatch,
    #[error("certificate: {0}")]
    Certificate(String),
}
