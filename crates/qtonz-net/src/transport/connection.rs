//! A long-lived Established connection: writer task, reader task, heartbeat
//! (`docs/02` §2.2, §3.2).

use super::framed::FramedStream;
use super::handshake::PeerInfo;
use futures_util::{SinkExt, StreamExt};
use qtonz_proto::consts::{HEARTBEAT_INTERVAL_SECS, HEARTBEAT_TIMEOUT_SECS};
use qtonz_proto::hello::{Bye, ByeReason, Ping, Presence};
use qtonz_proto::{DeviceId, Frame, FrameType};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

#[derive(Clone, Debug)]
pub enum ConnEvent {
    /// An application frame (never PING/PONG/BYE).
    Frame {
        device_id: DeviceId,
        frame: Frame,
    },
    /// Peer updated its presence (from PING/PONG).
    Presence {
        device_id: DeviceId,
        presence: Presence,
    },
    Closed {
        device_id: DeviceId,
        reason: String,
    },
}

/// Handle to a running connection.
#[derive(Clone)]
pub struct ConnHandle {
    pub info: PeerInfo,
    pub direction: &'static str,
    pub remote: std::net::SocketAddr,
    pub connected_at: Instant,
    tx: mpsc::Sender<Frame>,
    cancel: CancellationToken,
    rtt_ms: Arc<AtomicU32>,
    presence: Arc<Mutex<Presence>>,
}

impl ConnHandle {
    pub fn device_id(&self) -> DeviceId {
        self.info.device_id
    }
    pub fn rtt_ms(&self) -> u32 {
        self.rtt_ms.load(Ordering::Relaxed)
    }
    pub fn presence(&self) -> Presence {
        *self.presence.lock().unwrap()
    }
    pub async fn send(&self, frame: Frame) -> bool {
        self.tx.send(frame).await.is_ok()
    }
    pub fn try_send(&self, frame: Frame) -> bool {
        self.tx.try_send(frame).is_ok()
    }
    /// Send BYE and close.
    pub async fn close(&self, reason: ByeReason) {
        if let Ok(f) = Frame::new(FrameType::Bye, &Bye { reason }) {
            let _ = self.tx.send(f).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.cancel.cancel();
    }
    pub fn abort(&self) {
        self.cancel.cancel();
    }
    pub fn is_closed(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// Spawn reader/writer/heartbeat tasks for an Established stream.
pub fn spawn<S>(
    stream: FramedStream<S>,
    info: PeerInfo,
    direction: &'static str,
    remote: std::net::SocketAddr,
    our_presence: Arc<Mutex<Presence>>,
    events: mpsc::Sender<ConnEvent>,
) -> ConnHandle
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::channel::<Frame>(256);
    let cancel = CancellationToken::new();
    let rtt_ms = Arc::new(AtomicU32::new(0));
    let peer_presence = Arc::new(Mutex::new(info.presence));
    let device_id = info.device_id;
    let (mut sink, mut source) = stream.split();

    // Writer: drains the outbound queue.
    let writer_cancel = cancel.clone();
    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = writer_cancel.cancelled() => break,
                next = rx.recv() => match next {
                    Some(frame) => {
                        if let Err(e) = sink.send(frame).await {
                            debug!(%device_id, "write failed: {e}");
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
        let _ = sink.close().await;
    });

    // Reader + heartbeat.
    let reader_cancel = cancel.clone();
    let tx_hb = tx.clone();
    let rtt = rtt_ms.clone();
    let pp = peer_presence.clone();
    let ev = events.clone();
    tokio::spawn(async move {
        let mut last_rx = Instant::now();
        let mut seq: u32 = 0;
        let mut ping_sent: Option<(u32, Instant)> = None;
        let mut hb = tokio::time::interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
        hb.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        hb.tick().await;
        let reason: String = loop {
            tokio::select! {
                _ = reader_cancel.cancelled() => break "closed locally".into(),
                _ = hb.tick() => {
                    if last_rx.elapsed() > Duration::from_secs(HEARTBEAT_TIMEOUT_SECS) {
                        break format!("heartbeat timeout ({}s)", HEARTBEAT_TIMEOUT_SECS);
                    }
                    seq = seq.wrapping_add(1);
                    let presence = *our_presence.lock().unwrap();
                    if let Ok(f) = Frame::new(FrameType::Ping, &Ping { seq, presence, now_ms: crate::now_ms() }) {
                        ping_sent = Some((seq, Instant::now()));
                        let _ = tx_hb.send(f).await;
                    }
                }
                next = source.next() => match next {
                    Some(Ok(frame)) => {
                        last_rx = Instant::now();
                        match frame.ty {
                            FrameType::Ping => {
                                if let Ok(p) = frame.decode_payload::<Ping>() {
                                    *pp.lock().unwrap() = p.presence;
                                    let _ = ev.send(ConnEvent::Presence { device_id, presence: p.presence }).await;
                                    let presence = *our_presence.lock().unwrap();
                                    if let Ok(f) = Frame::new(FrameType::Pong, &Ping { seq: p.seq, presence, now_ms: crate::now_ms() }) {
                                        let _ = tx_hb.send(f).await;
                                    }
                                }
                            }
                            FrameType::Pong => {
                                if let Ok(p) = frame.decode_payload::<Ping>() {
                                    *pp.lock().unwrap() = p.presence;
                                    if let Some((s, t)) = ping_sent {
                                        if s == p.seq {
                                            rtt.store(t.elapsed().as_millis() as u32, Ordering::Relaxed);
                                        }
                                    }
                                }
                            }
                            FrameType::Bye => {
                                let r = frame.decode_payload::<Bye>().map(|b| format!("peer sent BYE ({:?})", b.reason)).unwrap_or_else(|_| "peer sent BYE".into());
                                break r;
                            }
                            _ => {
                                let _ = ev.send(ConnEvent::Frame { device_id, frame }).await;
                            }
                        }
                    }
                    Some(Err(e)) => break format!("protocol error: {e}"),
                    None => break "connection closed by peer".into(),
                }
            }
        };
        reader_cancel.cancel();
        writer.abort();
        if reason.contains("timeout") {
            warn!(%device_id, "{reason}");
        } else {
            debug!(%device_id, "{reason}");
        }
        let _ = ev.send(ConnEvent::Closed { device_id, reason }).await;
    });

    ConnHandle {
        info,
        direction,
        remote,
        connected_at: Instant::now(),
        tx,
        cancel,
        rtt_ms,
        presence: peer_presence,
    }
}
