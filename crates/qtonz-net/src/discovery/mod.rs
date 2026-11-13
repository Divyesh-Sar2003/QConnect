//! UDP discovery engine (`docs/03-discovery-and-multi-vlan.md`).
//!
//! Answers one question: *which IP:port candidates might be running QTONZ CONNECT for
//! my organization?* A validated packet becomes a [`Candidate`] event; nothing here
//! grants trust (that is the TLS handshake + authorization of Phase 5).
//!
//! * [`socket`]   — wildcard listener + one socket per eligible interface
//! * [`sender`]   — announce schedule (burst, interval with jitter) and target set
//! * [`receiver`] — pure packet validation/classification
//! * [`relay`]    — re-broadcast across a multi-homed host's other subnets
//! * [`stats`]    — counters for diagnostics

pub mod receiver;
pub mod relay;
pub mod sender;
pub mod socket;
pub mod stats;

use crate::config::DiscoveryConfig;
use crate::ifaces::InterfaceWatcher;
use qtonz_identity::DeviceKey;
use qtonz_proto::consts::*;
use qtonz_proto::discovery::{Announce, Probe, QdpPacket, Relay};
use qtonz_proto::{DeviceId, EmployeeId, OrgId};
use receiver::{Context, PacketKind, RateLimiter, Verdict};
use sender::Target;
use serde::{Deserialize, Serialize};
use socket::SocketSet;
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, Notify, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};
use ts_rs::TS;

pub use stats::DiscoveryStats;

/// What this device puts into its announces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalInfo {
    /// `OrgId::ZERO` until enrolled.
    pub org_id: OrgId,
    pub employee_id: Option<EmployeeId>,
    pub display_name: String,
    pub msg_port: u16,
    pub file_port: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CandidateSource {
    Direct,
    Relayed,
}

/// A validated discovery packet from another device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Candidate {
    #[ts(type = "string")]
    pub device_id: DeviceId,
    #[ts(type = "number[]")]
    pub pubkey: Vec<u8>,
    #[ts(type = "string")]
    pub org_id: OrgId,
    #[ts(type = "string | null")]
    pub employee_id: Option<EmployeeId>,
    pub display_name: String,
    #[ts(type = "string")]
    pub ip: Ipv4Addr,
    pub msg_port: u16,
    pub file_port: u16,
    pub proto_version: u16,
    #[ts(type = "number")]
    pub boot_id: u64,
    pub source: CandidateSource,
    #[ts(type = "string | null")]
    pub relayed_by: Option<DeviceId>,
    pub kind: PacketKind,
    /// Interface the packet arrived on (`None` = wildcard socket).
    pub received_on: Option<String>,
    #[ts(type = "number")]
    pub received_ms: u64,
}

#[derive(Clone, Debug)]
pub enum DiscoveryEvent {
    Started {
        port: u16,
        sockets: usize,
    },
    Stopped,
    /// A validated packet from another device.
    Seen(Candidate),
    /// Our own probe came back (loopback self-test).
    OwnEcho {
        from: Ipv4Addr,
    },
    /// Periodic statistics snapshot.
    Stats(DiscoveryStats),
}

/// Result of the loopback self-test (`docs/03` §8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LoopbackTestResult {
    pub ok: bool,
    pub sent_to: Vec<String>,
    pub echoed_from: Vec<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastTargetResult {
    pub label: String,
    pub target: String,
    pub replies: u32,
    pub responders: Vec<String>,
}

/// Result of the broadcast test (`docs/03` §8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastTestResult {
    pub targets: Vec<BroadcastTargetResult>,
    pub total_replies: u32,
    pub distinct_devices: u32,
    pub duration_ms: u32,
}

const SEEN_NONCE_TTL: Duration = Duration::from_secs(30);
const REPLY_THROTTLE: Duration = Duration::from_secs(5);
const STATS_INTERVAL: Duration = Duration::from_secs(5);
const RECV_BUF: usize = 2048;

