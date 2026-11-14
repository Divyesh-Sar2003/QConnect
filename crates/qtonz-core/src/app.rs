//! `AppCore` — owns configuration and services, exposes the operations the UI calls.

use crate::api::devices::DiscoveredDevice;
use crate::api::identity::{ConnectedPeer, DocumentVersions, IdentityStatus};
use crate::api::network::{compute_status, ListenPorts, NetworkStatus, StatusInputs};
use crate::api::session::AppInfo;
use crate::api::transport::{PeerTestResult, PortCheck, PortSelfTest, TestStep};
use crate::bus::{CoreEvent, EventBus};
use crate::config::AppConfig;
use crate::enrollment::EnrollmentState;
use crate::paths::AppPaths;
use crate::platform;
use crate::trust::{CoreAddressBook, CoreAuthenticator, LocalState, TrustTable};
use qtonz_identity::keystore::Protection;
use qtonz_identity::tls_cert::make_tls_identity;
use qtonz_identity::{DeviceAuthorization, DeviceKey, Keystore, OrgKey};
use qtonz_net::config::ConfigIssue;
use qtonz_net::discovery::{
    BroadcastTestResult, Candidate, CandidateSource, DiscoveryEngine, DiscoveryEvent,
    DiscoveryStats, LocalInfo, LoopbackTestResult,
};
use qtonz_net::ifaces::{InterfaceWatcher, NetInterface};
use qtonz_net::transport::pex::{self, Shareable};
use qtonz_net::transport::{
    probe_secure, ConnectionRecord, PeerEvent, PeerManager, TlsConfigs, CAP_PEX,
};
use qtonz_net::{DiscoveryConfig, ManualPeer};
use qtonz_proto::peers::Peers;
use qtonz_proto::policy::{Policy, PolicyAck};
use qtonz_proto::{DeviceId, Frame, FrameType, OrgId};
use qtonz_store::repo::peers::{AddressSource, ConnectionLogEntry};
use qtonz_store::repo::{
    devices as devices_repo, identity as identity_repo, peers as peers_repo, settings,
};
use qtonz_store::Store;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, SocketAddrV4};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, RwLock};
use tracing::{debug, info, warn};

/// How often interfaces are re-enumerated when no OS notification is available.
pub const IFACE_POLL_INTERVAL: Duration = Duration::from_secs(10);
/// Cached addresses older than this are dropped at start-up.
const ADDRESS_MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Minimum time between peer-exchange pulls from the same device.
const PEX_PULL_COOLDOWN: Duration = Duration::from_secs(10 * 60);
/// Connection log rows kept in the database.
const CONNECTION_LOG_KEEP: u32 = 5000;

pub struct AppCore {
    pub paths: AppPaths,
    pub(crate) config: RwLock<AppConfig>,
    pub(crate) bus: EventBus,
    ifaces: Arc<InterfaceWatcher>,
    pub(crate) store: Arc<Store>,
    pub(crate) keystore: Keystore,
    pub(crate) key: DeviceKey,
    key_protection: Protection,
    pub(crate) tls: TlsConfigs,
    pub(crate) trust: Arc<TrustTable>,
    pub(crate) auth: Arc<CoreAuthenticator>,
    pub(crate) book: Arc<CoreAddressBook>,
    pub(crate) peers: PeerManager,
    pub(crate) sync: Arc<qtonz_sync::SyncEngine>,
    /// Groups that just received events (feeds the group relay task).
    pub(crate) relay_tx: mpsc::UnboundedSender<qtonz_proto::ConversationId>,
    /// Conversations that just received messages (feeds automatic downloads).
    pub(crate) auto_tx: mpsc::UnboundedSender<qtonz_proto::ConversationId>,
    /// Attachment files on disk, by content hash.
    pub(crate) blobs: qtonz_files::BlobStore,
    /// TLS for the file port (same pinned keys, its own ALPN).
    pub(crate) file_tls: TlsConfigs,
    file_server: tokio::sync::Mutex<Option<qtonz_files::FileServer>>,
    /// Downloads in progress, by attachment.
    pub(crate) transfers: StdMutex<HashMap<qtonz_proto::ContentHash, crate::files::Transfer>>,
    pub(crate) download_slots: Arc<tokio::sync::Semaphore>,
    /// Audit-log requests sent to other devices that are waiting for their answer.
    pub(crate) audit_waiters: StdMutex<HashMap<uuid::Uuid, tokio::sync::oneshot::Sender<String>>>,
    /// Our own presence (user choice + idle).
    pub(crate) presence: StdMutex<crate::chat::PresenceState>,
    /// Latest presence of each connected device.
    pub(crate) peer_presence: StdMutex<HashMap<DeviceId, qtonz_proto::hello::Presence>>,
    pub(crate) has_org_key: AtomicBool,
    pub(crate) org_name: RwLock<String>,
    pub(crate) enroll: EnrollmentState,
    pub(crate) peer_versions: RwLock<HashMap<DeviceId, DocumentVersions>>,
    discovery: DiscoveryEngine,
    devices: RwLock<HashMap<DeviceId, DiscoveredDevice>>,
    /// Devices we may share over peer exchange (kept in sync with `devices`).
    pex_snapshot: Arc<StdMutex<Vec<Shareable>>>,
    pex_targets: RwLock<Vec<SocketAddrV4>>,
    pex_attempted: StdMutex<HashMap<DeviceId, Instant>>,
    started: Instant,
}

impl AppCore {
    /// Load config, open the database, load/create keys, start services.
    /// Must be called inside a tokio runtime.
    pub async fn start(paths: AppPaths) -> anyhow::Result<Arc<Self>> {
        paths.ensure()?;
        let config = AppConfig::load_or_create(&paths.config_path)?;
        for i in config.validate() {
            warn!(field = %i.field, "config issue: {}", i.message);
        }

        let keystore = {
            let scope = paths
                .data_dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "default".into());
            let ks = Keystore::new(&paths.identity_dir, scope);
            if std::env::var("QTONZ_NO_KEYCHAIN").is_ok() {
                ks.without_keychain()
            } else {
                ks
            }
        };
        let (key, created, key_protection) = DeviceKey::load_or_create(&keystore)?;
        if created {
            info!(fingerprint = %key.device_id().fingerprint(), ?key_protection, "new device identity created");
        }
        let store = Arc::new(Store::open(&paths.db_path)?);
        let now = qtonz_store::now_ms();
        let local_row = store.with_conn(|c| {
            let row = identity_repo::ensure(
                c,
                &key.device_id(),
                &key.public_key_bytes(),
                &config.device_name,
                now,
            )?;
            peers_repo::prune_addresses(c, now, ADDRESS_MAX_AGE_MS)?;
            peers_repo::trim_connection_log(c, CONNECTION_LOG_KEEP)?;
            Ok(row)
        })?;
        let org_name: String = store
            .with_conn(|c| settings::get::<String>(c, "org_name"))
            .unwrap_or(None)
            .unwrap_or_default();
        let has_org_key = OrgKey::load(&keystore).ok().flatten().is_some();

        // Local state from the persisted membership.
        let mut local = LocalState {
            display_name: config.device_name.clone(),
            device_name: config.device_name.clone(),
            msg_port: config.discovery.messaging_port,
            file_port: config.discovery.file_port,
            pex_enabled: config.discovery.relay_enabled,
            ..Default::default()
        };
        if let (Some(org_id), Some(pk), Some(cert_bytes)) = (
            local_row.org_id,
            &local_row.org_pubkey,
            &local_row.auth_cert,
        ) {
            if let (Ok(pk), Ok(cert)) = (
                <[u8; 32]>::try_from(pk.as_slice()),
                DeviceAuthorization::decode(cert_bytes),
            ) {
                local.org_id = org_id;
                local.org_pubkey = Some(pk);
                local.employee_id = Some(cert.employee_id.clone());
                local.display_name = cert.display_name.clone();
                local.auth_cert = cert_bytes.clone();
                local.is_admin = cert.is_admin();
            }
        }
        let versions = store.with_conn(|c| {
            use qtonz_store::repo::policy::latest_version;
            Ok((
                latest_version(c, "directory_snapshot")?,
                latest_version(c, "revocation_list")?,
                latest_version(c, "policy_bundle")?,
            ))
        })?;
        local.directory_version = versions.0 as u64;
        local.revocation_version = versions.1 as u64;
        local.policy_version = versions.2 as u64;

        let trust = TrustTable::new(key.device_id(), local.clone());
        trust.set_accept_enrollment(has_org_key && config.admin.accept_enrollment);
        let (learned_tx, learned_rx) = mpsc::unbounded_channel();
        let auth = CoreAuthenticator::new(key.clone(), trust.clone(), learned_tx);
        let book = CoreAddressBook::new(trust.clone());
        let tls = TlsConfigs::build(&make_tls_identity(&key)?, trust.clone())?;
        let (peers, restricted_rx) =
            PeerManager::new(key.device_id(), tls.clone(), auth.clone(), book.clone());
        // Per-connection intake limit (doc 05 §8): an EVENTS frame costs as many
        // units as it carries events. Only the count is read here; the events are
        // decoded and checked where the frame is handled.
        peers.set_frame_cost(Arc::new(|f: &qtonz_proto::Frame| {
            if f.ty != FrameType::Events {
                return 0;
            }
            qtonz_proto::sync::EventsBatch::count(&f.payload)
        }));

        let bus = EventBus::new();
        let ifaces = Arc::new(InterfaceWatcher::start(
            config.discovery.interfaces.clone(),
            IFACE_POLL_INTERVAL,
        ));
        let discovery = DiscoveryEngine::new(
            key.clone(),
            Self::local_info_from(&config, &local),
            config.discovery.clone(),
            ifaces.clone(),
        );

        let cached = store.with_conn(peers_repo::list_unknown_devices)?;
        let mut devices = HashMap::new();
        for u in &cached {
            devices.insert(u.device_id, DiscoveredDevice::from_cache(u));
        }

        let sync = Arc::new(qtonz_sync::SyncEngine::new(
            store.clone(),
            key.clone(),
            local.employee_id.clone(),
        ));

        let (relay_tx, relay_rx) = mpsc::unbounded_channel();
        let (auto_tx, auto_rx) = mpsc::unbounded_channel();
        let blobs = crate::files::blob_store(&paths);
        let file_tls = TlsConfigs::build_with_alpn(
            &make_tls_identity(&key)?,
            trust.clone(),
            qtonz_proto::consts::ALPN_FILE,
        )?;
        // Nothing is downloading across a restart; partial files stay for a resume.
        store.with_conn(qtonz_store::repo::attachments::reset_interrupted)?;

        let core = Arc::new(Self {
            paths,
            config: RwLock::new(config.clone()),
            bus,
            ifaces,
            store,
            keystore,
            key,
            key_protection,
            tls,
            trust,
            auth,
            book,
            peers,
            sync,
            relay_tx,
            auto_tx,
            blobs,
            file_tls,
            file_server: tokio::sync::Mutex::new(None),
            transfers: StdMutex::new(HashMap::new()),
            download_slots: Arc::new(tokio::sync::Semaphore::new(crate::files::MAX_DOWNLOADS)),
            audit_waiters: StdMutex::new(HashMap::new()),
            presence: StdMutex::new(Default::default()),
            peer_presence: StdMutex::new(HashMap::new()),
            has_org_key: AtomicBool::new(has_org_key),
            org_name: RwLock::new(org_name),
            enroll: EnrollmentState::default(),
            peer_versions: RwLock::new(HashMap::new()),
            discovery,
            devices: RwLock::new(devices),
            pex_snapshot: Arc::new(StdMutex::new(Vec::new())),
            pex_targets: RwLock::new(Vec::new()),
            pex_attempted: StdMutex::new(HashMap::new()),
            started: Instant::now(),
        });

