//! Length-prefixed control frames for the TLS channels (doc 02 §2.3, §3).
//!
//! ```text
//! +----------------+----------------+-------------------------------+
//! | u32 BE length  | u8 frame type  | CBOR payload (length-1 bytes) |
//! +----------------+----------------+-------------------------------+
//! ```

use crate::cbor;
use crate::consts::{MAX_CONTROL_FRAME, MAX_FILE_FRAME};
use crate::error::ProtoError;
use bytes::{Buf, BufMut, Bytes, BytesMut};
use serde::{de::DeserializeOwned, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};
use tokio_util::codec::{Decoder, Encoder};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum FrameType {
    Hello = 0x01,
    AuthOk = 0x02,
    AuthFail = 0x03,
    Ping = 0x10,
    Pong = 0x11,
    Events = 0x20,
    Ack = 0x21,
    SyncOffer = 0x22,
    SyncRequest = 0x23,
    SyncDone = 0x24,
    Ephemeral = 0x30,
    Peers = 0x40,
    Policy = 0x50,
    PolicyAck = 0x51,
    /// Display-name changes signed by employees' own devices (module F7).
    NameChanges = 0x52,
    EnrollRequest = 0x60,
    EnrollChallenge = 0x61,
    EnrollApproved = 0x62,
    EnrollRejected = 0x63,
    FileRequest = 0x70,
    FileInfo = 0x71,
    FileChunk = 0x72,
    FileDone = 0x73,
    FileCancel = 0x74,
    FileError = 0x75,
    DiagPortCheck = 0x80,
    DiagPortResult = 0x81,
    DiagAuditPull = 0x82,
    DiagAuditResult = 0x83,
    Bye = 0xFE,
}

impl FrameType {
    pub fn from_u8(v: u8) -> Result<Self, ProtoError> {
        use FrameType::*;
        Ok(match v {
            0x01 => Hello,
            0x02 => AuthOk,
            0x03 => AuthFail,
            0x10 => Ping,
            0x11 => Pong,
            0x20 => Events,
            0x21 => Ack,
            0x22 => SyncOffer,
            0x23 => SyncRequest,
            0x24 => SyncDone,
            0x30 => Ephemeral,
            0x40 => Peers,
            0x50 => Policy,
            0x51 => PolicyAck,
            0x52 => NameChanges,
            0x60 => EnrollRequest,
            0x61 => EnrollChallenge,
            0x62 => EnrollApproved,
            0x63 => EnrollRejected,
            0x70 => FileRequest,
            0x71 => FileInfo,
            0x72 => FileChunk,
            0x73 => FileDone,
            0x74 => FileCancel,
            0x75 => FileError,
            0x80 => DiagPortCheck,
            0x81 => DiagPortResult,
            0x82 => DiagAuditPull,
            0x83 => DiagAuditResult,
            0xFE => Bye,
            other => return Err(ProtoError::UnknownType(other)),
        })
    }

    /// Frames that may be sent on a connection that has not completed `HELLO`/`AUTH_OK`.
    pub fn allowed_before_auth(self) -> bool {
        matches!(
            self,
            FrameType::Hello | FrameType::AuthOk | FrameType::AuthFail | FrameType::Bye
        )
    }

    /// Frames allowed on a RESTRICTED (enrollment-only) connection.
    pub fn allowed_in_enrollment(self) -> bool {
        use FrameType::*;
        matches!(
            self,
            Hello
                | AuthOk
                | AuthFail
                | EnrollRequest
                | EnrollChallenge
                | EnrollApproved
                | EnrollRejected
                | Bye
        )
    }
}

/// A decoded frame: type + raw CBOR payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub ty: FrameType,
    pub payload: Bytes,
}

impl Frame {
    pub fn new<T: Serialize>(ty: FrameType, body: &T) -> Result<Self, ProtoError> {
        Ok(Self {
            ty,
            payload: Bytes::from(cbor::encode(body)?),
        })
    }
    pub fn empty(ty: FrameType) -> Self {
        Self {
            ty,
            payload: Bytes::new(),
        }
    }
    pub fn decode_payload<T: DeserializeOwned>(&self) -> Result<T, ProtoError> {
        cbor::decode(&self.payload)
    }
    /// Encoded size on the wire including the length prefix.
    pub fn wire_len(&self) -> usize {
        4 + 1 + self.payload.len()
    }
}

/// tokio-util codec. One instance per connection.
#[derive(Clone, Debug)]
pub struct FrameCodec {
    max_len: usize,
}