struct Inner {
    key: DeviceKey,
    device_id: DeviceId,
    boot_id: u64,
    local: RwLock<LocalInfo>,
    cfg: RwLock<DiscoveryConfig>,
    ifaces: Arc<InterfaceWatcher>,
    stats: Arc<stats::Stats>,
    sockets: RwLock<Option<Arc<SocketSet>>>,
    /// Extra unicast targets (manual peers, cached addresses).
    unicast_targets: RwLock<Vec<SocketAddrV4>>,
    tx: broadcast::Sender<DiscoveryEvent>,
    kick: Notify,
    running: AtomicBool,
    /// Long-lived tasks: sender loop, interface watch, stats.
    service_tasks: StdMutex<Vec<JoinHandle<()>>>,
    /// Per-socket receiver tasks and burst tasks; replaced on rebind.
    socket_tasks: StdMutex<Vec<JoinHandle<()>>>,
    rate: StdMutex<RateLimiter>,
    seen_nonces: StdMutex<HashMap<(DeviceId, u64), Instant>>,
    reply_throttle: StdMutex<HashMap<DeviceId, Instant>>,
    echoes: StdMutex<Vec<(Ipv4Addr, Instant)>>,
}

/// Handle to the discovery engine. Cheap to clone.
#[derive(Clone)]
pub struct DiscoveryEngine {
    inner: Arc<Inner>,
}

impl DiscoveryEngine {
    pub fn new(
        key: DeviceKey,
        local: LocalInfo,
        cfg: DiscoveryConfig,
        ifaces: Arc<InterfaceWatcher>,
    ) -> Self {
        let (tx, _) = broadcast::channel(512);
        let device_id = key.device_id();
        Self {
            inner: Arc::new(Inner {
                key,
                device_id,
                boot_id: rand::random(),
                local: RwLock::new(local),
                cfg: RwLock::new(cfg),
                ifaces,
                stats: Arc::new(stats::Stats::default()),
                sockets: RwLock::new(None),
                unicast_targets: RwLock::new(Vec::new()),
                tx,
                kick: Notify::new(),
                running: AtomicBool::new(false),
                service_tasks: StdMutex::new(Vec::new()),
                socket_tasks: StdMutex::new(Vec::new()),
                rate: StdMutex::new(RateLimiter::default()),
                seen_nonces: StdMutex::new(HashMap::new()),
                reply_throttle: StdMutex::new(HashMap::new()),
                echoes: StdMutex::new(Vec::new()),
            }),
        }
    }

    pub fn device_id(&self) -> DeviceId {
        self.inner.device_id
    }
    pub fn boot_id(&self) -> u64 {
        self.inner.boot_id
    }
    pub fn subscribe(&self) -> broadcast::Receiver<DiscoveryEvent> {
        self.inner.tx.subscribe()
    }
    pub fn is_running(&self) -> bool {
        self.inner.running.load(Ordering::SeqCst)
    }
    pub fn stats(&self) -> DiscoveryStats {
        self.inner.stats.snapshot()
    }

    /* ------------------------------------------------------------- lifecycle */