        core.load_trust_from_store().await;
        core.load_presence().await;
        core.load_address_cache().await;
        core.spawn_iface_forwarder();
        core.spawn_discovery_consumer();
        core.spawn_peer_consumer();
        core.spawn_learned_consumer(learned_rx);
        core.spawn_restricted_consumer(restricted_rx);
        core.spawn_queue_ticker();
        core.spawn_group_relay(relay_rx);
        core.spawn_auto_download(auto_rx);
        core.start_file_server(config.discovery.file_port).await;
        core.spawn_auto_backup();
        core.refresh_unicast_targets().await;
        if let Err(e) = core.peers.start(config.discovery.messaging_port).await {
            warn!(
                port = config.discovery.messaging_port,
                "peer manager could not bind: {e}"
            );
        }
        // Networks and seed peers from the organization policy, if one is stored.
        let effective = core.effective_discovery().await;
        if effective != config.discovery {
            if let Err(e) = core.discovery.apply_config(effective).await {
                warn!("could not apply the organization's discovery policy: {e}");
            }
        }
        if config.discovery.auto_discovery || config.discovery.manual_discovery {
            if let Err(e) = core.discovery.start().await {
                warn!("discovery engine failed to start: {e}");
            }
        } else {
            info!("discovery disabled by configuration");
        }
        // Resume a pending enrollment is intentionally not automatic: the user re-enters
        // the request so the display name / admin address can be corrected.
        if local_row.enrollment_state == "pending" {
            let _ = core
                .store
                .run(move |c| identity_repo::set_enrollment_state(c, "none", now))
                .await;
        }

