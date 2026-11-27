//! Peer manager: one Established TLS connection per trusted device (`docs/02` §2.2),
//! inbound acceptance (Established or Restricted), outbound dialing with backoff,
//! duplicate tie-break, and frame routing.

use super::connection::{self, ConnEvent, ConnHandle};
use super::enroll::RestrictedSession;
use super::framed::framed;
use super::handshake::{self, Authenticator, HandshakeError, HandshakeOutcome, PeerInfo};
use super::tls::{exporter, peer_device_id, TlsConfigs, EXPORTER_ENROLL, EXPORTER_HELLO};
use super::{ClaimedPeer, ConnectionRecord};
use crate::error::NetError;
use qtonz_proto::consts::{
    DIAL_BACKOFF_SECS, TCP_CONNECT_TIMEOUT_SECS, TLS_HANDSHAKE_TIMEOUT_SECS,
};
use qtonz_proto::hello::{AuthFailReason, ByeReason, Presence};
use qtonz_proto::{DeviceId, Frame};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, Notify, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

/// Where to find trusted devices (the core answers from its address cache).
pub trait AddressBook: Send + Sync + 'static {
    /// Devices we should keep a connection to.
    fn trusted_devices(&self) -> Vec<DeviceId>;
    /// Best-first addresses for a device.
    fn addresses(&self, device_id: &DeviceId) -> Vec<SocketAddrV4>;
}

#[derive(Clone, Debug)]
pub enum PeerEvent {
    ListenerBound {
        port: u16,
    },
    ListenerFailed {
        port: u16,
        error: String,
    },
    Connected {
        info: PeerInfo,
        direction: &'static str,
        remote: SocketAddr,
    },
    Disconnected {
        device_id: DeviceId,
        reason: String,
    },
    /// A connection was closed because the peer kept exceeding the hard event rate
    /// limit. Reported on its own, because the peer may reconnect at once: the new
    /// connection then replaces the closing one and no `Disconnected` is reported.
    RateLimited {
        device_id: DeviceId,
        reason: String,
    },
    Frame {
        device_id: DeviceId,
        frame: Frame,
    },
    Presence {
        device_id: DeviceId,
        presence: Presence,
    },
    /// Any attempt, for the connection log.
    Attempt(ConnectionRecord),
    /// An inbound TLS session from an unknown device that we accept for enrollment.
    /// The session itself is delivered through [`PeerManager::restricted_sessions`].
    RestrictedOpened {
        device_id: DeviceId,
        remote: SocketAddr,
    },
}

struct Backoff {
    next: Instant,
    idx: usize,
}

struct Inner {
    configs: RwLock<TlsConfigs>,
    auth: Arc<dyn Authenticator>,
    book: Arc<dyn AddressBook>,
    our_id: DeviceId,
    our_presence: Arc<StdMutex<Presence>>,
    conns: RwLock<HashMap<DeviceId, ConnHandle>>,
    dialing: StdMutex<std::collections::HashSet<DeviceId>>,
    backoff: StdMutex<HashMap<DeviceId, Backoff>>,
    /// Deny-cache after repeated authentication failures (doc 05 §8).
    denied: StdMutex<HashMap<IpAddr, Instant>>,
    /// Recent authentication failures per address: (first of the series, count).
    strikes: StdMutex<HashMap<IpAddr, (Instant, u32)>>,
    per_ip: StdMutex<HashMap<IpAddr, (Instant, u32)>>,
    events: broadcast::Sender<PeerEvent>,
    conn_events: mpsc::Sender<ConnEvent>,
    restricted_tx: mpsc::Sender<RestrictedSession>,
    restricted_active: AtomicUsize,
    /// Inbound connections that have not finished TLS and HELLO yet.
    handshaking: AtomicUsize,
    /// What a received frame costs against the per-connection event rate limit.
    frame_cost: StdMutex<Option<connection::FrameCost>>,
    running: AtomicBool,
    kick: Notify,
    tasks: StdMutex<Vec<JoinHandle<()>>>,
    bound_port: StdMutex<Option<u16>>,
}

#[derive(Clone)]
pub struct PeerManager {
    inner: Arc<Inner>,
}

const MAX_RESTRICTED: usize = 5;
/// Inbound handshakes in progress at once, from all addresses together (doc 05 §8).
/// Each is also bounded in time by the TLS and HELLO timeouts.
pub const MAX_PENDING_HANDSHAKES: usize = 64;
const DENY_TTL: Duration = Duration::from_secs(60);
/// Authentication failures from one address within [`DENY_TTL`] before it is refused.
const DENY_AFTER: u32 = 3;
const DIAL_TICK: Duration = Duration::from_secs(2);