impl FrameCodec {
    pub fn control() -> Self {
        Self {
            max_len: MAX_CONTROL_FRAME,
        }
    }
    pub fn file() -> Self {
        Self {
            max_len: MAX_FILE_FRAME,
        }
    }
    pub fn with_max(max_len: usize) -> Self {
        Self { max_len }
    }
}

impl Decoder for FrameCodec {
    type Item = Frame;
    type Error = ProtoError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Frame>, ProtoError> {
        if src.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([src[0], src[1], src[2], src[3]]) as usize;
        if len == 0 {
            // length must include at least the type byte
            return Err(ProtoError::TooShort(0));
        }
        if len > self.max_len + 1 {
            // Checked before any allocation (doc 05 §8).
            return Err(ProtoError::FrameTooLarge {
                len: len - 1,
                max: self.max_len,
            });
        }
        if src.len() < 4 + len {
            src.reserve(4 + len - src.len());
            return Ok(None);
        }
        src.advance(4);
        let ty = FrameType::from_u8(src[0])?;
        src.advance(1);
        let payload = src.split_to(len - 1).freeze();
        Ok(Some(Frame { ty, payload }))
    }
}

impl Encoder<Frame> for FrameCodec {
    type Error = ProtoError;

    fn encode(&mut self, item: Frame, dst: &mut BytesMut) -> Result<(), ProtoError> {
        if item.payload.len() > self.max_len {
            return Err(ProtoError::FrameTooLarge {
                len: item.payload.len(),
                max: self.max_len,
            });
        }
        dst.reserve(item.wire_len());
        dst.put_u32((1 + item.payload.len()) as u32);
        dst.put_u8(item.ty as u8);
        dst.extend_from_slice(&item.payload);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hello::{Ping, Presence};

    #[test]
    fn codec_roundtrip_two_frames_in_one_buffer() {
        let mut codec = FrameCodec::control();
        let f1 = Frame::new(
            FrameType::Ping,
            &Ping {
                seq: 7,
                presence: Presence::Online,
                now_ms: 1,
            },
        )
        .unwrap();
        let f2 = Frame::empty(FrameType::Bye);
        let mut buf = BytesMut::new();
        codec.encode(f1.clone(), &mut buf).unwrap();
        codec.encode(f2.clone(), &mut buf).unwrap();
        assert_eq!(codec.decode(&mut buf).unwrap(), Some(f1.clone()));
        assert_eq!(codec.decode(&mut buf).unwrap(), Some(f2));
        assert_eq!(codec.decode(&mut buf).unwrap(), None);
        let ping: Ping = f1.decode_payload().unwrap();
        assert_eq!(ping.seq, 7);
    }

    #[test]
    fn codec_waits_for_partial_frames() {
        let mut codec = FrameCodec::control();
        let f = Frame::new(
            FrameType::Ping,
            &Ping {
                seq: 1,
                presence: Presence::Away,
                now_ms: 2,
            },
        )
        .unwrap();
        let mut full = BytesMut::new();
        codec.encode(f.clone(), &mut full).unwrap();
        let mut partial = BytesMut::from(&full[..6]);
        assert_eq!(codec.decode(&mut partial).unwrap(), None);
        partial.extend_from_slice(&full[6..]);
        assert_eq!(codec.decode(&mut partial).unwrap(), Some(f));
    }

    #[test]
    fn codec_rejects_oversized_before_allocating() {
        let mut codec = FrameCodec::with_max(16);
        let mut buf = BytesMut::from(&[0x00, 0x00, 0x01, 0x00, 0x10][..]); // claims 256 bytes
        assert!(matches!(
            codec.decode(&mut buf),
            Err(ProtoError::FrameTooLarge { .. })
        ));
        let big = Frame {
            ty: FrameType::Ping,
            payload: Bytes::from(vec![0u8; 17]),
        };
        let mut out = BytesMut::new();
        assert!(matches!(
            codec.encode(big, &mut out),
            Err(ProtoError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn codec_rejects_unknown_type() {
        let mut codec = FrameCodec::control();
        let mut buf = BytesMut::from(&[0, 0, 0, 1, 0x99][..]);
        assert!(matches!(
            codec.decode(&mut buf),
            Err(ProtoError::UnknownType(0x99))
        ));
    }

    #[test]
    fn all_frame_types_roundtrip_u8() {
        for v in 0u8..=255 {
            if let Ok(t) = FrameType::from_u8(v) {
                assert_eq!(t as u8, v);
            }
        }
    }
}