        info!(
            version = crate::APP_VERSION,
            data_dir = %core.paths.data_dir.display(),
            device = %core.key.device_id().short(),
            state = %core.identity_state().await,
            admin = has_org_key,
            "AppCore started"
        );
        Ok(core)
    }

    fn local_info_from(config: &AppConfig, local: &LocalState) -> LocalInfo {
        LocalInfo {
            org_id: local.org_id,
            employee_id: local.employee_id.clone(),
            display_name: if local.display_name.is_empty() {
                config.device_name.clone()
            } else {
                local.display_name.clone()
            },
            msg_port: config.discovery.messaging_port,
            file_port: config.discovery.file_port,
        }
    }

    /// (Re)start the listener on the file port. A failure is logged and reported by
    /// the port self-test; messaging works without it, attachments cannot be served.
    pub(crate) async fn start_file_server(&self, port: u16) {
        let mut slot = self.file_server.lock().await;
        if let Some(old) = slot.take() {
            old.stop().await;
        }
        let authority = Arc::new(crate::files::CoreAuthority {
            store: self.store.clone(),
            trust: self.trust.clone(),
        });
        match qtonz_files::FileServer::start(
            port,
            self.file_tls.clone(),
            self.trust.clone(),
            authority,
        )
        .await
        {
            Ok(s) => {
                self.trust.update_local(|l| l.file_port = s.port());
                *slot = Some(s);
            }
            Err(e) => {
                // Do not send peers to a port that is someone else's: announce none.
                self.trust.update_local(|l| l.file_port = 0);
                warn!(port, "file listener could not start: {e}");
            }
        }
    }

    async fn stop_file_server(&self) {
        if let Some(s) = self.file_server.lock().await.take() {
            s.stop().await;
        }
    }

    pub(crate) async fn file_port_bound(&self) -> Option<u16> {
        self.file_server.lock().await.as_ref().map(|s| s.port())
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }
    pub fn device_id(&self) -> DeviceId {
        self.key.device_id()
    }
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub async fn config(&self) -> AppConfig {
        self.config.read().await.clone()
    }

    /* ---------------------------------------------------------- identity */

    pub(crate) async fn identity_state(&self) -> String {
        self.store
            .run(identity_repo::get)
            .await
            .ok()
            .flatten()
            .map(|r| r.enrollment_state)
            .unwrap_or_else(|| "none".into())
    }

    pub async fn identity_status(&self) -> IdentityStatus {
        let l = self.trust.local();
        let state = self.identity_state().await;
        let cert = DeviceAuthorization::decode(&l.auth_cert).ok();
        let (sas, message) = {
            let j = self.enroll.join.read().unwrap();
            (j.sas.clone(), j.message.clone())
        };
        IdentityStatus {
            state: state.clone(),
            is_admin: self.has_org_key(),
            org_id: l.org_pubkey.map(|_| l.org_id.to_hex()),
            org_name: {
                let n = self.org_name.read().await.clone();
                if n.is_empty() {
                    None
                } else {
                    Some(n)
                }
            },
            employee_id: l.employee_id.map(|e| e.to_string()),
            display_name: cert.as_ref().map(|c| c.display_name.clone()),
            department_id: cert.as_ref().map(|c| c.department_id.clone()),
            designation: cert.as_ref().map(|c| c.designation.clone()),
            device_id: self.key.device_id().to_hex(),
            fingerprint: self.key.device_id().fingerprint(),
            key_protection: self.key_protection,
            accept_enrollment: self.trust.accepts_enrollment(),
            versions: self.our_versions(),
            pending_sas: if state == "pending" { sas } else { None },
            pending_message: if state == "pending" {
                message
            } else {
                message.filter(|m| m.starts_with("Rejected"))
            },
        }
    }

    /// Re-announce, refresh discovery identity, emit `IdentityChanged`.
    pub(crate) async fn after_identity_change(&self) {
        let cfg = self.config.read().await.clone();
        let local = self.trust.local();
        self.discovery
            .set_local_info(Self::local_info_from(&cfg, &local))
            .await;
        self.bus
            .emit(CoreEvent::IdentityChanged(self.identity_status().await));
        let status = self.network_status().await;
        self.bus.emit(CoreEvent::NetworkStatus(status));
    }

    /// Leave the organization: forget membership, trust and the org key (if held).
    pub async fn identity_reset(&self) -> anyhow::Result<()> {
        self.enroll_cancel().await;
        self.peers.stop().await;
        let now = qtonz_store::now_ms();
        self.store
            .run(move |c| {
                identity_repo::clear_membership(c, now)?;
                c.execute_batch("DELETE FROM trusted_peers; DELETE FROM devices; DELETE FROM users; DELETE FROM departments; DELETE FROM policy_documents; DELETE FROM revocations; DELETE FROM policy_acks; DELETE FROM enrollment_requests;")?;
                Ok(())
            })
            .await?;
        OrgKey::remove(&self.keystore)?;
        self.has_org_key
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.trust.set_accept_enrollment(false);
        self.trust
            .replace(vec![], Default::default(), Default::default());
        let cfg = self.config.read().await.clone();
        self.trust.update_local(|l| {
            *l = LocalState {
                display_name: cfg.device_name.clone(),
                device_name: cfg.device_name.clone(),
                msg_port: cfg.discovery.messaging_port,
                file_port: cfg.discovery.file_port,
                pex_enabled: cfg.discovery.relay_enabled,
                ..Default::default()
            };
        });
        *self.org_name.write().await = String::new();
        self.peer_versions.write().await.clear();
        let _ = self.peers.start(cfg.discovery.messaging_port).await;
        self.after_identity_change().await;
        Ok(())
    }

    /* ------------------------------------------------------------ config */

    /// Validate, persist and apply a new configuration.
    pub async fn update_config(&self, new: AppConfig) -> Result<AppConfig, Vec<ConfigIssue>> {
        let issues = new.validate();
        if !issues.is_empty() {
            return Err(issues);
        }
        let mut new = new;
        new.schema_version = crate::config::CONFIG_SCHEMA_VERSION;
        if let Err(e) = new.save(&self.paths.config_path) {
            return Err(vec![ConfigIssue {
                field: "config".into(),
                message: format!("could not save: {e}"),
            }]);
        }
        let (selection_changed, discovery_changed, name_changed, port_changed) = {
            let mut guard = self.config.write().await;
            let sel = guard.discovery.interfaces != new.discovery.interfaces;
            let disc = guard.discovery != new.discovery;
            let name = guard.device_name != new.device_name;
            // The file port is announced in the handshake, so changing either port
            // means reconnecting.
            let port = guard.discovery.messaging_port != new.discovery.messaging_port
                || guard.discovery.file_port != new.discovery.file_port;
            *guard = new.clone();
            (sel, disc, name, port)
        };
        if selection_changed {
            self.ifaces
                .set_selection(new.discovery.interfaces.clone())
                .await;
        }
        if name_changed {
            let now = qtonz_store::now_ms();
            let id = self.key.device_id();
            let pk = self.key.public_key_bytes();
            let name = new.device_name.clone();
            let _ = self
                .store
                .run(move |c| identity_repo::ensure(c, &id, &pk, &name, now).map(|_| ()))
                .await;
        }
        if discovery_changed || name_changed {
            self.trust.update_local(|l| {
                l.device_name = new.device_name.clone();
                if l.employee_id.is_none() {
                    l.display_name = new.device_name.clone();
                }
                l.msg_port = new.discovery.messaging_port;
                l.file_port = new.discovery.file_port;
                l.pex_enabled = new.discovery.relay_enabled;
            });
            self.apply_effective_discovery().await;
            if port_changed {
                self.peers.stop().await;
                self.start_file_server(new.discovery.file_port).await;
                if let Err(e) = self.peers.start(new.discovery.messaging_port).await {
                    warn!("peer manager could not rebind: {e}");
                }
            }
            self.after_identity_change().await;
        }
        self.trust
            .set_accept_enrollment(self.has_org_key() && new.admin.accept_enrollment);
        self.bus.emit(CoreEvent::ConfigChanged(new.clone()));
        let status = self.network_status().await;
        self.bus.emit(CoreEvent::NetworkStatus(status));
        info!("configuration updated");
        Ok(new)
    }

    pub(crate) async fn apply_discovery_config(&self, d: &DiscoveryConfig) {
        let want_running = d.auto_discovery || d.manual_discovery;
        if let Err(e) = self.discovery.apply_config(d.clone()).await {
            warn!("could not apply discovery config: {e}");
        }
        if want_running && !self.discovery.is_running() {
            if let Err(e) = self.discovery.start().await {
                warn!("discovery engine failed to start: {e}");
            }
        } else if !want_running && self.discovery.is_running() {
            self.discovery.stop().await;
        }
    }

    /// Manual peers (resolved) + cached addresses + peer-exchange hints → unicast targets.
    pub(crate) async fn refresh_unicast_targets(&self) {
        // Including the seed peers the organization policy adds.
        let cfg = self.effective_discovery().await;
        let mut targets: Vec<SocketAddrV4> = Vec::new();
        for p in cfg
            .manual_peers
            .iter()
            .filter(|p| p.enabled && !p.host.trim().is_empty())
        {
            let port = p.discovery_port.unwrap_or(cfg.discovery_port);
            for v4 in Self::resolve_v4(&p.host).await {
                targets.push(SocketAddrV4::new(v4, port));
            }
        }
        if let Ok(cached) = self.store.run(peers_repo::all_addresses).await {
            for a in cached {
                if let Ok(ip) = a.ip.parse() {
                    targets.push(SocketAddrV4::new(ip, cfg.discovery_port));
                }
            }
        }
        targets.extend(self.pex_targets.read().await.iter().copied());
        self.discovery.set_unicast_targets(targets).await;
    }

    /// Seed the peer manager's address book from the persisted address cache.
    async fn load_address_cache(&self) {
        if let Ok(rows) = self.store.run(peers_repo::all_addresses).await {
            for a in rows.into_iter().rev() {
                if let Ok(ip) = a.ip.parse() {
                    self.book
                        .note(a.device_id, SocketAddrV4::new(ip, a.msg_port));
                }
            }
        }
    }

    /// Note where a device listens and keep it across restarts. Used for addresses
    /// learned during enrollment, when no authenticated connection has existed yet:
    /// without this, two devices that stop right after pairing could only find each
    /// other again through discovery.
    pub(crate) fn remember_address(&self, id: DeviceId, addr: SocketAddrV4) {
        self.book.note(id, addr);
        let store = self.store.clone();
        tokio::spawn(async move {
            let now = qtonz_store::now_ms();
            let _ = store
                .run(move |c| {
                    peers_repo::upsert_address(
                        c,
                        &id,
                        &addr.ip().to_string(),
                        addr.port(),
                        0,
                        AddressSource::Manual,
                        now,
                    )
                })
                .await;
        });
    }

    pub(crate) async fn resolve_v4(host: &str) -> Vec<std::net::Ipv4Addr> {
        let host = host.trim();
        if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
            return vec![ip];
        }
        match tokio::net::lookup_host((host, 0)).await {
            Ok(addrs) => addrs
                .filter_map(|a| match a.ip() {
                    IpAddr::V4(v4) => Some(v4),
                    _ => None,
                })
                .collect(),
            Err(e) => {
                debug!(host, "did not resolve: {e}");
                vec![]
            }
        }
    }

    /* ------------------------------------------------------------ interfaces */

    pub async fn interfaces(&self) -> Vec<NetInterface> {
        self.ifaces.current().await
    }

    pub async fn refresh_interfaces(&self) -> Vec<NetInterface> {
        self.ifaces.refresh_and_get().await
    }

    /* --------------------------------------------------------------- devices */

    fn online_window_ms(interval_secs: u64) -> u64 {
        interval_secs.max(3) * 3 * 1000
    }

    /// Current discovered-device list, most recently seen first, with trust and
    /// connection state folded in.
    pub async fn devices(&self) -> Vec<DiscoveredDevice> {
        let window = Self::online_window_ms(self.config.read().await.discovery.interval_secs);
        let now = qtonz_net::now_ms();
        let connected: std::collections::HashSet<DeviceId> = self
            .peers
            .connected()
            .await
            .iter()
            .map(|c| c.device_id())
            .collect();
        let mut list: Vec<DiscoveredDevice> = self
            .devices
            .read()
            .await
            .values()
            .cloned()
            .map(|mut d| {
                d.online = now.saturating_sub(d.last_seen_ms) <= window;
                if let Some(id) = d.id() {
                    d.trust = match self.trust.get(&id) {
                        Some(e) => match e.status {
                            crate::trust::TrustStatus::Trusted => {
                                crate::api::devices::DeviceTrust::Trusted
                            }
                            _ => crate::api::devices::DeviceTrust::Revoked,
                        },
                        None => crate::api::devices::DeviceTrust::Unauthorized,
                    };
                    d.connected = connected.contains(&id);
                    if let Some(e) = self.trust.get(&id) {
                        if d.display_name.is_empty() {
                            d.display_name = e.display_name.clone();
                        }
                        d.employee_id = Some(e.employee_id.to_string());
                    }
                }
                d
            })
            .collect();
        list.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then(b.online.cmp(&a.online))
                .then(b.last_seen_ms.cmp(&a.last_seen_ms))
        });
        list
    }

    pub async fn forget_device(&self, device_id_hex: &str) -> bool {
        let Ok(id) = DeviceId::from_hex(device_id_hex) else {
            return false;
        };
        let removed = self.devices.write().await.remove(&id).is_some();
        self.pex_snapshot
            .lock()
            .unwrap()
            .retain(|s| s.device_id != id);
        self.book.forget(&id);
        let _ = self
            .store
            .run(move |c| {
                peers_repo::remove_unknown_device(c, &id)?;
                c.execute("DELETE FROM peer_addresses WHERE device_id = ?1", [&id])?;
                Ok(())
            })
            .await;
        if removed {
            self.bus
                .emit(CoreEvent::DevicesChanged(self.devices().await));
        }
        removed
    }

    pub async fn discovery_refresh(&self) -> Result<usize, String> {
        self.refresh_unicast_targets().await;
        self.peers.kick();
        self.discovery.probe_now().await.map_err(|e| e.to_string())
    }

    pub fn discovery_stats(&self) -> DiscoveryStats {
        self.discovery.stats()
    }

    pub async fn loopback_test(&self) -> LoopbackTestResult {
        self.discovery
            .loopback_test(Duration::from_millis(1000))
            .await
    }

    pub async fn broadcast_test(&self) -> Result<BroadcastTestResult, String> {
        self.discovery
            .broadcast_test(Duration::from_secs(3))
            .await
            .map_err(|e| e.to_string())
    }

    async fn on_candidate(self: &Arc<Self>, c: Candidate) {
        let mut c = c;
        if let Some(name) = c.received_on.clone() {
            if let Some(i) = self
                .ifaces
                .current()
                .await
                .into_iter()
                .find(|i| i.name == name)
            {
                c.received_on = Some(i.friendly_name);
            }
        }
        let is_new = {
            let mut map = self.devices.write().await;
            match map.get_mut(&c.device_id) {
                Some(d) => {
                    d.merge(&c);
                    false
                }
                None => {
                    info!(device = %c.device_id.short(), name = %c.display_name, ip = %c.ip, "new device discovered");
                    map.insert(c.device_id, DiscoveredDevice::from_candidate(&c));
                    true
                }
            }
        };
        self.update_pex_snapshot(&c);
        if c.file_port != 0 {
            self.book
                .note(c.device_id, SocketAddrV4::new(c.ip, c.msg_port));
            // A trusted device became reachable: connect without waiting for backoff.
            if self.trust.get(&c.device_id).is_some() {
                self.peers.reset_backoff(&c.device_id);
            }
        }

        let now = qtonz_store::now_ms();
        let store_c = c.clone();
        let res = self
            .store
            .run(move |conn| {
                let name =
                    (!store_c.display_name.is_empty()).then_some(store_c.display_name.as_str());
                let emp = store_c.employee_id.as_ref().map(|e| e.as_str());
                peers_repo::upsert_unknown_device(
                    conn,
                    &store_c.device_id,
                    Some(&store_c.pubkey),
                    emp,
                    name,
                    &store_c.ip.to_string(),
                    store_c.msg_port,
                    store_c.file_port,
                    now,
                )?;
                if store_c.file_port != 0 {
                    let source = match store_c.source {
                        CandidateSource::Direct => AddressSource::Discovery,
                        CandidateSource::Relayed => AddressSource::Relay,
                    };
                    peers_repo::upsert_address(
                        conn,
                        &store_c.device_id,
                        &store_c.ip.to_string(),
                        store_c.msg_port,
                        store_c.file_port,
                        source,
                        now,
                    )?;
                    devices_repo::touch_last_seen(conn, &store_c.device_id, now)?;
                }
                Ok(())
            })
            .await;
        if let Err(e) = res {
            warn!("could not persist discovered device: {e}");
        }
        self.bus
            .emit(CoreEvent::DevicesChanged(self.devices().await));
        if c.file_port != 0 {
            self.maybe_pull_pex(c.device_id, is_new).await;
        }
    }

    fn update_pex_snapshot(&self, c: &Candidate) {
        if c.file_port == 0 {
            return;
        }
        let entry = Shareable {
            device_id: c.device_id,
            employee_id: c.employee_id.as_ref().map(|e| e.to_string()),
            ip: c.ip,
            msg_port: c.msg_port,
            file_port: c.file_port,
            last_seen_ms: c.received_ms,
            direct: c.source == CandidateSource::Direct,
        };
        let mut snap = self.pex_snapshot.lock().unwrap();
        snap.retain(|s| s.device_id != c.device_id);
        snap.push(entry);
    }

    fn our_peers(&self) -> Peers {
        let known = self.pex_snapshot.lock().unwrap().clone();
        pex::build(&known, qtonz_net::now_ms())
    }

    /// Peer exchange now rides on the authenticated connection: when a trusted device
    /// is (re)discovered and we are connected, send it our PEERS frame.
    async fn maybe_pull_pex(self: &Arc<Self>, device: DeviceId, is_new: bool) {
        let cfg = self.config.read().await.discovery.clone();
        if !cfg.relay_enabled || !self.peers.is_connected(&device).await {
            return;
        }
        {
            let mut m = self.pex_attempted.lock().unwrap();
            let now = Instant::now();
            if let Some(t) = m.get(&device) {
                if now.duration_since(*t) < PEX_PULL_COOLDOWN && !is_new {
                    return;
                }
            }
            m.insert(device, now);
        }
        if let Ok(f) = Frame::new(FrameType::Peers, &self.our_peers()) {
            self.peers.send(&device, f).await;
        }
    }

    async fn apply_pex(&self, peers: &Peers, from: Option<DeviceId>) {
        let port = self.config.read().await.discovery.discovery_port;
        for e in peers
            .entries
            .iter()
            .filter(|e| e.device_id != self.key.device_id())
        {
            for a in &e.addrs {
                self.book
                    .note(e.device_id, SocketAddrV4::new(a.ip, a.msg_port));
            }
        }
        let new_targets = pex::probe_targets(peers, self.key.device_id(), port);
        if new_targets.is_empty() {
            return;
        }
        info!(entries = peers.entries.len(), targets = new_targets.len(), from = ?from.map(|d| d.short()), "peer exchange received");
        {
            let mut t = self.pex_targets.write().await;
            for a in &new_targets {
                if !t.contains(a) {
                    t.push(*a);
                }
            }
            t.truncate(2000);
        }
        let now = qtonz_store::now_ms();
        let entries = peers.entries.clone();
        let ours = self.key.device_id();
        let _ = self
            .store
            .run(move |c| {
                for e in entries.iter().filter(|e| e.device_id != ours) {
                    for a in &e.addrs {
                        peers_repo::upsert_address(
                            c,
                            &e.device_id,
                            &a.ip.to_string(),
                            a.msg_port,
                            a.file_port,
                            AddressSource::Pex,
                            now,
                        )?;
                    }
                }
                Ok(())
            })
            .await;
        self.refresh_unicast_targets().await;
        self.peers.kick();
        let _ = self.discovery.probe_now().await;
    }

    /* ------------------------------------------------------------- peers */

    pub async fn connected_peers(&self) -> Vec<ConnectedPeer> {
        let live = self.peer_presence.lock().unwrap().clone();
        self.peers
            .connected()
            .await
            .into_iter()
            .map(|c| ConnectedPeer {
                info: {
                    let mut info = c.info.clone();
                    info.presence = live
                        .get(&c.device_id())
                        .copied()
                        .unwrap_or_else(|| c.presence());
                    info
                },
                direction: c.direction.into(),
                remote: c.remote.to_string(),
                rtt_ms: c.rtt_ms(),
                connected_secs: c.connected_at.elapsed().as_secs(),
            })
            .collect()
    }

    pub async fn disconnect_peer(&self, device_id_hex: &str) -> bool {
        let Ok(id) = DeviceId::from_hex(device_id_hex) else {
            return false;
        };
        self.peers
            .disconnect(&id, qtonz_proto::hello::ByeReason::Reconfig)
            .await;
        true
    }

    /* ------------------------------------------------------- test connection */

    pub async fn test_peer(self: &Arc<Self>, peer: ManualPeer) -> PeerTestResult {
        let cfg = self.config.read().await.discovery.clone();
        let mut result = PeerTestResult {
            host: peer.host.clone(),
            resolved: vec![],
            steps: vec![],
            reachable: false,
            udp_reply: false,
            claimed: None,
            summary: String::new(),
        };
        let t0 = Instant::now();
        let ips = Self::resolve_v4(&peer.host).await;
        result.resolved = ips.iter().map(|i| i.to_string()).collect();
        result.steps.push(TestStep {
            name: "resolve".into(),
            ok: !ips.is_empty(),
            duration_ms: t0.elapsed().as_millis() as u32,
            detail: if ips.is_empty() {
                "hostname did not resolve to an IPv4 address".into()
            } else {
                result.resolved.join(", ")
            },
        });
        if ips.is_empty() {
            result.summary = "Unreachable: name resolution failed.".into();
            return result;
        }
        for ip in &ips {
            let addr = SocketAddr::V4(SocketAddrV4::new(*ip, peer.msg_port));
            let outcome = probe_secure(addr, &self.tls, &*self.auth).await;
            self.log_outbound(&outcome).await;
            result.push_outcome(&outcome);
            if outcome.reachable {
                result.reachable = true;
                result.claimed = outcome.claimed.clone();
                let t1 = Instant::now();
                let udp_port = peer.discovery_port.unwrap_or(cfg.discovery_port);
                let mut rx = self.discovery.subscribe();
                self.discovery
                    .set_unicast_targets(
                        [
                            vec![SocketAddrV4::new(*ip, udp_port)],
                            self.current_unicast_targets().await,
                        ]
                        .concat(),
                    )
                    .await;
                let mut got = None;
                for _ in 0..2 {
                    let _ = self.discovery.probe_now().await;
                    got = tokio::time::timeout(Duration::from_millis(1500), async {
                        loop {
                            match rx.recv().await {
                                Ok(DiscoveryEvent::Seen(c)) if c.ip == *ip => return Some(c),
                                Ok(_) => continue,
                                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(_) => return None,
                            }
                        }
                    })
                    .await
                    .ok()
                    .flatten();
                    if got.is_some() {
                        break;
                    }
                }
                result.udp_reply = got.is_some();
                result.steps.push(TestStep {
                    name: format!("{ip}:{udp_port} udp_probe"),
                    ok: got.is_some(),
                    duration_ms: t1.elapsed().as_millis() as u32,
                    detail: match got {
                        Some(c) => format!("signed discovery reply from {} ({})", c.ip, c.display_name),
                        None => "no discovery reply to two probes within 3 s (UDP blocked, or the peer uses another discovery port)".into(),
                    },
                });
                break;
            }
        }
        result.summary = match (&result.claimed, result.udp_reply) {
            (Some(c), udp) if c.verified => format!(
                "Reachable and authorized: {} ({}){}",
                c.display_name.clone().unwrap_or_default(),
                c.employee_id.clone().unwrap_or_default(),
                if udp {
                    ""
                } else {
                    " · UDP discovery does not reach it"
                }
            ),
            (Some(c), _) => format!(
                "Reachable, but device {} is not authorized in this organization",
                c.fingerprint
            ),
            (None, _) => {
                let connected = result
                    .steps
                    .iter()
                    .any(|s| s.name.ends_with("tcp_connect") && s.ok);
                match result.steps.iter().rev().find(|s| !s.ok) {
                    Some(s) if connected => format!(
                        "Port reachable, but the connection was refused: {}",
                        s.detail
                    ),
                    _ => "Unreachable on the messaging port.".into(),
                }
            }
        };
        result
    }

    async fn current_unicast_targets(&self) -> Vec<SocketAddrV4> {
        let cfg = self.effective_discovery().await;
        let mut targets = Vec::new();
        for p in cfg.manual_peers.iter().filter(|p| p.enabled) {
            let port = p.discovery_port.unwrap_or(cfg.discovery_port);
            for v4 in Self::resolve_v4(&p.host).await {
                targets.push(SocketAddrV4::new(v4, port));
            }
        }
        targets.extend(self.pex_targets.read().await.iter().copied());
        targets
    }

    pub async fn port_self_test(&self) -> PortSelfTest {
        let cfg = self.config.read().await.discovery.clone();
        let mut checks = Vec::new();
        let lan_ip = self
            .ifaces
            .current()
            .await
            .into_iter()
            .filter(|i| i.eligible)
            .find_map(|i| i.ipv4);
        let mut tcp_targets = vec![("loopback".to_string(), std::net::Ipv4Addr::LOCALHOST)];
        if let Some(ip) = lan_ip {
            tcp_targets.push(("LAN address".into(), ip));
        }
        for (label, ip) in tcp_targets {
            let addr = SocketAddr::V4(SocketAddrV4::new(ip, cfg.messaging_port));
            let o = probe_secure(addr, &self.tls, &*self.auth).await;
            let detail = if o.reachable {
                "listener accepted the TLS connection and answered HELLO".to_string()
            } else {
                o.steps
                    .last()
                    .map(|s| s.detail.clone())
                    .unwrap_or_else(|| "failed".into())
            };
            checks.push(PortCheck {
                label: format!("Messaging ({label})"),
                protocol: "tcp".into(),
                addr: addr.to_string(),
                ok: o.reachable,
                detail,
            });
        }
        {
            // A TCP connect is enough here: the TLS and authorization rules of the
            // file port are the same code as the messaging port's, tested above.
            let addr = SocketAddr::V4(SocketAddrV4::new(
                std::net::Ipv4Addr::LOCALHOST,
                cfg.file_port,
            ));
            let bound = self.file_port_bound().await;
            let reachable =
                tokio::time::timeout(Duration::from_secs(2), tokio::net::TcpStream::connect(addr))
                    .await
                    .map(|r| r.is_ok())
                    .unwrap_or(false);
            checks.push(PortCheck {
                label: "File transfer".into(),
                protocol: "tcp".into(),
                addr: addr.to_string(),
                ok: bound.is_some() && reachable,
                detail: match (bound, reachable) {
                    (Some(_), true) => "listener accepted the connection".into(),
                    (Some(_), false) => {
                        "listening, but the connection was not accepted (firewall?)".into()
                    }
                    (None, _) => {
                        "not listening: the port could not be bound (in use by another program?)"
                            .into()
                    }
                },
            });
        }
        let lb = self.loopback_test().await;
        checks.push(PortCheck {
            label: "Discovery".into(),
            protocol: "udp".into(),
            addr: format!("0.0.0.0:{}", cfg.discovery_port),
            ok: lb.ok,
            detail: lb.message,
        });
        let all_ok = checks.iter().all(|c| c.ok);
        PortSelfTest { checks, all_ok }
    }

    pub async fn recent_connections(&self, limit: u32) -> Vec<ConnectionLogEntry> {
        self.store
            .run(move |c| peers_repo::recent_connections(c, limit))
            .await
            .unwrap_or_default()
    }

    async fn log_record(&self, r: ConnectionRecord) {
        let now = qtonz_store::now_ms();
        let device_id = r
            .claimed
            .as_ref()
            .and_then(|c| DeviceId::from_hex(&c.device_id).ok());
        let detail = match (&r.detail, &r.claimed) {
            (Some(d), Some(c)) => Some(format!(
                "{d} · {}",
                if c.verified {
                    format!(
                        "{} ({})",
                        c.display_name.clone().unwrap_or_default(),
                        c.fingerprint
                    )
                } else {
                    format!("unverified {}", c.fingerprint)
                }
            )),
            (None, Some(c)) => Some(if c.verified {
                format!(
                    "{} ({})",
                    c.display_name.clone().unwrap_or_default(),
                    c.fingerprint
                )
            } else {
                format!("unverified {}", c.fingerprint)
            }),
            (d, None) => d.clone(),
        };
        let row = ConnectionLogEntry {
            id: 0,
            ts_ms: now,
            device_id,
            remote_addr: Some(r.remote_addr.clone()),
            direction: r.direction.clone(),
            phase: r.phase.clone(),
            outcome: if r.ok { "ok".into() } else { "fail".into() },
            detail,
            duration_ms: Some(r.duration_ms),
        };
        let for_db = row.clone();
        let _ = self
            .store
            .run(move |c| {
                peers_repo::log_connection(
                    c,
                    for_db.ts_ms,
                    for_db.device_id.as_ref(),
                    for_db.remote_addr.as_deref(),
                    &for_db.direction,
                    &for_db.phase,
                    &for_db.outcome,
                    for_db.detail.as_deref(),
                    for_db.duration_ms,
                )
            })
            .await;
        if !r.ok && r.phase != "tcp" {
            let subject = r.remote_addr.clone();
            let d = r.detail.clone();
            let _ = self
                .store
                .run(move |c| {
                    qtonz_store::repo::audit::log(
                        c,
                        now,
                        "security",
                        "peer_auth_failed",
                        device_id.as_ref(),
                        None,
                        Some(&subject),
                        d.as_deref(),
                        "warn",
                    )
                })
                .await;
        }
        self.bus.emit(CoreEvent::ConnectionLogged(row));
    }

    async fn log_outbound(&self, o: &qtonz_net::transport::ProbeOutcome) {
        let last = o.steps.last();
        self.log_record(ConnectionRecord {
            direction: "dial".into(),
            remote_addr: o.addr.clone(),
            phase: last.map(|s| s.name.clone()).unwrap_or_else(|| "tcp".into()),
            ok: o.reachable,
            detail: last.map(|s| s.detail.clone()),
            claimed: o.claimed.clone(),
            duration_ms: o.steps.iter().map(|s| s.duration_ms).sum(),
        })
        .await;
    }

    /* ---------------------------------------------------------------- status */

    pub async fn network_status(&self) -> NetworkStatus {
        let cfg = self.config.read().await;
        let ports = ListenPorts {
            discovery: cfg.discovery.discovery_port,
            messaging: cfg.discovery.messaging_port,
            file: cfg.discovery.file_port,
        };
        drop(cfg);
        let ifaces = self.ifaces.current().await;
        let devices = self.devices().await;
        let mut s = compute_status(StatusInputs {
            ifaces: &ifaces,
            ports,
            discovery_active: self.discovery.is_running(),
            listener_bound: self.peers.bound_port().is_some(),
            devices_online: devices.iter().filter(|d| d.online).count() as u32,
            devices_known: devices.len() as u32,
            uptime_secs: self.started.elapsed().as_secs(),
        });
        s.peers_online = self.peers.connected().await.len() as u32;
        s.pending_messages = self.sync.pending_count();
        s.active_transfers = self.transfers.lock().unwrap().len() as u32;
        s
    }

    pub async fn app_info(&self) -> AppInfo {
        let cfg = self.config.read().await;
        AppInfo {
            app_version: crate::APP_VERSION.into(),
            protocol_version: qtonz_proto::PROTOCOL_VERSION,
            os: platform::os_name().into(),
            arch: platform::arch().into(),
            hostname: crate::config::default_device_name(),
            device_name: cfg.device_name.clone(),
            device_id: self.key.device_id().to_hex(),
            fingerprint: self.key.device_id().fingerprint(),
            data_dir: self.paths.data_dir.display().to_string(),
            config_path: self.paths.config_path.display().to_string(),
            logs_dir: self.paths.logs_dir.display().to_string(),
            db_path: self.paths.db_path.display().to_string(),
            enrollment_state: self.identity_state().await,
        }
    }

    pub async fn firewall_guidance(&self) -> platform::FirewallGuidance {
        let cfg = self.config.read().await;
        platform::firewall_guidance(&cfg.discovery)
    }

    pub async fn shutdown(&self) {
        self.enroll_cancel().await;
        for t in self.transfers.lock().unwrap().values() {
            t.cancel.cancel();
        }
        self.stop_file_server().await;
        self.discovery.stop().await;
        self.peers.stop().await;
        self.ifaces.stop();
        info!("AppCore stopped");
    }

    /* ----------------------------------------------------------------- tasks */

    fn spawn_iface_forwarder(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let mut rx = self.ifaces.subscribe();
        tokio::spawn(async move {
            while let Ok(change) = rx.recv().await {
                let Some(core) = weak.upgrade() else { break };
                core.bus.emit(CoreEvent::InterfacesChanged(change));
                let status = core.network_status().await;
                core.bus.emit(CoreEvent::NetworkStatus(status));
            }
        });
    }

    fn spawn_discovery_consumer(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let mut rx = self.discovery.subscribe();
        tokio::spawn(async move {
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => ev,
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!("discovery consumer lagged by {n} events");
                        continue;
                    }
                    Err(_) => break,
                };
                let Some(core) = weak.upgrade() else { break };
                match ev {
                    DiscoveryEvent::Seen(c) => core.on_candidate(c).await,
                    DiscoveryEvent::Stats(s) => {
                        core.bus.emit(CoreEvent::DiscoveryStats(s));
                        let status = core.network_status().await;
                        core.bus.emit(CoreEvent::NetworkStatus(status));
                    }
                    DiscoveryEvent::Started { .. } | DiscoveryEvent::Stopped => {
                        let status = core.network_status().await;
                        core.bus.emit(CoreEvent::NetworkStatus(status));
                    }
                    DiscoveryEvent::OwnEcho { .. } => {}
                }
            }
        });
    }

    fn spawn_peer_consumer(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let mut rx = self.peers.subscribe();
        tokio::spawn(async move {
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => ev,
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!("peer consumer lagged by {n} events");
                        continue;
                    }
                    Err(_) => break,
                };
                let Some(core) = weak.upgrade() else { break };
                match ev {
                    PeerEvent::Connected { info, remote, .. } => {
                        // Remember where this device listens so we can dial it after a
                        // restart even if discovery never sees it (doc 03 §7).
                        if let SocketAddr::V4(a) = remote {
                            let addr = SocketAddrV4::new(*a.ip(), info.listen_ports.msg);
                            core.book.note(info.device_id, addr);
                            let (id, ip, mp, fp) = (
                                info.device_id,
                                a.ip().to_string(),
                                info.listen_ports.msg,
                                info.listen_ports.file,
                            );
                            let now = qtonz_store::now_ms();
                            let _ = core
                                .store
                                .run(move |c| {
                                    peers_repo::upsert_address(
                                        c,
                                        &id,
                                        &ip,
                                        mp,
                                        fp,
                                        AddressSource::Inbound,
                                        now,
                                    )?;
                                    peers_repo::record_attempt(c, &id, &ip, mp, true, None, now)
                                })
                                .await;
                        }
                        core.note_peer_version(
                            info.device_id,
                            qtonz_proto::policy::PolicyKind::DirectorySnapshot,
                            info.directory_version,
                        )
                        .await;
                        core.note_peer_version(
                            info.device_id,
                            qtonz_proto::policy::PolicyKind::RevocationList,
                            info.revocation_version,
                        )
                        .await;
                        core.note_peer_version(
                            info.device_id,
                            qtonz_proto::policy::PolicyKind::PolicyBundle,
                            info.policy_version,
                        )
                        .await;
                        core.peer_presence
                            .lock()
                            .unwrap()
                            .insert(info.device_id, info.presence);
                        core.push_documents_to(info.device_id).await;
                        core.sync_on_connected(info.device_id).await;
                        if info.capabilities.iter().any(|c| c == CAP_PEX) {
                            if let Ok(f) = Frame::new(FrameType::Peers, &core.our_peers()) {
                                core.peers.send(&info.device_id, f).await;
                            }
                        }
                        let now = qtonz_store::now_ms();
                        let id = info.device_id;
                        let _ = core
                            .store
                            .run(move |c| devices_repo::touch_last_seen(c, &id, now))
                            .await;
                        core.bus
                            .emit(CoreEvent::PeersChanged(core.connected_peers().await));
                        core.bus
                            .emit(CoreEvent::DevicesChanged(core.devices().await));
                        let status = core.network_status().await;
                        core.bus.emit(CoreEvent::NetworkStatus(status));
                    }
                    PeerEvent::Disconnected { device_id, reason } => {
                        if reason.starts_with(qtonz_net::transport::connection::RATE_LIMIT_REASON) {
                            warn!(peer = %device_id.short(), "{reason}");
                            let now = qtonz_store::now_ms();
                            let _ = core
                                .store
                                .run(move |c| {
                                    qtonz_store::repo::audit::log(
                                        c,
                                        now,
                                        "security",
                                        "rate_limited",
                                        Some(&device_id),
                                        None,
                                        Some("connection closed"),
                                        Some(&reason),
                                        "warn",
                                    )
                                })
                                .await;
                        }
                        {
                            let connected: std::collections::HashSet<DeviceId> = core
                                .peers
                                .connected()
                                .await
                                .iter()
                                .map(|c| c.device_id())
                                .collect();
                            core.peer_presence
                                .lock()
                                .unwrap()
                                .retain(|d, _| connected.contains(d));
                        }
                        core.bus
                            .emit(CoreEvent::PeersChanged(core.connected_peers().await));
                        core.bus
                            .emit(CoreEvent::DevicesChanged(core.devices().await));
                        let status = core.network_status().await;
                        core.bus.emit(CoreEvent::NetworkStatus(status));
                    }
                    PeerEvent::Frame { device_id, frame } => match frame.ty {
                        FrameType::Policy => {
                            if let Ok(p) = frame.decode_payload::<Policy>() {
                                core.on_policy_frame(device_id, p).await;
                            }
                        }
                        FrameType::PolicyAck => {
                            if let Ok(a) = frame.decode_payload::<PolicyAck>() {
                                core.on_policy_ack(device_id, a).await;
                            }
                        }
                        FrameType::Peers => {
                            if let Ok(p) = frame.decode_payload::<Peers>() {
                                core.apply_pex(&p, Some(device_id)).await;
                            }
                        }
                        FrameType::DiagAuditPull => {
                            if let Ok(r) =
                                frame.decode_payload::<qtonz_proto::diag::DiagAuditPull>()
                            {
                                core.on_audit_pull(device_id, r).await;
                            }
                        }
                        FrameType::DiagAuditResult => {
                            if let Ok(r) =
                                frame.decode_payload::<qtonz_proto::diag::DiagAuditResult>()
                            {
                                core.on_audit_result(device_id, r);
                            }
                        }
                        FrameType::Ephemeral => {
                            if let Ok(e) =
                                frame.decode_payload::<qtonz_proto::ephemeral::Ephemeral>()
                            {
                                core.on_ephemeral(device_id, e).await;
                            }
                        }
                        FrameType::SyncOffer => {
                            if let Ok(o) = frame.decode_payload::<qtonz_proto::sync::SyncOffer>() {
                                core.on_sync_offer(device_id, o).await;
                            }
                        }
                        FrameType::Events => {
                            match frame.decode_payload::<qtonz_proto::sync::EventsBatch>() {
                                Ok(b) => core.on_events(device_id, b).await,
                                Err(e) => {
                                    warn!(from = %device_id.short(), "undecodable EVENTS frame: {e}")
                                }
                            }
                        }
                        FrameType::Ack => {
                            if let Ok(a) = frame.decode_payload::<qtonz_proto::sync::Ack>() {
                                core.on_ack(device_id, a).await;
                            }
                        }
                        other => {
                            debug!(from = %device_id.short(), ?other, "frame ignored (not implemented in this phase)")
                        }
                    },
                    PeerEvent::Presence {
                        device_id,
                        presence,
                    } => {
                        core.peer_presence
                            .lock()
                            .unwrap()
                            .insert(device_id, presence);
                        core.bus
                            .emit(CoreEvent::PeersChanged(core.connected_peers().await));
                    }
                    PeerEvent::Attempt(r) => core.log_record(r).await,
                    PeerEvent::ListenerBound { .. } | PeerEvent::ListenerFailed { .. } => {
                        let status = core.network_status().await;
                        core.bus.emit(CoreEvent::NetworkStatus(status));
                    }
                    PeerEvent::RestrictedOpened { .. } => {}
                }
            }
        });
    }

    /// Persist authorizations learned from valid HELLOs of devices the directory had
    /// not told us about yet.
    fn spawn_learned_consumer(
        self: &Arc<Self>,
        mut rx: mpsc::UnboundedReceiver<DeviceAuthorization>,
    ) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(cert) = rx.recv().await {
                let Some(core) = weak.upgrade() else { break };
                let now = qtonz_store::now_ms();
                let raw = match cert.encode() {
                    Ok(b) => b,
                    Err(_) => continue,
                };
                let row = devices_repo::DeviceRow {
                    device_id: cert.device_id,
                    pubkey: cert.device_pubkey.clone(),
                    employee_id: cert.employee_id.to_string(),
                    device_name: cert.device_name.clone(),
                    platform: Some(cert.platform.clone()),
                    auth_cert: raw,
                    auth_serial: cert.serial as i64,
                    auth_issued_ms: cert.issued_ms as i64,
                    auth_expires_ms: cert.expires_ms.map(|e| e as i64),
                    status: "active".into(),
                    revoked_reason: None,
                    last_seen_ms: Some(now),
                    trust: "active".into(),
                };
                let emp = cert.employee_id.to_string();
                let name = cert.display_name.clone();
                let _ = core
                    .store
                    .run(move |c| {
                        if qtonz_store::repo::directory::list_users(c)?
                            .iter()
                            .all(|u| u.employee_id != emp)
                        {
                            qtonz_store::repo::directory::upsert_user(
                                c,
                                &qtonz_store::repo::directory::UserRow {
                                    employee_id: emp.clone(),
                                    display_name: name,
                                    department_id: None,
                                    designation: None,
                                    email: None,
                                    is_admin: false,
                                    status: "active".into(),
                                    directory_version: 0,
                                },
                                now,
                            )?;
                        }
                        devices_repo::upsert_device(c, &row, now)
                    })
                    .await;
            }
        });
    }
}

