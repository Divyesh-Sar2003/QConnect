//! The serving side of the file port.
//!
//! A connection is TLS 1.3 with mutual authentication and the same key pinning as
//! the messaging port, under its own ALPN (`qcp-file/1`). Only devices the trust
//! table marks as trusted are served at all; each request is then put to the
//! [`FileAuthority`], which decides from the event log whether that device's
//! employee may have that file. Knowing a file's hash is not enough to get it.

use crate::error::FilesError;
use crate::{IO_TIMEOUT, MAX_SERVED_PER_PEER, MAX_SERVED_TOTAL};
use futures_util::SinkExt;
use qtonz_net::transport::framed::read_frame;
use qtonz_net::transport::tls::peer_device_id;
use qtonz_net::transport::{TlsConfigs, TrustDecision, TrustOracle};
use qtonz_proto::consts::{FILE_CHUNK_SIZE, TLS_HANDSHAKE_TIMEOUT_SECS};
use qtonz_proto::file::{FileChunk, FileDone, FileError, FileInfo, FileRequest};
use qtonz_proto::{DeviceId, Frame, FrameCodec, FrameType};
use std::collections::HashMap;
use std::net::{SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_util::codec::Framed;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// A file the authority agreed to serve.
#[derive(Clone, Debug)]
pub struct Served {
    pub path: PathBuf,
    pub size: u64,
    /// The original (display) name.
    pub name: String,
    pub mime: String,
}

/// Decides whether `device` may have the file named in `req`, and where it is.
/// `Err` carries a short reason sent back as `FILE_ERROR` (`not_found`, `forbidden`).
pub trait FileAuthority: Send + Sync + 'static {
    fn locate(&self, device: DeviceId, req: &FileRequest) -> Result<Served, String>;
}

