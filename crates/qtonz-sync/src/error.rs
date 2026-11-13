use thiserror::Error;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error(transparent)]
    Store(#[from] qtonz_store::StoreError),
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Proto(#[from] qtonz_proto::ProtoError),
    #[error("this device is not enrolled")]
    NotEnrolled,
    #[error("unknown conversation")]
    UnknownConversation,
    #[error("not a member of this conversation")]
    NotMember,
    #[error("{0}")]
    Invalid(String),
}

impl From<SyncError> for qtonz_store::StoreError {
    fn from(e: SyncError) -> Self {
        match e {
            SyncError::Store(s) => s,
            other => qtonz_store::StoreError::Internal(other.to_string()),
        }
    }
}
