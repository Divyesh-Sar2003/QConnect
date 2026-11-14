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

/// How many rate-limited units (events) a received frame carries. Supplied by the
/// layer that understands frame bodies; frames that cost 0 are never limited.
pub type FrameCost = Arc<dyn Fn(&Frame) -> u32 + Send + Sync>;

/// Events a peer may deliver per second in the long run (doc 05 §8, soft limit).
pub const SOFT_EVENTS_PER_SEC: u32 = 200;
/// Events a peer may deliver at once before the soft limit starts to apply. A device
/// catching another up on its history sends thousands at once, legitimately.
pub const EVENT_BURST: u32 = 20_000;
/// Sustained rate above which the connection is closed (doc 05 §8, hard limit).
pub const HARD_EVENTS_PER_SEC: u32 = 1_000;
const HARD_WINDOW: Duration = Duration::from_secs(30);
/// Start of the close reason when the hard limit closed a connection.
pub const RATE_LIMIT_REASON: &str = "event rate limit exceeded";
/// Longest single pause; well under the heartbeat timeout.
const MAX_PAUSE: Duration = Duration::from_secs(8);

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Proceed,
    /// Do not read from this connection for this long ("slow read"): the peer's own
    /// TCP send buffer fills and it is held back, without delaying other peers.
    Pause(Duration),
    /// The peer keeps exceeding the hard limit: close the connection.
    Disconnect,
}

/// Per-connection intake limiter for events. Pure: time is passed in.
#[derive(Debug)]
pub struct ReadLimiter {
    tokens: f64,
    last: Instant,
    window_start: Instant,
    window_count: u64,
}

impl ReadLimiter {
    pub fn new(now: Instant) -> Self {
        Self {
            tokens: EVENT_BURST as f64,
            last: now,
            window_start: now,
            window_count: 0,
        }
    }

    /// Account for `n` units received at `now`.
    pub fn on(&mut self, n: u32, now: Instant) -> Verdict {
        if n == 0 {
            return Verdict::Proceed;
        }
        // Hard limit: more than the burst plus HARD_EVENTS_PER_SEC for a whole window.
        if now.duration_since(self.window_start) >= HARD_WINDOW {
            self.window_start = now;
            self.window_count = 0;
        }
        self.window_count += n as u64;
        let hard = EVENT_BURST as u64 + HARD_EVENTS_PER_SEC as u64 * HARD_WINDOW.as_secs();
        if self.window_count > hard {
            return Verdict::Disconnect;
        }
        // Soft limit: a bucket that refills at SOFT_EVENTS_PER_SEC.
        let refill = now.duration_since(self.last).as_secs_f64() * SOFT_EVENTS_PER_SEC as f64;
        self.tokens = (self.tokens + refill).min(EVENT_BURST as f64);
        self.last = now;
        if self.tokens >= n as f64 {
            self.tokens -= n as f64;
            return Verdict::Proceed;
        }
        let deficit = n as f64 - self.tokens;
        self.tokens = 0.0;
        let pause = Duration::from_secs_f64(deficit / SOFT_EVENTS_PER_SEC as f64);
        Verdict::Pause(pause.min(MAX_PAUSE))
    }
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
    cost: Option<FrameCost>,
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
        let mut limiter = ReadLimiter::new(Instant::now());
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
                                let units = cost.as_ref().map_or(0, |c| c(&frame));
                                let _ = ev.send(ConnEvent::Frame { device_id, frame }).await;
                                match limiter.on(units, Instant::now()) {
                                    Verdict::Proceed => {}
                                    Verdict::Pause(d) => {
                                        debug!(%device_id, units, pause_ms = d.as_millis() as u64, "event rate over the soft limit: slow read");
                                        tokio::select! {
                                            _ = reader_cancel.cancelled() => break "closed locally".into(),
                                            _ = tokio::time::sleep(d) => {}
                                        }
                                        // Our own pause is not the peer's silence.
                                        last_rx = Instant::now();
                                    }
                                    Verdict::Disconnect => {
                                        if let Ok(f) = Frame::new(FrameType::Bye, &Bye { reason: ByeReason::ProtocolError }) {
                                            let _ = tx_hb.send(f).await;
                                            tokio::time::sleep(Duration::from_millis(50)).await;
                                        }
                                        break format!("{RATE_LIMIT_REASON}: more than {HARD_EVENTS_PER_SEC} events per second sustained");
                                    }
                                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_is_free_then_the_soft_limit_pauses_in_proportion() {
        let t0 = Instant::now();
        let mut l = ReadLimiter::new(t0);
        // Catching up: the whole burst allowance at once is fine.
        assert_eq!(l.on(EVENT_BURST, t0), Verdict::Proceed);
        // The next 400 events are two seconds' worth at the soft rate.
        assert_eq!(l.on(400, t0), Verdict::Pause(Duration::from_secs(2)));
        // A very large frame is paused for the capped time only.
        assert_eq!(l.on(5_000, t0), Verdict::Pause(MAX_PAUSE));
        // Frames that carry no events are never limited.
        assert_eq!(l.on(0, t0), Verdict::Proceed);
    }

    #[test]
    fn ordinary_traffic_is_never_paused_and_the_bucket_refills() {
        let t0 = Instant::now();
        let mut l = ReadLimiter::new(t0);
        assert_eq!(l.on(EVENT_BURST, t0), Verdict::Proceed);
        // 100 events per second for a minute, right after an exhausted burst.
        for s in 1..=60 {
            let now = t0 + Duration::from_secs(s);
            assert_eq!(l.on(100, now), Verdict::Proceed, "second {s}");
        }
        // After a quiet period the full burst is available again.
        let later = t0 + Duration::from_secs(60 + 200);
        assert_eq!(l.on(EVENT_BURST, later), Verdict::Proceed);
    }

    #[test]
    fn a_sustained_flood_is_disconnected() {
        let t0 = Instant::now();
        let mut l = ReadLimiter::new(t0);
        let mut verdicts = Vec::new();
        // 10 000 events every second: ten times the hard limit.
        for s in 0..10 {
            verdicts.push(l.on(10_000, t0 + Duration::from_secs(s)));
        }
        assert_eq!(verdicts[0], Verdict::Proceed);
        assert!(matches!(verdicts[2], Verdict::Pause(_)));
        assert!(verdicts.contains(&Verdict::Disconnect));
        // The fastest a paused, honest sender can go stays under the hard limit:
        // one maximum pause per frame of 5 000 events is 625 events per second.
        let mut l = ReadLimiter::new(t0);
        let mut now = t0;
        for _ in 0..40 {
            match l.on(5_000, now) {
                Verdict::Pause(d) => now += d,
                Verdict::Proceed => {}
                Verdict::Disconnect => panic!("an honest sender was disconnected"),
            }
        }
    }
}
