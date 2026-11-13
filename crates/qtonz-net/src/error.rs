use qtonz_proto::FrameType;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol: {0}")]
    Proto(#[from] qtonz_proto::ProtoError),
    #[error("timed out after {0:?}")]
    Timeout(std::time::Duration),
    #[error("connection closed")]
    Closed,
    #[error("unexpected frame: expected {expected:?}, got {got:?}")]
    UnexpectedFrame { expected: FrameType, got: FrameType },
    #[error("incompatible protocol version {0}")]
    IncompatibleVersion(u16),
    #[error("rate limited")]
    RateLimited,
}