pub struct FileServer {
    port: u16,
    shutdown: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

struct Shared {
    tls: TlsConfigs,
    oracle: Arc<dyn TrustOracle>,
    authority: Arc<dyn FileAuthority>,
    total: Arc<Semaphore>,
    per_peer: Mutex<HashMap<DeviceId, Arc<Semaphore>>>,
}

impl FileServer {
    /// Bind the file port and start serving. `port` 0 picks a free port (tests).
    pub async fn start(
        port: u16,
        tls: TlsConfigs,
        oracle: Arc<dyn TrustOracle>,
        authority: Arc<dyn FileAuthority>,
    ) -> Result<Self, FilesError> {
        let listener = TcpListener::bind(SocketAddrV4::new(qtonz_net::bind_ip(), port)).await?;
        let port = listener.local_addr()?.port();
        let shutdown = CancellationToken::new();
        let shared = Arc::new(Shared {
            tls,
            oracle,
            authority,
            total: Arc::new(Semaphore::new(MAX_SERVED_TOTAL)),
            per_peer: Mutex::new(HashMap::new()),
        });
        let stop = shutdown.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    accepted = listener.accept() => match accepted {
                        Ok((stream, remote)) => {
                            let shared = shared.clone();
                            let stop = stop.clone();
                            tokio::spawn(async move {
                                if let Err(e) = serve(shared, stream, remote, stop).await {
                                    debug!(%remote, "file connection ended: {e}");
                                }
                            });
                        }
                        Err(e) => {
                            warn!("file listener accept failed: {e}");
                            tokio::time::sleep(Duration::from_millis(200)).await;
                        }
                    }
                }
            }
        });
        info!(port, "file listener started");
        Ok(Self {
            port,
            shutdown,
            task,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Stop accepting and end the transfers in progress (they can be resumed).
    pub async fn stop(self) {
        self.shutdown.cancel();
        let _ = self.task.await;
    }
}

async fn serve(
    shared: Arc<Shared>,
    stream: tokio::net::TcpStream,
    remote: SocketAddr,
    stop: CancellationToken,
) -> Result<(), FilesError> {
    let _ = stream.set_nodelay(true);
    let tls = tokio::time::timeout(
        Duration::from_secs(TLS_HANDSHAKE_TIMEOUT_SECS),
        shared.tls.accept(stream),
    )
    .await
    .map_err(|_| FilesError::Invalid("TLS handshake timed out".into()))??;
    let device = peer_device_id(tls.get_ref().1).ok_or(FilesError::WrongPeer)?;
    // The messaging port admits unknown devices while enrollment is open; the file
    // port never does.
    if shared.oracle.check(&device) != TrustDecision::Trusted {
        warn!(%remote, device = %device.short(), "file request from a device that is not trusted");
        return Err(FilesError::WrongPeer);
    }
    let peer_limit = shared
        .per_peer
        .lock()
        .unwrap()
        .entry(device)
        .or_insert_with(|| Arc::new(Semaphore::new(MAX_SERVED_PER_PEER)))
        .clone();
    let mut framed = Framed::new(tls, FrameCodec::file());

    loop {
        let frame = tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            f = read_frame(&mut framed, IO_TIMEOUT) => match f {
                Ok(f) => f,
                Err(_) => return Ok(()), // closed or idle: the normal end
            }
        };
        match frame.ty {
            FrameType::FileRequest => {}
            FrameType::FileCancel => continue,
            other => {
                return Err(FilesError::Invalid(format!(
                    "unexpected frame on the file port: {other:?}"
                )))
            }
        }
        let req: FileRequest = frame.decode_payload()?;
        let authority = shared.authority.clone();
        let asked = req.clone();
        let located = tokio::task::spawn_blocking(move || authority.locate(device, &asked))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let served = match located {
            Ok(s) if req.offset <= s.size => s,
            Ok(_) => {
                refuse(&mut framed, &req, "bad_offset").await?;
                continue;
            }
            Err(reason) => {
                debug!(device = %device.short(), file = %req.attachment_id.short(), "file request refused: {reason}");
                refuse(&mut framed, &req, &reason).await?;
                continue;
            }
        };
        // Queue behind the limits rather than refuse.
        let _total = shared.total.clone().acquire_owned().await;
        let _peer = peer_limit.clone().acquire_owned().await;

        framed
            .send(Frame::new(
                FrameType::FileInfo,
                &FileInfo {
                    attachment_id: req.attachment_id,
                    size: served.size,
                    name: served.name.clone(),
                    mime: served.mime.clone(),
                },
            )?)
            .await?;
        let mut file = tokio::fs::File::open(&served.path).await?;
        file.seek(std::io::SeekFrom::Start(req.offset)).await?;
        let chunk = (req.max_chunk as usize).clamp(4096, FILE_CHUNK_SIZE);
        let mut buf = vec![0u8; chunk];
        let mut offset = req.offset;
        while offset < served.size {
            if stop.is_cancelled() {
                return Ok(());
            }
            let want = chunk.min((served.size - offset) as usize);
            let n = file.read(&mut buf[..want]).await?;
            if n == 0 {
                // The file is shorter than recorded: do not pretend it is complete.
                refuse(&mut framed, &req, "truncated").await?;
                return Ok(());
            }
            let frame = Frame::new(
                FrameType::FileChunk,
                &FileChunk {
                    offset,
                    data: buf[..n].to_vec(),
                },
            )?;
            tokio::time::timeout(IO_TIMEOUT, framed.send(frame))
                .await
                .map_err(|_| FilesError::Invalid("the receiver stopped reading".into()))??;
            offset += n as u64;
        }
        framed
            .send(Frame::new(
                FrameType::FileDone,
                &FileDone {
                    attachment_id: req.attachment_id,
                },
            )?)
            .await?;
        debug!(device = %device.short(), file = %req.attachment_id.short(), bytes = served.size - req.offset, "file served");
    }
}

async fn refuse<S>(
    framed: &mut Framed<S, FrameCodec>,
    req: &FileRequest,
    reason: &str,
) -> Result<(), FilesError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    framed
        .send(Frame::new(
            FrameType::FileError,
            &FileError {
                attachment_id: req.attachment_id,
                reason: reason.to_string(),
            },
        )?)
        .await?;
    Ok(())
}