impl PeerManager {
    /// Returns the manager and the receiver for inbound enrollment sessions.
    pub fn new(
        our_id: DeviceId,
        configs: TlsConfigs,
        auth: Arc<dyn Authenticator>,
        book: Arc<dyn AddressBook>,
    ) -> (Self, mpsc::Receiver<RestrictedSession>) {
        let (events, _) = broadcast::channel(1024);
        let (conn_tx, conn_rx) = mpsc::channel(1024);
        let (restricted_tx, restricted_rx) = mpsc::channel(8);
        let inner = Arc::new(Inner {
            configs: RwLock::new(configs),
            auth,
            book,
            our_id,
            our_presence: Arc::new(StdMutex::new(Presence::Online)),
            conns: RwLock::new(HashMap::new()),
            dialing: StdMutex::new(Default::default()),
            backoff: StdMutex::new(HashMap::new()),
            denied: StdMutex::new(HashMap::new()),
            strikes: StdMutex::new(HashMap::new()),
            per_ip: StdMutex::new(HashMap::new()),
            events,
            conn_events: conn_tx,
            restricted_tx,
            restricted_active: AtomicUsize::new(0),
            handshaking: AtomicUsize::new(0),
            frame_cost: StdMutex::new(None),
            running: AtomicBool::new(false),
            kick: Notify::new(),
            tasks: StdMutex::new(Vec::new()),
            bound_port: StdMutex::new(None),
        });
        let pm = Self { inner };
        pm.spawn_conn_event_pump(conn_rx);
        (pm, restricted_rx)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<PeerEvent> {
        self.inner.events.subscribe()
    }
    pub fn is_running(&self) -> bool {
        self.inner.running.load(Ordering::SeqCst)
    }
    pub fn bound_port(&self) -> Option<u16> {
        *self.inner.bound_port.lock().unwrap()
    }
    /// Say how many events a received frame carries, for the per-connection intake
    /// limit. Applies to connections established after the call.
    pub fn set_frame_cost(&self, cost: connection::FrameCost) {
        *self.inner.frame_cost.lock().unwrap() = Some(cost);
    }
    /// Inbound handshakes in progress right now.
    pub fn pending_handshakes(&self) -> usize {
        self.inner.handshaking.load(Ordering::Relaxed)
    }
    pub fn set_presence(&self, p: Presence) {
        *self.inner.our_presence.lock().unwrap() = p;
    }

    /// Swap TLS material (e.g. after enrollment changed what we present).
    pub async fn set_configs(&self, configs: TlsConfigs) {
        *self.inner.configs.write().await = configs;
    }

    pub async fn start(&self, port: u16) -> Result<(), NetError> {
        if self.is_running() {
            return Ok(());
        }
        let bind_addr = SocketAddr::from((crate::bind_ip(), port));
        let mut attempt = 0;
        let listener = loop {
            match TcpListener::bind(bind_addr).await {
                Ok(l) => break l,
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && attempt < 10 => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(e) => {
                    let _ = self.inner.events.send(PeerEvent::ListenerFailed {
                        port,
                        error: e.to_string(),
                    });
                    return Err(e.into());
                }
            }
        };
        let port = listener.local_addr()?.port();
        *self.inner.bound_port.lock().unwrap() = Some(port);
        self.inner.running.store(true, Ordering::SeqCst);
        info!(port, "peer manager listening (TLS 1.3)");
        let _ = self.inner.events.send(PeerEvent::ListenerBound { port });
        let tasks = vec![self.spawn_accept_loop(listener), self.spawn_dial_loop()];
        *self.inner.tasks.lock().unwrap() = tasks;
        Ok(())
    }

    pub async fn stop(&self) {
        if !self.is_running() {
            return;
        }
        self.inner.running.store(false, Ordering::SeqCst);
        let tasks: Vec<JoinHandle<()>> = self.inner.tasks.lock().unwrap().drain(..).collect();
        for t in tasks {
            t.abort();
            let _ = t.await;
        }
        let conns: Vec<ConnHandle> = self
            .inner
            .conns
            .write()
            .await
            .drain()
            .map(|(_, c)| c)
            .collect();
        for c in conns {
            c.close(ByeReason::AppExit).await;
        }
        *self.inner.bound_port.lock().unwrap() = None;
        info!("peer manager stopped");
    }

    /// Dial now (discovery saw a device, config changed, ...).
    pub fn kick(&self) {
        self.inner.kick.notify_one();
    }

    /// Forget backoff for a device so the next tick dials immediately.
    pub fn reset_backoff(&self, device_id: &DeviceId) {
        self.inner.backoff.lock().unwrap().remove(device_id);
        self.kick();
    }

    pub async fn connected(&self) -> Vec<ConnHandle> {
        self.inner.conns.read().await.values().cloned().collect()
    }

    pub async fn is_connected(&self, device_id: &DeviceId) -> bool {
        self.inner.conns.read().await.contains_key(device_id)
    }

    pub async fn send(&self, device_id: &DeviceId, frame: Frame) -> bool {
        let h = self.inner.conns.read().await.get(device_id).cloned();
        match h {
            Some(h) => h.send(frame).await,
            None => false,
        }
    }

    pub async fn broadcast(&self, frame: Frame) -> usize {
        let conns = self.connected().await;
        let mut n = 0;
        for c in conns {
            if c.send(frame.clone()).await {
                n += 1;
            }
        }
        n
    }

    pub async fn disconnect(&self, device_id: &DeviceId, reason: ByeReason) {
        let h = self.inner.conns.write().await.remove(device_id);
        if let Some(h) = h {
            h.close(reason).await;
        }
    }

    /* -------------------------------------------------------------- inbound */

    fn admit(&self, addr: SocketAddr) -> bool {
        let now = Instant::now();
        {
            let mut d = self.inner.denied.lock().unwrap();
            d.retain(|_, t| now.duration_since(*t) < DENY_TTL);
            if d.contains_key(&addr.ip()) {
                return false;
            }
        }
        let mut m = self.inner.per_ip.lock().unwrap();
        m.retain(|_, (t, _)| now.duration_since(*t) < Duration::from_secs(60));
        let e = m.entry(addr.ip()).or_insert((now, 0));
        if now.duration_since(e.0) >= Duration::from_secs(10) {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1 <= 5
    }

    /// Record an authentication failure from `ip`. An address is refused outright for
    /// [`DENY_TTL`] only after [`DENY_AFTER`] failures within that time.
    ///
    /// One failure is normal on a healthy network: a device that was enrolled a
    /// moment ago dials peers that have not received its directory entry yet.
    /// Refusing its address for a minute on the first failure kept new devices out
    /// of the mesh for that long. The local machine's own address is never refused:
    /// several instances on one computer share it, and anything that can connect
    /// from it already runs as a local user.
    fn deny(&self, ip: IpAddr) {
        if ip.is_loopback() {
            return;
        }
        let now = Instant::now();
        let mut strikes = self.inner.strikes.lock().unwrap();
        strikes.retain(|_, (t, _)| now.duration_since(*t) < DENY_TTL);
        let e = strikes.entry(ip).or_insert((now, 0));
        e.1 += 1;
        if e.1 >= DENY_AFTER {
            strikes.remove(&ip);
            self.inner.denied.lock().unwrap().insert(ip, now);
        }
    }

    fn spawn_accept_loop(&self, listener: TcpListener) -> JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, addr)) => {
                        if !me.admit(addr) {
                            debug!(%addr, "inbound refused (deny cache / rate limit)");
                            continue;
                        }
                        // Cap on handshakes in progress: beyond it the connection is
                        // closed at once, before any TLS work is spent on it.
                        let pending = me.inner.handshaking.fetch_add(1, Ordering::AcqRel);
                        let guard = PendingGuard(me.inner.clone());
                        if pending >= MAX_PENDING_HANDSHAKES {
                            warn!(%addr, pending, "inbound refused: too many handshakes in progress");
                            let _ = me.inner.events.send(PeerEvent::Attempt(ConnectionRecord {
                                direction: "accept".into(),
                                remote_addr: addr.to_string(),
                                phase: "tcp".into(),
                                ok: false,
                                detail: Some("too many handshakes in progress".into()),
                                claimed: None,
                                duration_ms: 0,
                            }));
                            continue;
                        }
                        let me2 = me.clone();
                        tokio::spawn(async move { me2.handle_inbound(stream, addr, guard).await });
                    }
                    Err(e) => {
                        warn!("accept failed: {e}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        })
    }

    async fn handle_inbound(&self, stream: TcpStream, addr: SocketAddr, pending: PendingGuard) {
        let started = Instant::now();
        let _ = stream.set_nodelay(true);
        let mut rec = ConnectionRecord {
            direction: "accept".into(),
            remote_addr: addr.to_string(),
            phase: "tcp".into(),
            ok: false,
            detail: None,
            claimed: None,
            duration_ms: 0,
        };
        let configs = self.inner.configs.read().await.clone();
        let tls = match tokio::time::timeout(
            Duration::from_secs(TLS_HANDSHAKE_TIMEOUT_SECS),
            configs.accept(stream),
        )
        .await
        {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                rec.phase = "tls".into();
                rec.detail = Some(format!("TLS rejected: {e}"));
                self.deny(addr.ip());
                return self.finish(rec, started);
            }
            Err(_) => {
                rec.phase = "tls".into();
                rec.detail = Some("TLS handshake timed out".into());
                return self.finish(rec, started);
            }
        };
        let Some(tls_id) = peer_device_id(tls.get_ref().1) else {
            rec.phase = "tls".into();
            rec.detail = Some("no client certificate".into());
            return self.finish(rec, started);
        };
        let Ok(ex) = exporter(tls.get_ref().1, EXPORTER_HELLO) else {
            return self.finish(rec, started);
        };
        let ex_enroll = exporter(tls.get_ref().1, EXPORTER_ENROLL).unwrap_or([0u8; 32]);
        rec.phase = "hello".into();
        let mut f = framed(tls);
        let outcome = handshake::server(&mut f, &ex, tls_id, &*self.inner.auth).await;
        // The handshake is over, whichever way it went: free the slot.
        drop(pending);
        match outcome {
            Ok(HandshakeOutcome::Established(info)) => {
                rec.phase = "established".into();
                rec.ok = true;
                rec.claimed = Some(claimed(&info));
                self.finish(rec, started);
                self.install(f, info, "accept", addr).await;
            }
            Ok(HandshakeOutcome::Restricted { device_id, hello }) => {
                if self.inner.restricted_active.load(Ordering::Relaxed) >= MAX_RESTRICTED {
                    rec.phase = "restricted".into();
                    rec.detail = Some("too many enrollment sessions".into());
                    return self.finish(rec, started);
                }
                rec.phase = "restricted".into();
                rec.ok = true;
                rec.detail = Some("enrollment session".into());
                self.finish(rec, started);
                let _ = self.inner.events.send(PeerEvent::RestrictedOpened {
                    device_id,
                    remote: addr,
                });
                let session = RestrictedSession {
                    device_id,
                    hello,
                    remote: addr,
                    exporter_enroll: ex_enroll,
                    stream: f,
                    guard: RestrictedGuard(self.inner.clone()),
                };
                self.inner.restricted_active.fetch_add(1, Ordering::Relaxed);
                if self.inner.restricted_tx.try_send(session).is_err() {
                    warn!(%addr, "no enrollment handler available; dropping restricted session");
                }
            }
            Err(HandshakeError::Rejected(reason)) => {
                rec.detail = Some(format!("rejected: {reason:?}"));
                self.deny(addr.ip());
                self.finish(rec, started);
            }
            Err(HandshakeError::RefusedByPeer(reason)) => {
                rec.detail = Some(format!("peer refused us: {reason:?}"));
                self.finish(rec, started);
            }
            Err(HandshakeError::Net(e)) => {
                rec.detail = Some(e.to_string());
                self.finish(rec, started);
            }
        }
    }

