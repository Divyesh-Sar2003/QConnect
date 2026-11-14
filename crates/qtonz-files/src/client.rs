//! The fetching side: get one attachment from one holder.
//!
//! A download continues from the bytes already in the `.part` file. When the holder
//! says it is done, the whole file is hashed and compared with the attachment id from
//! the chat message; only then does it become a stored file. A file that does not
//! match is deleted, and the caller may try another holder.

use crate::blobs::BlobStore;
use crate::error::FilesError;
use crate::IO_TIMEOUT;
use futures_util::SinkExt;
use qtonz_net::transport::framed::read_frame;
use qtonz_net::transport::tls::peer_device_id;
use qtonz_net::transport::TlsConfigs;
use qtonz_proto::consts::{FILE_CHUNK_SIZE, TCP_CONNECT_TIMEOUT_SECS, TLS_HANDSHAKE_TIMEOUT_SECS};
use qtonz_proto::file::{FileChunk, FileError, FileInfo, FileRequest};
use qtonz_proto::{ContentHash, ConversationId, DeviceId, Frame, FrameCodec, FrameType};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct FetchRequest {
    /// The holder's file port.
    pub addr: SocketAddr,
    /// The device expected at that address (its key is pinned by the TLS layer, and
    /// checked again here so that a different trusted device cannot answer instead).
    pub expect_device: DeviceId,
    pub attachment_id: ContentHash,
    pub conversation_id: ConversationId,
    /// Display name from the message; the stored name is derived from it.
    pub name: String,
    /// Size from the message. A holder announcing another size is not believed.
    pub expected_size: u64,
    pub cancel: CancellationToken,
}

/// Fetch the attachment into `blobs`. `progress(done, total)` is called as bytes
/// arrive. Returns the stored path. On [`FilesError::Cancelled`] the partial file is
/// kept, so the next attempt resumes.
pub async fn fetch(
    tls: &TlsConfigs,
    blobs: &BlobStore,
    req: &FetchRequest,
    mut progress: impl FnMut(u64, u64),
) -> Result<PathBuf, FilesError> {
    if let Some(have) = blobs.find(&req.attachment_id) {
        return Ok(have);
    }
    tokio::fs::create_dir_all(blobs.dir(&req.attachment_id)).await?;
    let mut offset = blobs.part_len(&req.attachment_id);
    if offset > req.expected_size {
        blobs.discard_part(&req.attachment_id);
        offset = 0;
    }

    let stream = tokio::time::timeout(
        Duration::from_secs(TCP_CONNECT_TIMEOUT_SECS),
        TcpStream::connect(req.addr),
    )
    .await
    .map_err(|_| FilesError::Invalid(format!("no answer from {}", req.addr)))??;
    let _ = stream.set_nodelay(true);
    let tls = tokio::time::timeout(
        Duration::from_secs(TLS_HANDSHAKE_TIMEOUT_SECS),
        tls.connect(stream),
    )
    .await
    .map_err(|_| FilesError::Invalid("TLS handshake timed out".into()))??;
    if peer_device_id(tls.get_ref().1) != Some(req.expect_device) {
        return Err(FilesError::WrongPeer);
    }
    let mut framed = Framed::new(tls, FrameCodec::file());
    framed
        .send(Frame::new(
            FrameType::FileRequest,
            &FileRequest {
                attachment_id: req.attachment_id,
                conversation_id: req.conversation_id,
                offset,
                max_chunk: FILE_CHUNK_SIZE as u32,
            },
        )?)
        .await?;

    let first = next(&mut framed, &req.cancel).await?;
    let info: FileInfo = match first.ty {
        FrameType::FileInfo => first.decode_payload()?,
        FrameType::FileError => {
            let e: FileError = first.decode_payload()?;
            return Err(FilesError::Refused(e.reason));
        }
        other => return Err(FilesError::Invalid(format!("unexpected frame {other:?}"))),
    };
    if info.attachment_id != req.attachment_id || info.size != req.expected_size {
        return Err(FilesError::Refused(
            "the holder has a different file under this id".into(),
        ));
    }

    let mut part = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(blobs.part_path(&req.attachment_id))
        .await?;
    progress(offset, info.size);
    loop {
        let frame = match next(&mut framed, &req.cancel).await {
            Ok(f) => f,
            Err(e) => {
                // Keep what arrived; flush so that a resume starts from it.
                let _ = part.flush().await;
                return Err(e);
            }
        };
        match frame.ty {
            FrameType::FileChunk => {
                let chunk: FileChunk = frame.decode_payload()?;
                if chunk.offset != offset || chunk.data.len() > FILE_CHUNK_SIZE {
                    return Err(FilesError::Invalid("chunk out of sequence".into()));
                }
                offset += chunk.data.len() as u64;
                if offset > info.size {
                    blobs.discard_part(&req.attachment_id);
                    return Err(FilesError::Invalid(
                        "the holder sent more than the file".into(),
                    ));
                }
                part.write_all(&chunk.data).await?;
                progress(offset, info.size);
            }
            FrameType::FileDone => break,
            FrameType::FileError => {
                let e: FileError = frame.decode_payload()?;
                return Err(FilesError::Refused(e.reason));
            }
            other => return Err(FilesError::Invalid(format!("unexpected frame {other:?}"))),
        }
    }
    part.flush().await?;
    part.sync_all().await?;
    drop(part);
    if offset != info.size {
        return Err(FilesError::Invalid("the transfer ended early".into()));
    }
    // Hash the whole file (also the part that was on disk before this attempt).
    let store = blobs.clone();
    let id = req.attachment_id;
    let name = req.name.clone();
    tokio::task::spawn_blocking(move || store.finish(&id, &name))
        .await
        .map_err(|e| FilesError::Invalid(e.to_string()))?
}

async fn next<S>(
    framed: &mut Framed<S, FrameCodec>,
    cancel: &CancellationToken,
) -> Result<Frame, FilesError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    tokio::select! {
        _ = cancel.cancelled() => Err(FilesError::Cancelled),
        f = read_frame(framed, IO_TIMEOUT) => Ok(f?),
    }
}