    /// Bind sockets and start all tasks. Idempotent.
    pub async fn start(&self) -> Result<(), crate::NetError> {
        if self.is_running() {
            return Ok(());
        }
        let port = self.inner.cfg.read().await.discovery_port;
        self.inner.running.store(true, Ordering::SeqCst);
        let sockets = match self.rebind().await {
            Ok(n) => n,
            Err(e) => {
                self.inner.running.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        self.inner.stats.set_started(crate::now_ms(), port);
        let tasks = vec![
            self.spawn_sender_loop(),
            self.spawn_iface_watch(),
            self.spawn_stats_loop(),
        ];
        *self.inner.service_tasks.lock().unwrap() = tasks;
        info!(port, sockets, "discovery engine started");
        let _ = self
            .inner
            .tx
            .send(DiscoveryEvent::Started { port, sockets });
        Ok(())
    }

    /// Stop all tasks and close sockets. Idempotent.
    pub async fn stop(&self) {
        if !self.is_running() {
            return;
        }
        self.inner.running.store(false, Ordering::SeqCst);
        for t in self.inner.service_tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        for t in self.inner.socket_tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        *self.inner.sockets.write().await = None;
        self.inner.stats.set_stopped();
        info!("discovery engine stopped");
        let _ = self.inner.tx.send(DiscoveryEvent::Stopped);
    }

    /// Apply a new configuration. Rebinds sockets if the port changed.
    pub async fn apply_config(&self, cfg: DiscoveryConfig) -> Result<(), crate::NetError> {
        let port_changed = self.inner.cfg.read().await.discovery_port != cfg.discovery_port;
        *self.inner.cfg.write().await = cfg;
        if self.is_running() {
            if port_changed {
                self.stop().await;
                self.start().await?;
            } else {
                self.inner.kick.notify_one();
            }
        }
        Ok(())
    }

    pub async fn set_local_info(&self, local: LocalInfo) {
        *self.inner.local.write().await = local;
        self.inner.kick.notify_one();
    }

    /// Replace the unicast target list (manual peers + cached addresses).
    pub async fn set_unicast_targets(&self, targets: Vec<SocketAddrV4>) {
        let mut dedup: Vec<SocketAddrV4> = Vec::new();
        for a in targets {
            if !dedup.contains(&a) {
                dedup.push(a);
            }
        }
        *self.inner.unicast_targets.write().await = dedup;
    }

    /// Send a PROBE to every target now (user clicked Refresh). Returns packets sent.
    pub async fn probe_now(&self) -> Result<usize, crate::NetError> {
        self.send_round(PacketKind::Probe).await
    }

    /* ----------------------------------------------------------- diagnostics */

    /// Loopback self-test: PROBE our own address on every eligible interface and check
    /// the listener receives it. Failure means inbound UDP on the discovery port is
    /// blocked locally (firewall) or the socket is not bound as expected.
    pub async fn loopback_test(&self, wait: Duration) -> LoopbackTestResult {
        let fail = |message: String| LoopbackTestResult {
            ok: false,
            sent_to: vec![],
            echoed_from: vec![],
            message,
        };
        let Some(set) = self.inner.sockets.read().await.clone() else {
            return fail("discovery engine is not running".into());
        };
        self.inner.echoes.lock().unwrap().clear();
        let port = set.port();
        let targets: Vec<SocketAddrV4> = if crate::bind_ip().is_loopback() {
            // Test hook: sockets are bound to loopback only.
            vec![SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)]
        } else {
            self.inner
                .ifaces
                .current()
                .await
                .into_iter()
                .filter(|i| i.eligible)
                .filter_map(|i| i.ipv4)
                .map(|ip| SocketAddrV4::new(ip, port))
                .collect()
        };
        if targets.is_empty() {
            return fail("no eligible interface with an IPv4 address".into());
        }
        let bytes = match QdpPacket::Probe(self.build_probe().await).encode() {
            Ok(b) => b,
            Err(e) => return fail(e.to_string()),
        };
        for t in &targets {
            match set.wildcard().send_to(&bytes, SocketAddr::V4(*t)).await {
                Ok(_) => self
                    .inner
                    .stats
                    .inc_sent(PacketKind::Probe, None, crate::now_ms()),
                Err(e) => warn!(target = %t, "loopback probe send failed: {e}"),
            }
        }
        tokio::time::sleep(wait).await;
        let mut echoed: Vec<String> = self
            .inner
            .echoes
            .lock()
            .unwrap()
            .iter()
            .map(|(ip, _)| ip.to_string())
            .collect();
        echoed.sort();
        echoed.dedup();
        let ok = !echoed.is_empty();
        LoopbackTestResult {
            ok,
            sent_to: targets.iter().map(|t| t.to_string()).collect(),
            echoed_from: echoed,
            message: if ok {
                "The discovery listener receives packets addressed to this host.".into()
            } else {
                format!(
                    "No echo within {} ms: inbound UDP {port} is probably blocked by the local firewall.",
                    wait.as_millis()
                )
            },
        }
    }

    /// Broadcast test: PROBE every target and count the replies each target produced.
    pub async fn broadcast_test(
        &self,
        wait: Duration,
    ) -> Result<BroadcastTestResult, crate::NetError> {
        let started = Instant::now();
        let mut rx = self.subscribe();
        let targets = self.targets().await;
        self.send_round(PacketKind::Probe).await?;
        let deadline = tokio::time::sleep(wait);
        tokio::pin!(deadline);
        let mut replies: Vec<Candidate> = Vec::new();
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                ev = rx.recv() => match ev {
                    Ok(DiscoveryEvent::Seen(c)) => replies.push(c),
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        }
        let mut results: Vec<BroadcastTargetResult> = targets
            .iter()
            .map(|t| BroadcastTargetResult {
                label: t.label.clone(),
                target: t.addr.to_string(),
                replies: 0,
                responders: vec![],
            })
            .collect();
        let mut distinct: HashSet<DeviceId> = HashSet::new();
        for c in &replies {
            distinct.insert(c.device_id);
            if let Some(idx) = targets.iter().position(|t| t.contains(c.ip)) {
                results[idx].replies += 1;
                let who = if c.display_name.is_empty() {
                    c.ip.to_string()
                } else {
                    format!("{} ({})", c.ip, c.display_name)
                };
                if !results[idx].responders.contains(&who) {
                    results[idx].responders.push(who);
                }
            }
        }
        Ok(BroadcastTestResult {
            targets: results,
            total_replies: replies.len() as u32,
            distinct_devices: distinct.len() as u32,
            duration_ms: started.elapsed().as_millis() as u32,
        })
    }

    /* ------------------------------------------------------------- internals */

    /// (Re)bind the socket set for the current interfaces and restart the receiver
    /// tasks plus an announce burst. Returns the number of sockets.
    async fn rebind(&self) -> Result<usize, crate::NetError> {
        let port = self.inner.cfg.read().await.discovery_port;
        let ifaces = self.inner.ifaces.current().await;
        let set = Arc::new(SocketSet::bind(port, &ifaces).await?);
        for t in self.inner.socket_tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        let mut tasks: Vec<JoinHandle<()>> = set
            .all()
            .into_iter()
            .map(|(sock, iface)| self.spawn_receiver(sock, iface))
            .collect();
        *self.inner.sockets.write().await = Some(set.clone());
        tasks.push(self.spawn_burst());
        let n = tasks.len() - 1;
        *self.inner.socket_tasks.lock().unwrap() = tasks;
        Ok(n)
    }

    async fn targets(&self) -> Vec<Target> {
        let cfg = self.inner.cfg.read().await.clone();
        let ifaces = self.inner.ifaces.current().await;
        let unicast = self.inner.unicast_targets.read().await.clone();
        sender::build_targets(&cfg, &ifaces, &unicast)
    }

    async fn build_announce(&self) -> Announce {
        let local = self.inner.local.read().await.clone();
        let mut a = Announce {
            org_id: local.org_id,
            device_id: self.inner.device_id,
            pubkey: self.inner.key.public_key_bytes().to_vec(),
            employee_id: local.employee_id,
            display_name: local
                .display_name
                .chars()
                .take(QDP_MAX_DISPLAY_NAME)
                .collect(),
            msg_port: local.msg_port,
            file_port: local.file_port,
            proto_version: PROTOCOL_VERSION,
            boot_id: self.inner.boot_id,
            ts_ms: crate::now_ms(),
            nonce: rand::random(),
            sig: vec![],
        };
        a.sig = self
            .inner
            .key
            .sign(&a.signing_bytes().unwrap_or_default())
            .to_vec();
        a
    }

    async fn build_probe(&self) -> Probe {
        let local = self.inner.local.read().await.clone();
        let mut p = Probe {
            org_id: local.org_id,
            device_id: self.inner.device_id,
            pubkey: self.inner.key.public_key_bytes().to_vec(),
            msg_port: local.msg_port,
            nonce: rand::random(),
            sig: vec![],
        };
        p.sig = self
            .inner
            .key
            .sign(&p.signing_bytes().unwrap_or_default())
            .to_vec();
        p
    }

    /// One send round of the given kind to every target.
    async fn send_round(&self, kind: PacketKind) -> Result<usize, crate::NetError> {
        let Some(set) = self.inner.sockets.read().await.clone() else {
            return Ok(0);
        };
        let pkt = match kind {
            PacketKind::Probe => QdpPacket::Probe(self.build_probe().await),
            _ => QdpPacket::Announce(self.build_announce().await),
        };
        let bytes = pkt.encode()?;
        let targets = self.targets().await;
        let keep: Vec<String> = targets.iter().map(|t| t.addr.to_string()).collect();
        self.inner.stats.retain_targets(&keep);
        let now = crate::now_ms();
        let mut sent = 0;
        for t in &targets {
            let sock = set.socket_for(t.via_iface.as_deref());
            match sock.send_to(&bytes, SocketAddr::V4(t.addr)).await {
                Ok(_) => {
                    sent += 1;
                    // Stats are keyed by friendly name; targets carry the OS name.
                    let label = t.via_iface.as_ref().map(|n| set.friendly_name(n));
                    self.inner.stats.inc_sent(kind, label.as_deref(), now);
                    self.inner.stats.target_sent(
                        &t.label,
                        &t.addr.to_string(),
                        t.kind.as_str(),
                        now,
                    );
                }
                // Limited broadcast on an interface without a route, or a target that
                // is temporarily unreachable: not fatal.
                Err(e) => debug!(target = %t.addr, "send failed: {e}"),
            }
        }
        Ok(sent)
    }

    async fn send_to(&self, bytes: &[u8], to: SocketAddrV4, via: Option<&str>, kind: PacketKind) {
        let Some(set) = self.inner.sockets.read().await.clone() else {
            return;
        };
        match set.socket_for(via).send_to(bytes, SocketAddr::V4(to)).await {
            Ok(_) => self.inner.stats.inc_sent(kind, via, crate::now_ms()),
            Err(e) => debug!(target = %to, "send failed: {e}"),
        }
    }

    async fn handle_packet(&self, buf: &[u8], src: SocketAddr, iface: Option<&str>) {
        let SocketAddr::V4(src4) = src else { return };
        let src_ip = *src4.ip();
        let now = Instant::now();
        let now_ms = crate::now_ms();
        if !self.inner.rate.lock().unwrap().allow(src_ip, now) {
            self.inner
                .stats
                .inc_dropped(receiver::DropReason::RateLimited);
            return;
        }
        let ctx = {
            let cfg = self.inner.cfg.read().await;
            let local = self.inner.local.read().await;
            Context {
                our_device_id: self.inner.device_id,
                our_org: local.org_id,
                reply_to_announce: cfg.reply_to_announce,
            }
        };
        match receiver::classify(buf, src_ip, &ctx) {
            Verdict::Drop { kind, reason } => {
                if let Some(k) = kind {
                    self.inner.stats.inc_received(k, iface, now_ms);
                }
                self.inner.stats.inc_dropped(reason);
                debug!(%src, ?reason, "discovery packet dropped");
            }
            Verdict::OwnEcho { kind } => {
                self.inner.stats.inc_received(kind, iface, now_ms);
                self.inner.stats.inc_dropped(receiver::DropReason::OwnEcho);
                let mut e = self.inner.echoes.lock().unwrap();
                e.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(10));
                e.push((src_ip, now));
                let _ = self.inner.tx.send(DiscoveryEvent::OwnEcho { from: src_ip });
            }
            Verdict::Seen(seen) => {
                self.inner.stats.inc_received(seen.kind, iface, now_ms);
                let dup = {
                    let mut m = self.inner.seen_nonces.lock().unwrap();
                    m.retain(|_, t| now.duration_since(*t) < SEEN_NONCE_TTL);
                    m.insert((seen.device_id, seen.nonce), now).is_some()
                };
                if dup {
                    self.inner
                        .stats
                        .inc_dropped(receiver::DropReason::Duplicate);
                    return;
                }
                let ip = if seen.ip.is_unspecified() {
                    src_ip
                } else {
                    seen.ip
                };
                // Credit the reply to the target(s) that could have reached this device.
                if seen.kind != PacketKind::Probe {
                    let targets = self.targets().await;
                    for t in sender::attribute(&targets, ip) {
                        self.inner.stats.target_reply(&t.addr.to_string(), now_ms);
                    }
                }
                let candidate = Candidate {
                    device_id: seen.device_id,
                    pubkey: seen.pubkey.clone(),
                    org_id: seen.org_id,
                    employee_id: seen.employee_id.clone(),
                    display_name: seen.display_name.clone(),
                    ip,
                    msg_port: seen.msg_port,
                    file_port: seen.file_port,
                    proto_version: seen.proto_version,
                    boot_id: seen.boot_id,
                    source: if seen.relayed_by.is_some() {
                        CandidateSource::Relayed
                    } else {
                        CandidateSource::Direct
                    },
                    relayed_by: seen.relayed_by,
                    kind: seen.kind,
                    received_on: iface.map(|s| s.to_string()),
                    received_ms: now_ms,
                };
                let _ = self.inner.tx.send(DiscoveryEvent::Seen(candidate));

                if seen.reply && self.may_reply(seen.device_id, seen.kind, now) {
                    if let Ok(bytes) =
                        QdpPacket::AnnounceReply(self.build_announce().await).encode()
                    {
                        self.send_to(&bytes, src4, iface, PacketKind::Reply).await;
                    }
                }

                if let Some(inner) = seen.relay {
                    let relay_enabled = self.inner.cfg.read().await.relay_enabled;
                    if relay_enabled {
                        self.relay(inner, src_ip).await;
                    }
                }
            }
        }
    }

