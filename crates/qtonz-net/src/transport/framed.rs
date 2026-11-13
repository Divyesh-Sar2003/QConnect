//! Framed QCP I/O over any byte stream, with per-operation timeouts.

use crate::error::NetError;
use futures_util::{SinkExt, StreamExt};
use qtonz_proto::{Frame, FrameCodec, FrameType};
use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::codec::Framed;

pub type FramedStream<S> = Framed<S, FrameCodec>;

pub fn framed<S: AsyncRead + AsyncWrite + Unpin>(stream: S) -> FramedStream<S> {
    Framed::new(stream, FrameCodec::control())
}

/// Read the next frame or fail with a timeout / EOF / protocol error.
pub async fn read_frame<S: AsyncRead + AsyncWrite + Unpin>(
    f: &mut FramedStream<S>,
    timeout: Duration,
) -> Result<Frame, NetError> {
    match tokio::time::timeout(timeout, f.next()).await {
        Ok(Some(Ok(frame))) => Ok(frame),
        Ok(Some(Err(e))) => Err(NetError::Proto(e)),
        Ok(None) => Err(NetError::Closed),
        Err(_) => Err(NetError::Timeout(timeout)),
    }
}

/// Read a frame and require a specific type, decoding its payload.
pub async fn expect<S: AsyncRead + AsyncWrite + Unpin, T: DeserializeOwned>(
    f: &mut FramedStream<S>,
    ty: FrameType,
    timeout: Duration,
) -> Result<T, NetError> {
    let frame = read_frame(f, timeout).await?;
    if frame.ty != ty {
        return Err(NetError::UnexpectedFrame {
            expected: ty,
            got: frame.ty,
        });
    }
    Ok(frame.decode_payload()?)
}

pub async fn write<S: AsyncRead + AsyncWrite + Unpin, T: Serialize>(
    f: &mut FramedStream<S>,
    ty: FrameType,
    body: &T,
    timeout: Duration,
) -> Result<(), NetError> {
    let frame = Frame::new(ty, body)?;
    tokio::time::timeout(timeout, f.send(frame))
        .await
        .map_err(|_| NetError::Timeout(timeout))?
        .map_err(NetError::Proto)
}

pub async fn write_empty<S: AsyncRead + AsyncWrite + Unpin>(
    f: &mut FramedStream<S>,
    ty: FrameType,
    timeout: Duration,
) -> Result<(), NetError> {
    tokio::time::timeout(timeout, f.send(Frame::empty(ty)))
        .await
        .map_err(|_| NetError::Timeout(timeout))?
        .map_err(NetError::Proto)
}
