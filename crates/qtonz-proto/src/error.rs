use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("cbor encode: {0}")]
    Encode(String),
    #[error("cbor decode: {0}")]
    Decode(String),
    #[error("invalid {0}: wrong length or not hex")]
    InvalidId(&'static str),
    #[error("bad discovery packet magic")]
    InvalidMagic,
    #[error("unsupported discovery packet version {0}")]
    UnsupportedVersion(u8),
    #[error("unknown packet/frame type 0x{0:02x}")]
    UnknownType(u8),
    #[error("packet too short ({0} bytes)")]
    TooShort(usize),
    #[error("discovery packet too large: {len} > {max}")]
    PacketTooLarge { len: usize, max: usize },
    #[error("frame too large: {len} > {max}")]
    FrameTooLarge { len: usize, max: usize },
    #[error("display name longer than {0} characters")]
    DisplayNameTooLong(usize),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}