    fn finish(&self, mut rec: ConnectionRecord, started: Instant) {
        rec.duration_ms = started.elapsed().as_millis() as u32;
        let _ = self.inner.events.send(PeerEvent::Attempt(rec));
    }

    /* ------------------------------------------------------------- outbound */

    fn spawn_dial_loop(&self) -> JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(DIAL_TICK) => {}
                    _ = me.inner.kick.notified() => {}
                }
                let now = Instant::now();
                let targets = me.inner.book.trusted_devices();
                for id in targets {
                    if id == me.inner.our_id || me.is_connected(&id).await {
                        continue;
                    }
                    if me.inner.dialing.lock().unwrap().contains(&id) {
                        continue;
                    }
                    if me
                        .inner
                        .backoff
                        .lock()
                        .unwrap()
                        .get(&id)
                        .is_some_and(|b| b.next > now)
                    {
                        continue;
                    }
                    let addrs = me.inner.book.addresses(&id);
                    if addrs.is_empty() {
                        continue;
                    }
                    me.inner.dialing.lock().unwrap().insert(id);
                    let me2 = me.clone();
                    tokio::spawn(async move {
                        let ok = me2.dial(id, addrs).await;
                        me2.inner.dialing.lock().unwrap().remove(&id);
                        let mut b = me2.inner.backoff.lock().unwrap();
                        if ok {
                            b.remove(&id);
                        } else {
                            let idx = b
                                .get(&id)
                                .map(|x| (x.idx + 1).min(DIAL_BACKOFF_SECS.len() - 1))
                                .unwrap_or(0);
                            let secs =
                                DIAL_BACKOFF_SECS[idx] as f64 * (0.8 + rand::random::<f64>() * 0.4);
                            b.insert(
                                id,
                                Backoff {
                                    next: Instant::now() + Duration::from_secs_f64(secs),
                                    idx,
                                },
                            );
                        }
                    });
                }
            }
        })
    }

    /// Try each address in order until one yields an Established session.
    async fn dial(&self, expected: DeviceId, addrs: Vec<SocketAddrV4>) -> bool {
        for a in addrs {
            match self.dial_one(expected, SocketAddr::V4(a)).await {
                Ok(()) => return true,
                Err(e) => debug!(device = %expected.short(), addr = %a, "dial failed: {e}"),
            }
        }
        false
    }

    async fn dial_one(&self, expected: DeviceId, addr: SocketAddr) -> Result<(), NetError> {
        let started = Instant::now();
        let mut rec = ConnectionRecord {
            direction: "dial".into(),
            remote_addr: addr.to_string(),
            phase: "tcp".into(),
            ok: false,
            detail: None,
            claimed: None,
            duration_ms: 0,
        };
        let stream = match tokio::time::timeout(
            Duration::from_secs(TCP_CONNECT_TIMEOUT_SECS),
            TcpStream::connect(addr),
        )
        .await
        {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                rec.detail = Some(e.to_string());
                self.finish(rec, started);
                return Err(e.into());
            }
            Err(_) => {
                rec.detail = Some("connect timed out".into());
                self.finish(rec, started);
                return Err(NetError::Timeout(Duration::from_secs(
                    TCP_CONNECT_TIMEOUT_SECS,
                )));
            }
        };
        let _ = stream.set_nodelay(true);
        let configs = self.inner.configs.read().await.clone();
        rec.phase = "tls".into();
        let tls = match tokio::time::timeout(
            Duration::from_secs(TLS_HANDSHAKE_TIMEOUT_SECS),
            configs.connect(stream),
        )
        .await
        {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                rec.detail = Some(format!("TLS failed: {e}"));
                self.finish(rec, started);
                return Err(e);
            }
            Err(_) => {
                rec.detail = Some("TLS handshake timed out".into());
                self.finish(rec, started);
                return Err(NetError::Timeout(Duration::from_secs(
                    TLS_HANDSHAKE_TIMEOUT_SECS,
                )));
            }
        };
        let tls_id = peer_device_id(tls.get_ref().1).ok_or(NetError::Closed)?;
        if tls_id != expected {
            rec.detail = Some(format!(
                "address answered with device {} instead of {}",
                tls_id.short(),
                expected.short()
            ));
            self.finish(rec, started);
            return Err(NetError::Config("unexpected device at address".into()));
        }
        let ex = exporter(tls.get_ref().1, EXPORTER_HELLO)?;
        rec.phase = "hello".into();
        let mut f = framed(tls);
        match handshake::client(&mut f, &ex, tls_id, &*self.inner.auth).await {
            Ok(HandshakeOutcome::Established(info)) => {
                rec.phase = "established".into();
                rec.ok = true;
                rec.claimed = Some(claimed(&info));
                self.finish(rec, started);
                self.install(f, info, "dial", addr).await;
                Ok(())
            }
            Ok(HandshakeOutcome::Restricted { .. }) => {
                rec.detail = Some("peer is not authorized (enrollment pending)".into());
                self.finish(rec, started);
                Err(NetError::Config("peer not authorized".into()))
            }
            Err(e) => {
                rec.detail = Some(e.to_string());
                self.finish(rec, started);
                Err(match e {
                    HandshakeError::Net(n) => n,
                    other => NetError::Config(other.to_string()),
                })
            }
        }
    }

    /* ------------------------------------------------------------- registry */

    /// Register an Established connection, applying the duplicate tie-break
    /// (`docs/02` §2.2): the side with the smaller device id keeps the connection *it
    /// dialed*; the other side keeps the one it accepted.
    async fn install<S>(
        &self,
        stream: super::framed::FramedStream<S>,
        info: PeerInfo,
        direction: &'static str,
        remote: SocketAddr,
    ) where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let id = info.device_id;
        let handle = connection::spawn(
            stream,
            info.clone(),
            direction,
            remote,
            self.inner.our_presence.clone(),
            self.inner.conn_events.clone(),
            self.inner.frame_cost.lock().unwrap().clone(),
        );
        let mut conns = self.inner.conns.write().await;
        if let Some(existing) = conns.get(&id).cloned() {
            let we_are_smaller = self.inner.our_id < id;
            let keep_new = match (we_are_smaller, direction) {
                (true, "dial") => true,
                (true, _) => false,
                (false, "accept") => true,
                (false, _) => false,
            };
            if keep_new {
                debug!(device = %id.short(), "replacing duplicate connection");
                conns.insert(id, handle);
                drop(conns);
                existing.close(ByeReason::DuplicateConnection).await;
            } else {
                debug!(device = %id.short(), "dropping duplicate connection");
                drop(conns);
                handle.close(ByeReason::DuplicateConnection).await;
                return;
            }
        } else {
            conns.insert(id, handle);
            drop(conns);
        }
        info!(device = %id.short(), employee = %info.employee_id, direction, %remote, "peer connected");
        let _ = self.inner.events.send(PeerEvent::Connected {
            info,
            direction,
            remote,
        });
    }

    fn spawn_conn_event_pump(&self, mut rx: mpsc::Receiver<ConnEvent>) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                match ev {
                    ConnEvent::Frame { device_id, frame } => {
                        let _ = inner.events.send(PeerEvent::Frame { device_id, frame });
                    }
                    ConnEvent::Presence {
                        device_id,
                        presence,
                    } => {
                        let _ = inner.events.send(PeerEvent::Presence {
                            device_id,
                            presence,
                        });
                    }
                    ConnEvent::Closed { device_id, reason } => {
                        if reason.starts_with(connection::RATE_LIMIT_REASON) {
                            let _ = inner.events.send(PeerEvent::RateLimited {
                                device_id,
                                reason: reason.clone(),
                            });
                        }
                        // Only remove if the registry still points at a closed handle
                        // (a replacement may already be installed).
                        let mut conns = inner.conns.write().await;
                        let remove = conns.get(&device_id).is_some_and(|h| h.is_closed());
                        if remove {
                            conns.remove(&device_id);
                        }
                        drop(conns);
                        if remove {
                            let _ = inner
                                .events
                                .send(PeerEvent::Disconnected { device_id, reason });
                            inner.kick.notify_one();
                        }
                    }
                }
            }
        });
    }
}

