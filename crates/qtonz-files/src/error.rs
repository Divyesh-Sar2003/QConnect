use thiserror::Error;

#[derive(Debug, Error)]
pub enum FilesError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Net(#[from] qtonz_net::NetError),
    #[error("protocol: {0}")]
    Proto(#[from] qtonz_proto::ProtoError),
    /// The holder answered with `FILE_ERROR`.
    #[error("the other device refused: {0}")]
    Refused(String),
    /// The bytes received do not hash to the attachment id.
    #[error("the file received does not match its checksum")]
    Mismatch,
    #[error("the transfer was cancelled")]
    Cancelled,
    #[error("the other device is not the one expected")]
    WrongPeer,
    #[error("{0}")]
    Invalid(String),
}

impl FilesError {
    /// Worth trying another holder (as opposed to a local or deliberate failure).
    pub fn try_elsewhere(&self) -> bool {
        !matches!(self, FilesError::Cancelled | FilesError::Invalid(_))
    }
}