/// Kept for callers that still refer to the Phase 4 organization id placeholder.
pub fn unenrolled_org() -> OrgId {
    OrgId::ZERO
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::identity::{CreateOrgRequest, JoinRequest};
    use qtonz_identity::authorization::AuthorizationRequest;

    fn free_udp_port() -> u16 {
        std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }
    fn free_tcp_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    async fn core_with(dir: &std::path::Path, name: &str) -> (Arc<AppCore>, u16, u16) {
        qtonz_net::BIND_LOOPBACK_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
        std::env::set_var("QTONZ_NO_KEYCHAIN", "1");
        let (udp, tcp) = (free_udp_port(), free_tcp_port());
        let paths = AppPaths::from_data_dir(dir);
        let mut cfg = AppConfig {
            device_name: name.into(),
            ..AppConfig::default()
        };
        cfg.discovery.discovery_port = udp;
        cfg.discovery.messaging_port = tcp;
        // Several devices on one host: each needs its own file port too.
        cfg.discovery.file_port = free_tcp_port();
        cfg.discovery.udp_broadcast = false;
        // Tests never announce to the real office networks.
        cfg.discovery.broadcast_targets.clear();
        cfg.save(&paths.config_path).unwrap();
        (AppCore::start(paths).await.unwrap(), udp, tcp)
    }

    async fn wait_for(
        mut f: impl FnMut() -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>,
        secs: u64,
    ) -> bool {
        for _ in 0..(secs * 10) {
            if f().await {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    /// A creates the organization, N joins and is approved; both end up connected.
    async fn enrolled_pair(
        da: &std::path::Path,
        dn: &std::path::Path,
    ) -> (Arc<AppCore>, Arc<AppCore>) {
        let (a, _, ta) = core_with(da, "admin-pc").await;
        let (n, _, _) = core_with(dn, "new-pc").await;
        a.org_create(CreateOrgRequest {
            org_name: "Qtonz Test".into(),
            employee_id: "QT-0001".into(),
            display_name: "Admin".into(),
            department_id: "IT".into(),
            department_name: "IT".into(),
            designation: "Administrator".into(),
            export_passphrase: "correct horse battery".into(),
        })
        .await
        .unwrap();
        n.enroll_start(JoinRequest {
            employee_id: "QT-0002".into(),
            display_name: "Newbie".into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(ta),
            token: None,
        })
        .await
        .unwrap();
        let a2 = a.clone();
        assert!(
            wait_for(
                move || {
                    let a = a2.clone();
                    Box::pin(async move { !a.pending_enrollments().await.is_empty() })
                },
                10
            )
            .await
        );
        let pending = a.pending_enrollments().await;
        a.admin_approve(
            &pending[0].row.request_id,
            AuthorizationRequest {
                employee_id: "".into(),
                display_name: "".into(),
                department_id: "DEV".into(),
                designation: "Engineer".into(),
                roles: vec![],
                device_name: "".into(),
                platform: "".into(),
                expires_days: None,
            },
        )
        .await
        .unwrap();
        let (a3, n3) = (a.clone(), n.clone());
        assert!(
            wait_for(
                move || {
                    let (a, n) = (a3.clone(), n3.clone());
                    Box::pin(async move {
                        a.connected_peers().await.len() == 1 && n.connected_peers().await.len() == 1
                    })
                },
                20
            )
            .await,
            "peers did not connect"
        );
        (a, n)
    }

    async fn texts(core: &Arc<AppCore>, conv: &str) -> Vec<String> {
        core.messages(conv, None, 500)
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.text.unwrap_or_else(|| "<deleted>".into()))
            .collect()
    }

    async fn wait_texts(core: &Arc<AppCore>, conv: &str, want: &[&str], secs: u64) {
        for _ in 0..(secs * 10) {
            if texts(core, conv).await == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("expected {want:?}, got {:?}", texts(core, conv).await);
    }

    /// Phase 6 on one host: live delivery with ACK and receipts, edit, read marker,
    /// queueing while the peer is offline, delivery after it restarts (no loss, no
    /// duplicates), and restore from an older backup without reusing sequence numbers.
    #[tokio::test]
    async fn messages_sync_offline_queue_and_restore() {
        let da = tempfile::tempdir().unwrap();
        let dn = tempfile::tempdir().unwrap();
        let (a, n) = enrolled_pair(da.path(), dn.path()).await;

        // Live delivery.
        let conv = a.open_dm("QT-0002").await.unwrap();
        assert!(a.open_dm("QT-0001").await.is_err(), "no DM with yourself");
        assert!(a.open_dm("QT-9999").await.is_err(), "unknown employee");
        let m1 = a.send_message(&conv, "hello", None).await.unwrap();
        wait_texts(&n, &conv, &["hello"], 10).await;
        let nc = n.conversations().await;
        assert_eq!(nc.len(), 1);
        assert_eq!(nc[0].row.unread_count, 1);
        assert_eq!(nc[0].display_title, "Admin");
        assert!(nc[0].peer_connected);
        // The ACK came back: delivered to N's one device, nothing pending.
        let a2 = a.clone();
        let c2 = conv.clone();
        assert!(
            wait_for(
                move || {
                    let (a, c) = (a2.clone(), c2.clone());
                    Box::pin(async move {
                        let m = a.messages(&c, None, 10).await.unwrap();
                        m[0].send_state == "delivered_all" && m[0].delivered_devices == 1
                    })
                },
                5
            )
            .await,
            "no delivery receipt"
        );
        assert_eq!(a.network_status().await.pending_messages, 0);

        // Reply, edit, read marker.
        n.mark_read(&conv).await.unwrap();
        assert_eq!(n.conversations().await[0].row.unread_count, 0);
        n.send_message(&conv, "hi admin", Some(&m1)).await.unwrap();
        a.edit_message(&conv, &m1, "hello!").await.unwrap();
        wait_texts(&a, &conv, &["hello!", "hi admin"], 10).await;
        wait_texts(&n, &conv, &["hello!", "hi admin"], 10).await;
        assert!(
            n.edit_message(&conv, &m1, "hijack").await.is_err(),
            "only the author may edit"
        );

        // N goes offline; A keeps writing. Messages are queued, not lost.
        let n_paths = n.paths.clone();
        n.shutdown().await;
        drop(n);
        let a3 = a.clone();
        assert!(
            wait_for(
                move || {
                    let a = a3.clone();
                    Box::pin(async move { a.connected_peers().await.is_empty() })
                },
                10
            )
            .await
        );
        a.send_message(&conv, "while you were away 1", None)
            .await
            .unwrap();
        a.send_message(&conv, "while you were away 2", None)
            .await
            .unwrap();
        assert_eq!(a.network_status().await.pending_messages, 2);
        let rows = a.messages(&conv, None, 10).await.unwrap();
        assert_eq!(rows[3].send_state, "pending");

        // N comes back (same data directory): the queue drains.
        let n = AppCore::start(n_paths).await.unwrap();
        let all = [
            "hello!",
            "hi admin",
            "while you were away 1",
            "while you were away 2",
        ];
        wait_texts(&n, &conv, &all, 30).await;
        let a4 = a.clone();
        assert!(
            wait_for(
                move || {
                    let a = a4.clone();
                    Box::pin(async move { a.network_status().await.pending_messages == 0 })
                },
                10
            )
            .await,
            "queue not drained after reconnect"
        );
        assert_eq!(
            a.dump_events(&conv).await.unwrap(),
            n.dump_events(&conv).await.unwrap()
        );

        // Backup, write more, restore the older backup: the newer message comes back
        // from N and the next one continues the sequence.
        let backup = a.backup_now().await.unwrap();
        assert!(a.backups().iter().any(|b| b.path == backup.path));
        a.send_message(&conv, "after backup", None).await.unwrap();
        let mut five = all.to_vec();
        five.push("after backup");
        wait_texts(&n, &conv, &five, 10).await;
        a.backup_restore(&backup.path).await.unwrap();
        wait_texts(&a, &conv, &five, 15).await;
        a.send_message(&conv, "after restore", None).await.unwrap();
        five.push("after restore");
        wait_texts(&n, &conv, &five, 10).await;
        let dump = a.dump_events(&conv).await.unwrap();
        assert_eq!(dump, n.dump_events(&conv).await.unwrap());
        let mut seqs: Vec<(String, u64)> = dump
            .iter()
            .map(|e| (e.author_device.clone(), e.seq))
            .collect();
        let total = seqs.len();
        seqs.sort();
        seqs.dedup();
        assert_eq!(seqs.len(), total, "a sequence number was reused");
        assert!(
            a.backup_restore(
                &dn.path()
                    .join("data")
                    .join("qtonz.db")
                    .display()
                    .to_string()
            )
            .await
            .is_err(),
            "another device's database must be refused"
        );

        a.shutdown().await;
        n.shutdown().await;
    }

    /// Enroll one more device into A's organization and wait until it is connected to A.
    async fn join_org(
        a: &Arc<AppCore>,
        dir: &std::path::Path,
        device: &str,
        employee: &str,
        display: &str,
    ) -> Arc<AppCore> {
        let ta = a.config().await.discovery.messaging_port;
        let (n, _, _) = core_with(dir, device).await;
        n.enroll_start(JoinRequest {
            employee_id: employee.into(),
            display_name: display.into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(ta),
            token: None,
        })
        .await
        .unwrap();
        let mut request_id = None;
        for _ in 0..100 {
            if let Some(p) = a
                .pending_enrollments()
                .await
                .into_iter()
                .find(|p| p.row.requested_employee.as_deref() == Some(employee))
            {
                request_id = Some(p.row.request_id);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        a.admin_approve(
            &request_id.expect("pending request"),
            AuthorizationRequest {
                employee_id: "".into(),
                display_name: "".into(),
                department_id: "DEV".into(),
                designation: "Engineer".into(),
                roles: vec![],
                device_name: "".into(),
                platform: "".into(),
                expires_days: None,
            },
        )
        .await
        .unwrap();
        let n2 = n.clone();
        assert!(
            wait_for(
                move || {
                    let n = n2.clone();
                    // Connected to the administrator; it may also reach other members
                    // through the addresses it was given at enrollment.
                    Box::pin(
                        async move { n.connected_peers().await.iter().any(|p| p.info.is_admin) },
                    )
                },
                20
            )
            .await,
            "{employee} did not connect"
        );
        n
    }

    async fn until<F, Fut>(what: &str, secs: u64, mut f: F)
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        for _ in 0..(secs * 10) {
            if f().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("timed out waiting for: {what}");
    }

    /// Phase 8 on one host with three devices in a star (B and C each connect only to
    /// A): group creation, relay of a member's message through A, roles, rename,
    /// change notices, a mention overriding mute, removal and leaving.
    #[tokio::test]
    async fn groups_relay_roles_mentions_and_removal() {
        use crate::api::messaging::CreateGroupRequest;
        let (da, db, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QT-0003", "Carol").await;
        until("B knows Carol from the directory", 15, || async {
            b.users().await.iter().any(|u| u.employee_id == "QT-0003")
        })
        .await;

        let gid = a
            .create_group(CreateGroupRequest {
                name: "Design".into(),
                description: "Screens and flows".into(),
                members: vec!["QT-0002".into(), "QT-0003".into()],
                permissions: None,
            })
            .await
            .unwrap();
        assert!(a
            .create_group(CreateGroupRequest {
                name: "  ".into(),
                description: String::new(),
                members: vec![],
                permissions: None,
            })
            .await
            .is_err());
        assert!(a
            .create_group(CreateGroupRequest {
                name: "X".into(),
                description: String::new(),
                members: vec!["QT-9999".into()],
                permissions: None,
            })
            .await
            .is_err());
        for (who, core) in [("B", &b), ("C", &c)] {
            until(&format!("{who} has the group"), 10, || async {
                core.conversations()
                    .await
                    .iter()
                    .any(|v| v.row.kind == "group" && v.display_title == "Design" && v.i_am_member)
            })
            .await;
        }
        let info = c.group_info(&gid).await.unwrap();
        assert_eq!(info.members.len(), 3);
        assert_eq!(info.my_role.as_deref(), Some("member"));
        assert_eq!(info.created_by, "QT-0001");
        assert_eq!(info.description, "Screens and flows");

        // Make it a star: B and C refuse each other's device (a local block, as a
        // stand-in for two machines that cannot reach each other). B's message then
        // reaches C only through A.
        until("B has Carol's device", 15, || async {
            b.trust.get(&c.device_id()).is_some() && c.trust.get(&b.device_id()).is_some()
        })
        .await;
        b.admin_block_device(&c.device_id().to_hex(), true)
            .await
            .unwrap();
        c.admin_block_device(&b.device_id().to_hex(), true)
            .await
            .unwrap();
        until("B and C are each connected to A only", 15, || async {
            b.connected_peers().await.len() == 1 && c.connected_peers().await.len() == 1
        })
        .await;
        b.send_message(&gid, "hello team", None).await.unwrap();
        wait_texts(&a, &gid, &["hello team"], 10).await;
        wait_texts(&c, &gid, &["hello team"], 15).await;
        assert_eq!(
            c.dump_events(&gid).await.unwrap(),
            a.dump_events(&gid).await.unwrap()
        );

        // Members cannot administer; an administrator can hand the role on.
        assert!(c.group_add_member(&gid, "QT-0002").await.is_err());
        assert!(b
            .group_update(&gid, Some("Mine".into()), None, None)
            .await
            .is_err());
        a.group_set_admin(&gid, "QT-0002", true).await.unwrap();
        until("B is an administrator", 10, || async {
            b.group_info(&gid).await.unwrap().my_role.as_deref() == Some("admin")
        })
        .await;
        b.group_update(&gid, Some("Design Team".into()), None, None)
            .await
            .unwrap();
        until("C sees the new name (relayed)", 15, || async {
            c.group_info(&gid).await.unwrap().name == "Design Team"
        })
        .await;
        let kinds: Vec<String> = c
            .group_notices(&gid)
            .await
            .unwrap()
            .into_iter()
            .map(|n| n.kind)
            .collect();
        assert_eq!(kinds, vec!["created", "admin_granted", "renamed"]);

        // A mention notifies even in a muted conversation; other messages do not.
        c.set_conversation_muted(&gid, true).await.unwrap();
        b.set_conversation_muted(&gid, true).await.unwrap();
        a.send_message_with(
            &gid,
            "@Carol please review",
            None,
            &["QT-0003".into(), "QT-7777".into()],
        )
        .await
        .unwrap();
        wait_texts(&c, &gid, &["hello team", "@Carol please review"], 10).await;
        let note = c.notification_for(&gid).await.expect("mention notifies");
        assert_eq!(note.title, "Admin mentioned you in Design Team");
        assert!(
            b.notification_for(&gid).await.is_none(),
            "B is muted and not mentioned"
        );
        let last = c.messages(&gid, None, 10).await.unwrap().pop().unwrap();
        assert_eq!(last.mentions, vec!["QT-0003".to_string()]);

        // Carol is removed: she learns of it, keeps the history, receives nothing more.
        a.group_remove_member(&gid, "QT-0003").await.unwrap();
        until("C knows it was removed", 10, || async {
            c.conversations()
                .await
                .iter()
                .any(|v| v.row.conversation_id.to_string() == gid && !v.i_am_member)
        })
        .await;
        assert!(c.send_message(&gid, "still here?", None).await.is_err());
        a.send_message(&gid, "after Carol left", None)
            .await
            .unwrap();
        wait_texts(
            &b,
            &gid,
            &["hello team", "@Carol please review", "after Carol left"],
            10,
        )
        .await;
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(
            texts(&c, &gid).await,
            vec!["hello team", "@Carol please review"],
            "nothing after the removal reaches the removed member"
        );
        assert_eq!(a.network_status().await.pending_messages, 0);

        // Leaving: fine while another administrator remains; the last one out too.
        b.group_leave(&gid).await.unwrap();
        until("A sees B gone", 10, || async {
            a.group_info(&gid).await.unwrap().members.len() == 1
        })
        .await;
        a.group_leave(&gid).await.unwrap();
        assert!(a.group_info(&gid).await.unwrap().my_role.is_none());

        for core in [a, b, c] {
            core.shutdown().await;
        }
    }

    async fn attachment_of(
        core: &Arc<AppCore>,
        conv: &str,
        name: &str,
    ) -> Option<crate::api::messaging::AttachmentRow> {
        core.messages(conv, None, 100)
            .await
            .unwrap()
            .into_iter()
            .flat_map(|m| m.attachments)
            .find(|a| a.name == name)
    }

    async fn wait_state(core: &Arc<AppCore>, conv: &str, name: &str, state: &str, secs: u64) {
        for _ in 0..(secs * 10) {
            if attachment_of(core, conv, name).await.map(|a| a.state) == Some(state.to_string()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!(
            "{name} did not become {state}: {:?}",
            attachment_of(core, conv, name).await.map(|a| a.state)
        );
    }

    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|i| (i as u8).wrapping_mul(17).wrapping_add(seed))
            .collect()
    }

    /// Phase 9 on one host with three devices: a file sent with a message, fetched
    /// on request and verified; an image fetched automatically with its preview; a
    /// program never fetched or opened automatically; the size limit; nobody outside
    /// the conversation gets the file; a damaged copy on the sender detected and the
    /// file taken from another member; a deleted message ends access to its file.
    #[tokio::test]
    async fn files_send_fetch_verify_and_safety() {
        use crate::api::messaging::CreateGroupRequest;
        let (da, db, dc, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QT-0003", "Carol").await;
        let dm = a.open_dm("QT-0002").await.unwrap();
        let pst = a.port_self_test().await;
        assert!(
            pst.checks
                .iter()
                .any(|c| c.label == "File transfer" && c.ok),
            "{pst:?}"
        );

        // A document: metadata arrives with the message, bytes only when asked for.
        let report = work.path().join("Q3 report (final).txt");
        let report_bytes = pattern(700_000, 3);
        std::fs::write(&report, &report_bytes).unwrap();
        let sent = a
            .send_file(&dm, &report.display().to_string(), "the report")
            .await
            .unwrap();
        wait_state(&b, &dm, "Q3 report (final).txt", "remote", 10).await;
        let msg = b.messages(&dm, None, 10).await.unwrap().pop().unwrap();
        assert_eq!(msg.message_id.to_string(), sent);
        assert_eq!(msg.text.as_deref(), Some("the report"));
        let att = &msg.attachments[0];
        assert_eq!((att.size, att.mime.as_str()), (700_000, "text/plain"));
        assert!(att.thumb.is_none() && att.local_path.is_none());
        assert_eq!(
            attachment_of(&a, &dm, "Q3 report (final).txt")
                .await
                .unwrap()
                .state,
            "local",
            "the sender has it from the start"
        );
        let file_id = att.attachment_id.to_hex();
        assert!(
            b.open_attachment(&sent, &file_id).await.is_err(),
            "not downloaded yet"
        );
        b.download_attachment(&sent, &file_id).await.unwrap();
        wait_state(&b, &dm, "Q3 report (final).txt", "local", 15).await;
        let got = attachment_of(&b, &dm, "Q3 report (final).txt")
            .await
            .unwrap();
        let on_disk = std::path::PathBuf::from(got.local_path.unwrap());
        assert_eq!(std::fs::read(&on_disk).unwrap(), report_bytes);
        assert_eq!(
            on_disk.file_name().unwrap().to_string_lossy(),
            "Q3 report _final_.txt"
        );
        assert!(on_disk.starts_with(&b.paths.attachments_dir));
        assert!(b.transfers().is_empty());
        assert_eq!(b.network_status().await.active_transfers, 0);

        // An image: a preview travels in the message and the file follows by itself.
        let photo = work.path().join("whiteboard.png");
        image::RgbImage::from_fn(800, 600, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        })
        .save(&photo)
        .unwrap();
        a.send_file(&dm, &photo.display().to_string(), "")
            .await
            .unwrap();
        wait_state(&b, &dm, "whiteboard.png", "local", 20).await;
        let img = attachment_of(&b, &dm, "whiteboard.png").await.unwrap();
        assert_eq!((img.width, img.height), (Some(800), Some(600)));
        assert_eq!(img.mime, "image/png");
        assert_eq!(img.mime_sniffed.as_deref(), Some("image/png"));
        let thumb = img.thumb.unwrap();
        assert!(thumb.starts_with("data:image/jpeg;base64,/9j/") && thumb.len() < 45_000);

        // A program called like a picture's neighbour: never fetched by itself, and
        // once fetched on request, not opened from the app.
        let exe = work.path().join("holiday.jpg.exe");
        let mut mz = vec![b'M', b'Z'];
        mz.extend(pattern(4000, 1));
        std::fs::write(&exe, &mz).unwrap();
        let exe_msg = a
            .send_file(&dm, &exe.display().to_string(), "")
            .await
            .unwrap();
        wait_state(&b, &dm, "holiday.jpg.exe", "remote", 10).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let row = attachment_of(&b, &dm, "holiday.jpg.exe").await.unwrap();
        assert_eq!(
            row.state, "remote",
            "programs are not downloaded automatically"
        );
        b.download_attachment(&exe_msg, &row.attachment_id.to_hex())
            .await
            .unwrap();
        wait_state(&b, &dm, "holiday.jpg.exe", "local", 10).await;
        let err = b
            .open_attachment(&exe_msg, &row.attachment_id.to_hex())
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("program or script"), "{err}");

        // Carol is not in this conversation: knowing the id gets her nothing.
        let a_file_port = a.file_port_bound().await.unwrap();
        let req = qtonz_files::FetchRequest {
            addr: format!("127.0.0.1:{a_file_port}").parse().unwrap(),
            expect_device: a.device_id(),
            attachment_id: att.attachment_id,
            conversation_id: qtonz_proto::ConversationId::parse(&dm).unwrap(),
            name: "x".into(),
            expected_size: 700_000,
            cancel: tokio_util::sync::CancellationToken::new(),
        };
        match qtonz_files::fetch(&c.file_tls, &c.blobs, &req, |_, _| {}).await {
            Err(qtonz_files::FilesError::Refused(r)) => assert_eq!(r, "forbidden"),
            other => panic!("{other:?}"),
        }
        // Bob is, and can fetch it again the same way; after the message is deleted
        // he cannot.
        let b2 = qtonz_files::BlobStore::new(work.path().join("b-again"));
        assert!(qtonz_files::fetch(&b.file_tls, &b2, &req, |_, _| {})
            .await
            .is_ok());
        a.delete_message(&dm, &sent).await.unwrap();
        let b3 = qtonz_files::BlobStore::new(work.path().join("b-after-delete"));
        match qtonz_files::fetch(&b.file_tls, &b3, &req, |_, _| {}).await {
            Err(qtonz_files::FilesError::Refused(r)) => assert_eq!(r, "not_found"),
            other => panic!("{other:?}"),
        }

        // A group of three, with B and C connected to each other as well.
        until("B knows Carol from the directory", 20, || async {
            b.users().await.iter().any(|u| u.employee_id == "QT-0003")
                && b.trust.get(&c.device_id()).is_some()
        })
        .await;
        let c_port = c.config().await.discovery.messaging_port;
        let b_port = b.config().await.discovery.messaging_port;
        c.remember_address(
            b.device_id(),
            SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, b_port),
        );
        c.peers.kick();
        b.remember_address(
            c.device_id(),
            SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, c_port),
        );
        b.peers.kick();
        until("B and C are connected", 40, || async {
            b.connected_peers().await.len() == 2 && c.connected_peers().await.len() == 2
        })
        .await;
        let gid = a
            .create_group(CreateGroupRequest {
                name: "Launch".into(),
                description: String::new(),
                members: vec!["QT-0002".into(), "QT-0003".into()],
                permissions: None,
            })
            .await
            .unwrap();
        let plan = work.path().join("plan.bin");
        let plan_bytes = pattern(300_000, 9);
        std::fs::write(&plan, &plan_bytes).unwrap();
        let plan_msg = a
            .send_file(&gid, &plan.display().to_string(), "plan")
            .await
            .unwrap();
        wait_state(&b, &gid, "plan.bin", "remote", 15).await;
        wait_state(&c, &gid, "plan.bin", "remote", 15).await;
        let plan_id = attachment_of(&b, &gid, "plan.bin")
            .await
            .unwrap()
            .attachment_id
            .to_hex();
        b.download_attachment(&plan_msg, &plan_id).await.unwrap();
        wait_state(&b, &gid, "plan.bin", "local", 15).await;

        // The sender's copy gets damaged on disk (same size). Carol asks the sender
        // first, sees that the bytes do not match the message, and gets the file
        // from Bob instead.
        let a_copy = attachment_of(&a, &gid, "plan.bin")
            .await
            .unwrap()
            .local_path
            .unwrap();
        let mut damaged = plan_bytes.clone();
        damaged[1000] ^= 0xFF;
        std::fs::write(&a_copy, &damaged).unwrap();
        c.download_attachment(&plan_msg, &plan_id).await.unwrap();
        wait_state(&c, &gid, "plan.bin", "local", 20).await;
        let c_copy = attachment_of(&c, &gid, "plan.bin")
            .await
            .unwrap()
            .local_path
            .unwrap();
        assert_eq!(std::fs::read(c_copy).unwrap(), plan_bytes);

        // There is no size limit, also not through an old policy that carried one.
        a.admin_publish_policy(qtonz_identity::documents::PolicyBundle {
            max_file_mb: 1,
            ..Default::default()
        })
        .await
        .unwrap();
        let big = work.path().join("big.bin");
        let big_bytes = pattern(5_000_000, 4);
        std::fs::write(&big, &big_bytes).unwrap();
        let big_msg = a
            .send_file(&dm, &big.display().to_string(), "")
            .await
            .unwrap();
        wait_state(&b, &dm, "big.bin", "remote", 10).await;
        let big_id = attachment_of(&b, &dm, "big.bin")
            .await
            .unwrap()
            .attachment_id
            .to_hex();
        b.download_attachment(&big_msg, &big_id).await.unwrap();
        wait_state(&b, &dm, "big.bin", "local", 30).await;
        let got = attachment_of(&b, &dm, "big.bin")
            .await
            .unwrap()
            .local_path
            .unwrap();
        assert_eq!(std::fs::read(got).unwrap(), big_bytes);
        assert!(a.send_file(&dm, "Z:/no/such/file.txt", "").await.is_err());

        for core in [a, b, c] {
            core.shutdown().await;
        }
    }

    /// Phase 10 on one host with three devices: a policy published while one device
    /// is off (the propagation view shows who has it, before and after the device
    /// returns), the policy taking effect on discovery, an administrator reading a
    /// device's security log while a non-administrator is refused, removing a
    /// department, deactivating an employee, and the diagnostics report.
    #[tokio::test]
    async fn policy_propagation_audit_pull_and_deactivation() {
        let (da, db, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QT-0003", "Carol").await;
        let (b_id, c_id) = (b.device_id().to_hex(), c.device_id().to_hex());
        until("everyone has directory v3", 15, || async {
            b.identity_status().await.versions.directory == 3
                && c.identity_status().await.versions.directory == 3
        })
        .await;

        // Carol's PC is switched off; the administrator publishes a policy.
        let c_paths = c.paths.clone();
        c.shutdown().await;
        drop(c);
        until("A sees Carol gone", 10, || async {
            a.connected_peers().await.len() == 1
        })
        .await;
        let v = a
            .admin_publish_policy(qtonz_identity::documents::PolicyBundle {
                broadcast_targets: vec!["10.20.30.0/24".into(), "not a network".into()],
                seed_peers: vec!["10.9.9.9".into(), "relay.office.example:47021".into()],
                auto_download_mb: 0,
                message_edit_window_min: 5,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(v, 2, "creating the organization published policy v1");

        // Bob has it and uses it; the view shows Carol's device behind.
        until("B applied the policy", 10, || async {
            b.identity_status().await.versions.policy == v
        })
        .await;
        assert_eq!(b.current_policy().await.message_edit_window_min, 5);
        let eff = b.effective_discovery().await;
        let targets: Vec<String> = eff
            .broadcast_targets
            .iter()
            .map(|t| format!("{} -> {}", t.network, t.broadcast))
            .collect();
        assert_eq!(targets, vec!["10.20.30.0/24 -> 10.20.30.255"]);
        let seeds: Vec<(String, u16)> = eff
            .manual_peers
            .iter()
            .map(|p| (p.host.clone(), p.msg_port))
            .collect();
        assert_eq!(
            seeds,
            vec![
                ("10.9.9.9".to_string(), 37021),
                ("relay.office.example".to_string(), 47021)
            ]
        );
        assert!(
            b.config().await.discovery.broadcast_targets.is_empty(),
            "the device's own settings are not rewritten"
        );
        let row = |view: &crate::api::identity::PropagationView, id: &str| {
            view.rows
                .iter()
                .find(|r| r.device_id == id)
                .map(|r| (r.connected, r.acked.policy))
        };
        until("A has B's acknowledgement", 10, || async {
            row(&a.propagation_view().await, &b_id) == Some((true, v))
        })
        .await;
        let view = a.propagation_view().await;
        assert_eq!(view.current.policy, v);
        assert_eq!(
            row(&view, &c_id),
            Some((false, v - 1)),
            "Carol's device is off and behind"
        );

        // Carol's PC comes back: it receives the policy and the view catches up.
        let c = AppCore::start(c_paths).await.unwrap();
        until("C applied the policy", 30, || async {
            c.identity_status().await.versions.policy == v
        })
        .await;
        until("A has C's acknowledgement", 15, || async {
            row(&a.propagation_view().await, &c_id) == Some((true, v))
        })
        .await;

        // The administrator reads Bob's log; Bob cannot read the administrator's.
        let rows = a.admin_pull_audit(&b_id, 0, 100).await.unwrap();
        assert!(
            rows.iter().any(|r| r.action == "policy_applied"),
            "{rows:?}"
        );
        let err = b
            .admin_pull_audit(&a.device_id().to_hex(), 0, 100)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("only an administrator"), "{err}");
        // Bob's log now also says that it was read, and by whom.
        let rows = a.admin_pull_audit(&b_id, 0, 100).await.unwrap();
        let read = rows
            .iter()
            .find(|r| r.action == "audit_read_by_admin")
            .expect("the read is logged on the device that was read");
        assert_eq!(read.actor_employee.as_deref(), Some("QT-0001"));

        // Departments: one in use cannot be removed, an empty one can.
        a.admin_upsert_department(qtonz_identity::documents::DepartmentRecord {
            department_id: "OPS".into(),
            name: "Operations".into(),
            description: String::new(),
        })
        .await
        .unwrap();
        assert!(a.admin_remove_department("DEV").await.is_err());
        a.admin_remove_department("OPS").await.unwrap();
        assert!(a.admin_remove_department("OPS").await.is_err());

        // Deactivating Carol disconnects her device everywhere and keeps it out.
        a.admin_set_employee_status("QT-0003", false).await.unwrap();
        until(
            "Carol's device is disconnected from A and B",
            10,
            || async {
                a.connected_peers().await.len() == 1
                    && !b
                        .connected_peers()
                        .await
                        .iter()
                        .any(|p| p.info.employee_id.as_str() == "QT-0003")
            },
        )
        .await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(
            !a.connected_peers()
                .await
                .iter()
                .any(|p| p.info.employee_id.as_str() == "QT-0003"),
            "a deactivated employee's device must not reconnect"
        );
        assert!(a.open_dm("QT-0003").await.is_err());

        // The diagnostics report is one file with the expected sections and no secrets.
        let path = a.diagnostics_export().await.unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        for key in [
            "app",
            "identity",
            "network",
            "interfaces",
            "discovery",
            "connected_peers",
            "port_self_test",
            "sync",
            "storage",
            "policy",
            "propagation",
            "security_log",
        ] {
            assert!(!report[key].is_null(), "report lacks {key}");
        }
        assert_eq!(report["policy"]["message_edit_window_min"], 5);
        assert!(report["storage"]["database_bytes"].as_u64().unwrap() > 0);
        assert!(!text.contains("lab-passphrase"), "no secrets in the report");
        assert!(std::path::Path::new(&path).starts_with(&a.paths.data_dir));

        for core in [a, b, c] {
            core.shutdown().await;
        }
    }

    async fn presence_seen_by(core: &Arc<AppCore>, want: u8, secs: u64) -> bool {
        for _ in 0..(secs * 10) {
            let peers = core.connected_peers().await;
            if peers.len() == 1 && peers[0].info.presence as u8 == want {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    /// Phase 7 on one host: notification content and its suppression rules, presence
    /// (manual, idle, persisted), typing signals, search, local stars, read receipts.
    #[tokio::test]
    async fn typing_presence_search_stars_and_notifications() {
        let da = tempfile::tempdir().unwrap();
        let dn = tempfile::tempdir().unwrap();
        let (a, n) = enrolled_pair(da.path(), dn.path()).await;
        let conv = a.open_dm("QT-0002").await.unwrap();
        let m1 = a
            .send_message(&conv, "budget meeting at 3", None)
            .await
            .unwrap();
        wait_texts(&n, &conv, &["budget meeting at 3"], 10).await;

        // Notification content, and the three reasons not to show one.
        let note = n.notification_for(&conv).await.expect("a notification");
        assert_eq!(note.title, "Admin");
        assert_eq!(note.body, "budget meeting at 3");
        assert!(
            a.notification_for(&conv).await.is_none(),
            "never for our own message"
        );
        n.set_conversation_muted(&conv, true).await.unwrap();
        assert!(n.notification_for(&conv).await.is_none(), "muted");
        assert!(n.conversations().await[0].row.is_muted);
        n.set_conversation_muted(&conv, false).await.unwrap();
        n.set_presence("dnd").await.unwrap();
        assert!(n.notification_for(&conv).await.is_none(), "do not disturb");

        // Presence reaches the peer at once (not only with the next heartbeat).
        assert!(presence_seen_by(&a, 3, 3).await, "A does not see N as DND");
        n.set_presence("online").await.unwrap();
        assert!(presence_seen_by(&a, 0, 3).await);
        n.set_idle(true).await;
        assert_eq!(n.own_presence().effective, "away");
        assert_eq!(n.own_presence().manual, "online");
        assert!(presence_seen_by(&a, 1, 3).await, "idle shows as away");
        n.set_idle(false).await;
        assert!(presence_seen_by(&a, 0, 3).await);
        // A manual "busy" is not overridden by idleness.
        n.set_presence("busy").await.unwrap();
        n.set_idle(true).await;
        assert_eq!(n.own_presence().effective, "busy");
        assert!(n.set_presence("invisible").await.is_err());

        // Typing signal arrives as an event and is not stored anywhere.
        let mut rx = n.bus().subscribe();
        a.set_typing(&conv, true).await.unwrap();
        let got = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(CoreEvent::Typing {
                    conversation_id,
                    employee_id,
                    typing,
                }) = rx.recv().await
                {
                    return (conversation_id, employee_id, typing);
                }
            }
        })
        .await
        .expect("typing event");
        assert_eq!(got, (conv.clone(), "QT-0001".to_string(), true));
        assert_eq!(a.dump_events(&conv).await.unwrap().len(), 1);

        // Search and stars are local to the device.
        let hits = n.search_messages("budg", None, 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message.message_id.to_string(), m1);
        assert!(n
            .search_messages("payroll", None, 10)
            .await
            .unwrap()
            .is_empty());
        n.star_message(&m1, true).await.unwrap();
        assert_eq!(n.starred_messages().await.len(), 1);
        assert!(a.starred_messages().await.is_empty());
        n.set_conversation_pinned(&conv, true).await.unwrap();
        assert!(n.conversations().await[0].row.is_pinned);
        assert!(!a.conversations().await[0].row.is_pinned);

        // Read receipt: A learns that N has read the message.
        assert_eq!(a.conversations().await[0].read_by_others, 0);
        n.mark_read(&conv).await.unwrap();
        let a2 = a.clone();
        assert!(
            wait_for(
                move || {
                    let a = a2.clone();
                    Box::pin(async move { a.conversations().await[0].read_by_others >= 1 })
                },
                5
            )
            .await,
            "no read receipt"
        );

        // The chosen presence survives a restart.
        let n_paths = n.paths.clone();
        n.shutdown().await;
        drop(n);
        let n = AppCore::start(n_paths).await.unwrap();
        assert_eq!(n.own_presence().manual, "busy");
        a.shutdown().await;
        n.shutdown().await;
    }

    #[tokio::test]
    async fn start_update_and_status() {
        let dir = tempfile::tempdir().unwrap();
        let (core, udp, _) = core_with(dir.path(), "pc-a").await;
        assert!(dir.path().join("identity").join("device.key.enc").exists());
        let status = core.network_status().await;
        assert_eq!(status.ports.discovery, udp);
        assert!(status.discovery_active);
        assert!(status.listener_bound);
        assert_eq!(core.identity_status().await.state, "none");

        let mut cfg = core.config().await;
        cfg.discovery.discovery_port = 80;
        assert!(core.update_config(cfg.clone()).await.is_err());
        cfg.discovery.discovery_port = udp;
        cfg.device_name = "renamed-pc".into();
        let saved = core.update_config(cfg).await.unwrap();
        assert_eq!(saved.device_name, "renamed-pc");
        let pst = core.port_self_test().await;
        assert!(
            pst.checks
                .iter()
                .any(|c| c.label.starts_with("Messaging (loopback)") && c.ok),
            "{pst:?}"
        );
        core.shutdown().await;
    }

    /// Full Phase 5 flow on one host: A creates the organization, N joins through
    /// A (SAS pairing), both connect over TLS, A revokes N and the connection drops.
    #[tokio::test]
    async fn create_org_enroll_connect_revoke() {
        let da = tempfile::tempdir().unwrap();
        let dn = tempfile::tempdir().unwrap();
        let (a, _, ta) = core_with(da.path(), "admin-pc").await;
        let (n, _, _) = core_with(dn.path(), "new-pc").await;

        let created = a
            .org_create(CreateOrgRequest {
                org_name: "Qtonz Test".into(),
                employee_id: "QT-0001".into(),
                display_name: "Admin".into(),
                department_id: "IT".into(),
                department_name: "IT".into(),
                designation: "Administrator".into(),
                export_passphrase: "correct horse battery".into(),
            })
            .await
            .unwrap();
        assert!(std::path::Path::new(&created.export_path).exists());
        let st = a.identity_status().await;
        assert_eq!(st.state, "enrolled");
        assert!(st.is_admin);
        assert!(st.accept_enrollment);
        assert_eq!(st.versions.directory, 1);

        // N joins via A's address.
        n.enroll_start(JoinRequest {
            employee_id: "QT-0002".into(),
            display_name: "Newbie".into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(ta),
            token: None,
        })
        .await
        .unwrap();
        // A sees the pending request with a SAS; N shows the same code.
        let a2 = a.clone();
        assert!(
            wait_for(
                move || {
                    let a = a2.clone();
                    Box::pin(async move { !a.pending_enrollments().await.is_empty() })
                },
                10
            )
            .await,
            "no pending request on A"
        );
        let pending = a.pending_enrollments().await;
        let req = &pending[0];
        let n_status = n.identity_status().await;
        assert_eq!(n_status.state, "pending");
        let n_sas = n_status.pending_sas.clone().expect("N has a SAS");
        assert_eq!(
            req.row.sas_code.as_deref(),
            Some(n_sas.code.as_str()),
            "SAS codes must match on both screens"
        );
        assert_eq!(n_sas.admin_fingerprint, a.device_id().fingerprint());

        // Admin compares the code and approves.
        let summary = a
            .admin_approve(
                &req.row.request_id,
                AuthorizationRequest {
                    employee_id: "".into(),
                    display_name: "".into(),
                    department_id: "DEV".into(),
                    designation: "Engineer".into(),
                    roles: vec![],
                    device_name: "".into(),
                    platform: "".into(),
                    expires_days: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(summary.employee_id, "QT-0002");

        let n2 = n.clone();
        assert!(
            wait_for(
                move || {
                    let n = n2.clone();
                    Box::pin(async move { n.identity_status().await.state == "enrolled" })
                },
                10
            )
            .await,
            "N not enrolled"
        );
        let ns = n.identity_status().await;
        assert_eq!(ns.employee_id.as_deref(), Some("QT-0002"));
        assert_eq!(ns.org_id, a.identity_status().await.org_id);
        assert_eq!(
            ns.versions.directory, 2,
            "N received directory v2 (with itself)"
        );

        // Both sides establish an authenticated connection.
        let (a3, n3) = (a.clone(), n.clone());
        assert!(
            wait_for(
                move || {
                    let (a, n) = (a3.clone(), n3.clone());
                    Box::pin(async move {
                        a.connected_peers().await.len() == 1 && n.connected_peers().await.len() == 1
                    })
                },
                15
            )
            .await,
            "peers did not connect"
        );
        let ap = a.connected_peers().await;
        assert_eq!(ap[0].info.employee_id.as_str(), "QT-0002");
        assert_eq!(a.network_status().await.peers_online, 1);

        // Directory view on A lists both devices; N's device is connected.
        let dv = a.directory_view().await;
        assert_eq!(dv.devices.len(), 2);
        assert!(dv
            .devices
            .iter()
            .any(|d| d.employee_id == "QT-0002" && d.connected));

        // Revoke N: connection drops on both sides within 2 s, N's trust is revoked.
        let n_id = n.device_id().to_hex();
        a.admin_revoke_device(&n_id, "laptop lost").await.unwrap();
        let (a4, n4) = (a.clone(), n.clone());
        assert!(
            wait_for(
                move || {
                    let (a, n) = (a4.clone(), n4.clone());
                    Box::pin(async move {
                        a.connected_peers().await.is_empty() && n.connected_peers().await.is_empty()
                    })
                },
                2
            )
            .await,
            "revoked device still connected"
        );
        let dv = a.directory_view().await;
        let nd = dv
            .devices
            .iter()
            .find(|d| d.employee_id == "QT-0002")
            .unwrap();
        assert_eq!(nd.status, "revoked");
        // N cannot reconnect: wait a few seconds and confirm.
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(a.connected_peers().await.is_empty());
        // Audit on A records the sequence.
        let audit = a.audit_recent(None, 50).await;
        for action in [
            "org_created",
            "enroll_request",
            "enroll_approved",
            "device_revoked",
        ] {
            assert!(
                audit.iter().any(|r| r.action == action),
                "missing audit action {action}: {audit:?}"
            );
        }
        a.shutdown().await;
        n.shutdown().await;
    }
}