    /// Replies to PROBEs are always allowed (the rate limiter bounds them); replies to
    /// ANNOUNCEs are throttled per device so two chatty peers do not ping-pong.
    fn may_reply(&self, device: DeviceId, kind: PacketKind, now: Instant) -> bool {
        if kind == PacketKind::Probe {
            return true;
        }
        let mut m = self.inner.reply_throttle.lock().unwrap();
        m.retain(|_, t| now.duration_since(*t) < REPLY_THROTTLE * 4);
        match m.get(&device) {
            Some(t) if now.duration_since(*t) < REPLY_THROTTLE => false,
            _ => {
                m.insert(device, now);
                true
            }
        }
    }

    async fn relay(&self, inner: Announce, origin_ip: Ipv4Addr) {
        let ifaces = self.inner.ifaces.current().await;
        let targets = relay::relay_interfaces(origin_ip, &ifaces);
        if targets.is_empty() {
            return;
        }
        let port = self.inner.cfg.read().await.discovery_port;
        let org_id = inner.org_id;
        let pkt = QdpPacket::Relay(Relay {
            org_id,
            relayed_by: self.inner.device_id,
            origin_ip,
            inner,
        });
        let Ok(bytes) = pkt.encode() else { return };
        for i in targets {
            if let Some(bc) = i.broadcast {
                debug!(origin = %origin_ip, via = %i.friendly_name, "relaying announce");
                self.send_to(
                    &bytes,
                    SocketAddrV4::new(bc, port),
                    Some(&i.name),
                    PacketKind::Relay,
                )
                .await;
            }
        }
    }