/// Frees a slot in the cap on handshakes in progress when dropped.
struct PendingGuard(Arc<Inner>);
impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.0.handshaking.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Decrements the restricted-session counter when the session is dropped.
pub struct RestrictedGuard(Arc<Inner>);
impl Drop for RestrictedGuard {
    fn drop(&mut self) {
        self.0.restricted_active.fetch_sub(1, Ordering::Relaxed);
    }
}

fn claimed(info: &PeerInfo) -> ClaimedPeer {
    ClaimedPeer {
        device_id: info.device_id.to_hex(),
        fingerprint: info.device_id.fingerprint(),
        org_id: String::new(),
        employee_id: Some(info.employee_id.to_string()),
        display_name: Some(info.display_name.clone()),
        app_version: info.app_version.clone(),
        protocol_version: qtonz_proto::PROTOCOL_VERSION,
        msg_port: info.listen_ports.msg,
        file_port: info.listen_ports.file,
        capabilities: info.capabilities.clone(),
        verified: true,
    }
}

/// Reason codes a caller may map to the UI.
pub fn describe_auth_fail(r: AuthFailReason) -> &'static str {
    match r {
        AuthFailReason::IncompatibleVersion => "incompatible protocol version",
        AuthFailReason::UnknownDevice => "device is not authorized",
        AuthFailReason::OrgMismatch => "different organization",
        AuthFailReason::BadAuthCert => "invalid authorization",
        AuthFailReason::Revoked => "device revoked",
        AuthFailReason::EmployeeDeactivated => "employee deactivated",
        AuthFailReason::BadSignature => "bad signature",
        AuthFailReason::DeviceIdMismatch => "device id mismatch",
        AuthFailReason::RateLimited => "rate limited",
        AuthFailReason::EnrollmentNotAccepted => "enrollment not accepted",
        AuthFailReason::Internal => "internal error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::handshake::testing::StaticAuth;
    use crate::transport::tls::{testing::MapOracle, TrustDecision};
    use qtonz_identity::tls_cert::make_tls_identity;
    use qtonz_identity::DeviceKey;
    use qtonz_proto::FrameType;
    use std::net::Ipv4Addr;

    struct Book(StdMutex<HashMap<DeviceId, Vec<SocketAddrV4>>>);
    impl AddressBook for Book {
        fn trusted_devices(&self) -> Vec<DeviceId> {
            self.0.lock().unwrap().keys().copied().collect()
        }
        fn addresses(&self, d: &DeviceId) -> Vec<SocketAddrV4> {
            self.0.lock().unwrap().get(d).cloned().unwrap_or_default()
        }
    }

    async fn make(
        key: DeviceKey,
        other: &DeviceKey,
        other_port: Option<u16>,
    ) -> (PeerManager, Arc<StaticAuth>) {
        crate::BIND_LOOPBACK_ONLY.store(true, Ordering::Relaxed);
        let oracle = MapOracle::new(false);
        oracle.set(other.device_id(), TrustDecision::Trusted);
        let auth = StaticAuth::new(key.clone(), 0);
        auth.trust(other, "QT-X");
        let configs = TlsConfigs::build(&make_tls_identity(&key).unwrap(), oracle).unwrap();
        let mut map = HashMap::new();
        if let Some(p) = other_port {
            map.insert(
                other.device_id(),
                vec![SocketAddrV4::new(Ipv4Addr::LOCALHOST, p)],
            );
        }
        let (pm, _rx) = PeerManager::new(
            key.device_id(),
            configs,
            auth.clone(),
            Arc::new(Book(StdMutex::new(map))),
        );
        (pm, auth)
    }

    async fn wait_connected(pm: &PeerManager, id: DeviceId) -> bool {
        for _ in 0..100 {
            if pm.is_connected(&id).await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// A connected pair: A dials B.
    async fn pair() -> (PeerManager, PeerManager, DeviceId, DeviceId) {
        let ka = DeviceKey::generate();
        let kb = DeviceKey::generate();
        let (b, _) = make(kb.clone(), &ka, None).await;
        b.start(0).await.unwrap();
        let (a, _) = make(ka.clone(), &kb, b.bound_port()).await;
        (a, b, ka.device_id(), kb.device_id())
    }

    async fn next_disconnect(rx: &mut broadcast::Receiver<PeerEvent>, of: DeviceId) -> String {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(PeerEvent::Disconnected { device_id, reason }) = rx.recv().await {
                    if device_id == of {
                        return reason;
                    }
                }
            }
        })
        .await
        .expect("no disconnect event")
    }

    #[tokio::test]
    async fn handshakes_in_progress_are_capped_and_slots_are_freed() {
        let (a, b, ida, idb) = pair().await;
        let mut rx_b = b.subscribe();

        // Every slot taken (as by 64 connections that opened and then said nothing).
        b.inner
            .handshaking
            .store(MAX_PENDING_HANDSHAKES, Ordering::SeqCst);
        a.start(0).await.unwrap();
        a.kick();
        let refused = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(PeerEvent::Attempt(r)) = rx_b.recv().await {
                    if !r.ok {
                        return r.detail.unwrap_or_default();
                    }
                }
            }
        })
        .await
        .expect("the connection was not refused");
        assert!(refused.contains("too many handshakes"), "{refused}");
        assert!(!b.is_connected(&ida).await);
        assert_eq!(
            b.pending_handshakes(),
            MAX_PENDING_HANDSHAKES,
            "a refused connection must not leak or free a slot"
        );

        // Slots free again: the same peer gets in, and its own slot is returned.
        b.inner.handshaking.store(0, Ordering::SeqCst);
        a.reset_backoff(&idb);
        assert!(wait_connected(&b, ida).await, "B did not accept A");
        assert_eq!(b.pending_handshakes(), 0);
        a.stop().await;
        b.stop().await;
    }

    #[tokio::test]
    async fn event_flood_is_slowed_then_disconnected() {
        // Slow read: a frame slightly over the burst allowance pauses reading.
        let (a, b, ida, idb) = pair().await;
        b.set_frame_cost(Arc::new(|f: &Frame| {
            if f.ty == FrameType::SyncDone {
                connection::EVENT_BURST + 100
            } else {
                0
            }
        }));
        let mut rx_b = b.subscribe();
        a.start(0).await.unwrap();
        a.kick();
        assert!(wait_connected(&a, idb).await);
        assert!(wait_connected(&b, ida).await);
        a.send(&idb, Frame::empty(FrameType::SyncDone)).await;
        a.send(&idb, Frame::empty(FrameType::SyncDone)).await;
        let mut seen = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            while seen.len() < 2 {
                if let Ok(PeerEvent::Frame { device_id, .. }) = rx_b.recv().await {
                    if device_id == ida {
                        seen.push(Instant::now());
                    }
                }
            }
        })
        .await
        .expect("frames not delivered");
        let gap = seen[1].duration_since(seen[0]);
        // 100 events over the allowance at 200 per second is half a second.
        assert!(
            gap >= Duration::from_millis(400),
            "second frame was read after {gap:?}"
        );
        assert!(b.is_connected(&ida).await, "slow read must not disconnect");
        a.stop().await;
        b.stop().await;

        // Hard limit: far more than the burst plus the sustained allowance.
        let (a, b, ida, idb) = pair().await;
        b.set_frame_cost(Arc::new(|f: &Frame| {
            if f.ty == FrameType::SyncDone {
                100_000
            } else {
                0
            }
        }));
        let mut rx_a = a.subscribe();
        let mut rx_b = b.subscribe();
        a.start(0).await.unwrap();
        a.kick();
        assert!(wait_connected(&a, idb).await);
        assert!(wait_connected(&b, ida).await);
        a.send(&idb, Frame::empty(FrameType::SyncDone)).await;
        // B reports the limit whether or not A has already reconnected by the time
        // the closed connection is cleaned up (A redials as soon as it reads the BYE).
        let why_b = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(PeerEvent::RateLimited { device_id, reason }) = rx_b.recv().await {
                    if device_id == ida {
                        return reason;
                    }
                }
            }
        })
        .await
        .expect("the rate limit was not reported");
        assert!(why_b.starts_with(connection::RATE_LIMIT_REASON), "{why_b}");
        let why_a = next_disconnect(&mut rx_a, idb).await;
        assert!(why_a.contains("ProtocolError"), "{why_a}");
        a.stop().await;
        b.stop().await;
    }

    #[tokio::test]
    async fn two_managers_connect_exchange_frames_and_dedupe() {
        let ka = DeviceKey::generate();
        let kb = DeviceKey::generate();
        let (b, _) = make(kb.clone(), &ka, None).await;
        b.start(0).await.unwrap();
        let pb = b.bound_port().unwrap();
        let (a, _) = make(ka.clone(), &kb, Some(pb)).await;
        let mut rx_b = b.subscribe();
        a.start(0).await.unwrap();
        a.kick();
        assert!(
            wait_connected(&a, kb.device_id()).await,
            "A did not connect to B"
        );
        assert!(
            wait_connected(&b, ka.device_id()).await,
            "B did not register A"
        );

        // A frame from A arrives at B.
        a.send(&kb.device_id(), Frame::empty(FrameType::SyncDone))
            .await;
        let got = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(PeerEvent::Frame { device_id, frame }) = rx_b.recv().await {
                    if device_id == ka.device_id() {
                        return frame.ty;
                    }
                }
            }
        })
        .await
        .expect("frame not delivered");
        assert_eq!(got, FrameType::SyncDone);

        // Exactly one connection per side even if both dial.
        assert_eq!(a.connected().await.len(), 1);
        assert_eq!(b.connected().await.len(), 1);

        // Disconnect with BYE is observed on the other side and reconnect follows.
        a.disconnect(&kb.device_id(), ByeReason::Reconfig).await;
        let dc = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(PeerEvent::Disconnected { device_id, reason }) = rx_b.recv().await {
                    if device_id == ka.device_id() {
                        return reason;
                    }
                }
            }
        })
        .await
        .expect("no disconnect event");
        assert!(dc.contains("BYE"), "{dc}");
        assert!(
            wait_connected(&a, kb.device_id()).await,
            "A did not reconnect"
        );
        a.stop().await;
        b.stop().await;
    }

    #[tokio::test]
    async fn untrusted_dialer_is_rejected_and_denied() {
        let ka = DeviceKey::generate();
        let kb = DeviceKey::generate();
        let kc = DeviceKey::generate(); // B does not trust C
        let (b, _) = make(kb.clone(), &ka, None).await;
        b.start(0).await.unwrap();
        let pb = b.bound_port().unwrap();
        let (c, _) = make(kc.clone(), &kb, Some(pb)).await;
        let mut rx_b = b.subscribe();
        c.start(0).await.unwrap();
        c.kick();
        let attempt = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(PeerEvent::Attempt(r)) = rx_b.recv().await {
                    if r.direction == "accept" {
                        return r;
                    }
                }
            }
        })
        .await
        .expect("no attempt recorded");
        assert!(!attempt.ok, "{attempt:?}");
        assert_eq!(attempt.phase, "tls", "{attempt:?}");
        assert!(!c.is_connected(&kb.device_id()).await);
        c.stop().await;
        b.stop().await;
    }
}