    /* ----------------------------------------------------------------- tasks */

    fn spawn_receiver(&self, sock: Arc<UdpSocket>, iface: Option<String>) -> JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; RECV_BUF];
            loop {
                match sock.recv_from(&mut buf).await {
                    Ok((n, src)) => me.handle_packet(&buf[..n], src, iface.as_deref()).await,
                    Err(e) => {
                        // Windows reports ICMP port-unreachable for earlier sends as a
                        // recv error (WSAECONNRESET); it is harmless.
                        debug!("discovery recv error: {e}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        })
    }

    fn spawn_sender_loop(&self) -> JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let interval = me.inner.cfg.read().await.interval_secs;
                tokio::select! {
                    _ = tokio::time::sleep(sender::jittered(interval)) => {}
                    _ = me.inner.kick.notified() => {}
                }
                if let Err(e) = me.send_round(PacketKind::Announce).await {
                    warn!("announce round failed: {e}");
                }
            }
        })
    }

    fn spawn_burst(&self) -> JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            let start = Instant::now();
            for off in sender::burst_offsets() {
                tokio::time::sleep_until((start + off).into()).await;
                if let Err(e) = me.send_round(PacketKind::Announce).await {
                    warn!("announce burst failed: {e}");
                }
            }
        })
    }

    fn spawn_iface_watch(&self) -> JoinHandle<()> {
        let me = self.clone();
        let mut rx = self.inner.ifaces.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(change) => {
                        info!(
                            added = change.added.len(),
                            removed = change.removed.len(),
                            changed = change.changed.len(),
                            "interfaces changed: rebinding discovery sockets"
                        );
                        if let Err(e) = me.rebind().await {
                            warn!("rebind after interface change failed: {e}");
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        })
    }

    fn spawn_stats_loop(&self) -> JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(STATS_INTERVAL).await;
                let _ = me
                    .inner
                    .tx
                    .send(DiscoveryEvent::Stats(me.inner.stats.snapshot()));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{InterfaceSelection, ManualPeer};

    fn free_port() -> u16 {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        s.local_addr().unwrap().port()
    }

    fn engine(name: &str, port: u16, peer_port: Option<u16>) -> DiscoveryEngine {
        crate::BIND_LOOPBACK_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
        let ifaces = Arc::new(InterfaceWatcher::start(
            InterfaceSelection::default(),
            Duration::from_secs(60),
        ));
        // Keep the test on the loopback path: no broadcasts, unicast only.
        let mut cfg = DiscoveryConfig {
            discovery_port: port,
            udp_broadcast: false,
            ..DiscoveryConfig::default()
        };
        if let Some(p) = peer_port {
            cfg.manual_peers.push(ManualPeer {
                label: "peer".into(),
                host: "127.0.0.1".into(),
                discovery_port: Some(p),
                ..Default::default()
            });
        }
        let local = LocalInfo {
            org_id: OrgId::ZERO,
            employee_id: None,
            display_name: name.into(),
            msg_port: 37021,
            file_port: 37022,
        };
        DiscoveryEngine::new(DeviceKey::generate(), local, cfg, ifaces)
    }

    /// Two real engines on this host, different ports, find each other over unicast:
    /// A probes B, B replies, both record the other as seen.
    #[tokio::test]
    async fn two_engines_discover_each_other_over_unicast() {
        let (pa, pb) = (free_port(), free_port());
        let a = engine("Alpha", pa, Some(pb));
        let b = engine("Bravo", pb, None);
        let mut rx_a = a.subscribe();
        let mut rx_b = b.subscribe();
        b.start().await.unwrap();
        a.set_unicast_targets(vec![SocketAddrV4::new(Ipv4Addr::LOCALHOST, pb)])
            .await;
        a.start().await.unwrap();
        a.probe_now().await.unwrap();

        let wait = Duration::from_secs(5);
        let seen_by_b = tokio::time::timeout(wait, async {
            loop {
                if let Ok(DiscoveryEvent::Seen(c)) = rx_b.recv().await {
                    if c.device_id == a.device_id() {
                        return c;
                    }
                }
            }
        })
        .await
        .expect("B never saw A");
        assert_eq!(seen_by_b.ip, Ipv4Addr::LOCALHOST);
        assert_eq!(seen_by_b.msg_port, 37021);

        let seen_by_a = tokio::time::timeout(wait, async {
            loop {
                if let Ok(DiscoveryEvent::Seen(c)) = rx_a.recv().await {
                    if c.device_id == b.device_id() && c.kind == PacketKind::Reply {
                        return c;
                    }
                }
            }
        })
        .await
        .expect("A never got B's reply");
        assert_eq!(seen_by_a.display_name, "Bravo");
        assert_eq!(seen_by_a.source, CandidateSource::Direct);

        let sa = a.stats();
        assert!(sa.sent.probe >= 1 && sa.received.reply >= 1, "{sa:?}");
        assert!(b.stats().sent.reply >= 1);

        // Our own announce to ourselves is an echo, never a candidate.
        let lb = a.loopback_test(Duration::from_millis(500)).await;
        // On hosts with no eligible interface the test reports that honestly.
        assert!(lb.ok || lb.sent_to.is_empty(), "{lb:?}");

        a.stop().await;
        b.stop().await;
        assert!(!a.is_running());
    }

    #[tokio::test]
    async fn port_change_rebinds_and_stop_is_idempotent() {
        let p1 = free_port();
        let e = engine("Solo", p1, None);
        e.start().await.unwrap();
        assert!(e.is_running());
        let p2 = free_port();
        let cfg = DiscoveryConfig {
            discovery_port: p2,
            udp_broadcast: false,
            ..DiscoveryConfig::default()
        };
        e.apply_config(cfg).await.unwrap();
        assert!(e.is_running());
        assert_eq!(e.stats().port, p2);
        e.stop().await;
        e.stop().await;
        assert!(!e.is_running());
    }
}
