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
    /// Downloads in progress, by (file, the message it was accepted through).
    pub(crate) transfers:
        StdMutex<HashMap<(qtonz_proto::ContentHash, qtonz_proto::EventId), crate::files::Transfer>>,
    pub(crate) download_slots: Arc<tokio::sync::Semaphore>,
    /// Tests slow a transfer down with this (milliseconds per chunk), to pause,
    /// cancel or interrupt it part-way.
    #[cfg(test)]
    pub(crate) test_chunk_delay_ms: std::sync::atomic::AtomicU64,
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
    /// The administrator session that opens the network settings (in memory only).
    pub(crate) lock: crate::lock::SettingsLock,
    /// One employee-ID allocation at a time on this device (`docs/09` §2.4).
    pub(crate) registration: tokio::sync::Mutex<()>,
    started: Instant,
}

impl AppCore {
    /// Load config, open the database, load/create keys, start services.
    /// Must be called inside a tokio runtime.
    pub async fn start(paths: AppPaths) -> anyhow::Result<Arc<Self>> {
        Self::start_with(paths, crate::startup::StartupOptions::default()).await
    }

    /// Start, reporting each step to `opts.progress` and giving other computers at
    /// most the time `opts` allows (see [`crate::startup`]). If a step fails, it is
    /// reported as failed with the reason, and the error is returned.
    pub async fn start_with(
        paths: AppPaths,
        opts: crate::startup::StartupOptions,
    ) -> anyhow::Result<Arc<Self>> {
        let reporter = crate::startup::Reporter::new(opts.progress.clone());
        match Self::start_steps(paths, &opts, &reporter).await {
            Ok(core) => Ok(core),
            Err(e) => {
                reporter.fail(format!("{e:#}"));
                Err(e)
            }
        }
    }

    async fn start_steps(
        paths: AppPaths,
        opts: &crate::startup::StartupOptions,
        r: &crate::startup::Reporter,
    ) -> anyhow::Result<Arc<Self>> {
        use crate::startup::StartupStep as Step;
        r.begin(Step::Config);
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
        r.done(
            Step::Config,
            format!(
                "Settings read; device {}{}",
                key.device_id().short(),
                if created {
                    " (new identity created)"
                } else {
                    ""
                }
            ),
        );
        r.begin(Step::Database);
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
        r.done(
            Step::Database,
            format!(
                "Opened, schema version {}",
                store.user_version().unwrap_or_default()
            ),
        );
        r.begin(Step::Networking);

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
        // Nothing is downloading across a restart: what was on its way shows as
        // interrupted, and its partial file stays for a resume.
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
            #[cfg(test)]
            test_chunk_delay_ms: std::sync::atomic::AtomicU64::new(0),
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
            lock: Default::default(),
            registration: tokio::sync::Mutex::new(()),
            started: Instant::now(),
        });

        r.done(
            Step::Networking,
            "TLS 1.3 identity, connection manager and sync engine ready",
        );
        let online = core.startup_interfaces(r).await;
        r.begin(Step::TrustedPeers);
        core.load_trust_from_store().await;
        core.load_presence().await;
        core.load_address_cache().await;
        core.startup_trusted(r).await;
        r.begin(Step::Discovery);
        core.spawn_iface_forwarder();
        core.spawn_discovery_consumer();
        core.spawn_peer_consumer();
        core.spawn_learned_consumer(learned_rx);
        core.spawn_restricted_consumer(restricted_rx);
        core.spawn_queue_ticker();
        core.spawn_lock_watch();
        core.note_version_started().await;
        // Files of messages that were deleted while this device could not remove them.
        core.purge_deleted_files().await;
        core.spawn_group_relay(relay_rx);
        core.spawn_auto_download(auto_rx);
        core.start_file_server(config.discovery.file_port).await;
        core.spawn_auto_backup();
        core.spawn_broadcast_auto_clear();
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
        core.startup_discovery(
            r,
            config.discovery.auto_discovery || config.discovery.manual_discovery,
        )
        .await;
        // A request typed into the join form is not resumed: the user enters it
        // again, so that the name or the administrator's address can be corrected.
        if local_row.enrollment_state == "pending" {
            let _ = core
                .store
                .run(move |c| identity_repo::set_enrollment_state(c, "none", now))
                .await;
        }
        // A sign-up is: the person gave their name once and is not asked again. The
        // request keeps being sent until the administrator's computer answers.
        core.resume_signup().await;

        // Taken before the log line: a value awaited inside it would keep the start
        // from running on a background task.
        let identity_state = core.identity_state().await;
        info!(
            version = crate::APP_VERSION,
            data_dir = %core.paths.data_dir.display(),
            device = %core.key.device_id().short(),
            state = %identity_state,
            admin = has_org_key,
            "AppCore started"
        );
        // Connections and queued messages: a short look, never a long wait.
        core.startup_wait(r, opts, online).await;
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
            // The name in force (an employee may have changed theirs since the
            // authorization was issued); department and designation as authorized.
            display_name: cert.as_ref().map(|_| l.display_name.clone()),
            department_id: cert.as_ref().map(|c| c.department_id.clone()),
            designation: cert.as_ref().map(|c| c.designation.clone()),
            device_id: self.key.device_id().to_hex(),
            fingerprint: self.key.device_id().fingerprint(),
            key_protection: self.key_protection,
            accept_enrollment: self.trust.accepts_enrollment(),
            auto_register: self.has_org_key() && self.config.read().await.admin.auto_register,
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
                c.execute_batch("DELETE FROM trusted_peers; DELETE FROM devices; DELETE FROM users; DELETE FROM departments; DELETE FROM policy_documents; DELETE FROM revocations; DELETE FROM policy_acks; DELETE FROM enrollment_requests; DELETE FROM employee_registrations; DELETE FROM name_changes; DELETE FROM name_change_history;")?;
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

    pub(crate) fn uptime_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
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
        // Everyone connected right now was last seen now, as far as this device can
        // tell after it stops.
        for c in self.peers.connected().await {
            self.note_seen(c.device_id(), None).await;
        }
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
                        // After the directory: a name change is accepted only from
                        // a device the receiver already knows.
                        core.push_names_to(info.device_id).await;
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
                        core.note_connected(id, info.presence).await;
                        core.bus
                            .emit(CoreEvent::PeersChanged(core.connected_peers().await));
                        core.bus
                            .emit(CoreEvent::DevicesChanged(core.devices().await));
                        let status = core.network_status().await;
                        core.bus.emit(CoreEvent::NetworkStatus(status));
                    }
                    PeerEvent::RateLimited { device_id, reason } => {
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
                    PeerEvent::Disconnected { device_id, .. } => {
                        // The connection was alive until now: that is its last seen.
                        core.note_seen(device_id, None).await;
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
                        FrameType::NameChanges => {
                            if let Ok(n) =
                                frame.decode_payload::<qtonz_proto::policy::NameChanges>()
                            {
                                core.on_name_changes(device_id, n).await;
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
                        let before = core
                            .peer_presence
                            .lock()
                            .unwrap()
                            .insert(device_id, presence);
                        // Heartbeats repeat the same presence; only a change is stored.
                        if before != Some(presence) {
                            core.note_seen(device_id, Some(presence)).await;
                        }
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
        // Approval by hand, as most tests exercise it. The sign-up tests switch
        // automatic registration on for their administrator.
        cfg.admin.auto_register = false;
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
            display_name: "Admin".into(),
            department_id: "IT".into(),
            department_name: "IT".into(),
            designation: "Administrator".into(),
            export_passphrase: "correct horse battery".into(),
        })
        .await
        .unwrap();
        n.enroll_start(JoinRequest {
            display_name: "Newbie".into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(ta),
            token: None,
            designation: None,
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

    /* ------------------------------------------------------ sign-up (round G) */

    /// An administrator device with an organization and automatic registration on.
    async fn auto_admin(dir: &std::path::Path) -> (Arc<AppCore>, u16) {
        let (a, _, ta) = core_with(dir, "admin-pc").await;
        a.org_create(CreateOrgRequest {
            org_name: "Qtonz Test".into(),
            display_name: "Admin".into(),
            department_id: "IT".into(),
            department_name: "IT".into(),
            designation: "Administrator".into(),
            export_passphrase: "correct horse battery".into(),
        })
        .await
        .unwrap();
        a.admin_set_auto_register(true).await.unwrap();
        assert!(a.identity_status().await.auto_register);
        (a, ta)
    }

    fn sign_up(name: &str, designation: &str, port: u16) -> crate::signup::SignupRequest {
        crate::signup::SignupRequest {
            display_name: name.into(),
            designation: designation.into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(port),
            token: None,
        }
    }

    #[tokio::test]
    async fn a_sign_up_is_registered_without_an_administrator_and_can_write_at_once() {
        let (da, dn) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, ta) = auto_admin(da.path()).await;
        let (n, _, _) = core_with(dn.path(), "new-pc").await;

        // What cannot be a name or a designation is refused before anything is sent.
        assert!(n
            .signup_start(sign_up("A", "QA Engineer", ta))
            .await
            .is_err());
        assert!(n.signup_start(sign_up("Asha Patel", "", ta)).await.is_err());
        assert_eq!(n.identity_status().await.state, "none");
        assert!(n.signup_profile().await.is_none());

        n.signup_start(sign_up("  Asha   Patel ", " QA  Engineer ", ta))
            .await
            .unwrap();
        until("Asha is registered", 20, || async {
            n.identity_status().await.state == "enrolled"
        })
        .await;
        let st = n.identity_status().await;
        assert_eq!(st.employee_id.as_deref(), Some("QPL002"));
        assert_eq!(st.display_name.as_deref(), Some("Asha Patel"));
        assert_eq!(st.designation.as_deref(), Some("QA Engineer"));
        assert_eq!(
            st.department_id.as_deref(),
            Some(crate::signup::DEFAULT_DEPARTMENT)
        );
        assert!(!st.is_admin);
        // Nothing is left waiting, on either side.
        assert!(n.signup_profile().await.is_none());
        assert!(a.pending_enrollments().await.is_empty());
        // The administrator's log says who decided.
        let log = a.audit_recent(None, 50).await;
        assert!(
            log.iter()
                .any(|r| r.action == "enroll_approved" && r.detail.as_deref() == Some("automatic")),
            "{log:?}"
        );

        // She writes to a colleague straight away.
        until("both are connected", 20, || async {
            a.connected_peers().await.len() == 1 && n.connected_peers().await.len() == 1
        })
        .await;
        let conv = n.open_dm("QPL001").await.unwrap();
        n.send_message(&conv, "hello, I am new here", None)
            .await
            .unwrap();
        wait_texts(&a, &conv, &["hello, I am new here"], 15).await;

        // A second person is the next number; nobody is asked.
        let dm = tempfile::tempdir().unwrap();
        let (m, _, _) = core_with(dm.path(), "other-pc").await;
        m.signup_start(sign_up("Ravi Shah", "Designer", ta))
            .await
            .unwrap();
        until("Ravi is registered", 20, || async {
            m.identity_status().await.state == "enrolled"
        })
        .await;
        assert_eq!(
            m.identity_status().await.employee_id.as_deref(),
            Some("QPL003")
        );
        a.shutdown().await;
        n.shutdown().await;
        m.shutdown().await;
    }

    #[tokio::test]
    async fn a_sign_up_waits_for_the_administrators_computer_across_restarts() {
        let (da, dn) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, ta) = auto_admin(da.path()).await;
        let a_paths = a.paths.clone();
        // The administrator's computer is switched off.
        a.shutdown().await;
        drop(a);

        let (n, _, _) = core_with(dn.path(), "new-pc").await;
        n.signup_start(sign_up("Asha Patel", "QA Engineer", ta))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let st = n.identity_status().await;
        assert_eq!(st.state, "pending");
        assert!(
            st.employee_id.is_none(),
            "nobody is registered without an answer"
        );

        // The new computer is restarted: the person is not asked again.
        let n_paths = n.paths.clone();
        n.shutdown().await;
        drop(n);
        let n = AppCore::start(n_paths).await.unwrap();
        assert_eq!(n.identity_status().await.state, "pending");
        assert_eq!(
            n.signup_profile().await.map(|p| p.display_name),
            Some("Asha Patel".into())
        );

        // The administrator's computer comes back; the waiting request goes through.
        let a = AppCore::start(a_paths).await.unwrap();
        until(
            "Asha is registered once the administrator is back",
            40,
            || async { n.identity_status().await.state == "enrolled" },
        )
        .await;
        assert_eq!(
            n.identity_status().await.employee_id.as_deref(),
            Some("QPL002")
        );
        a.shutdown().await;
        n.shutdown().await;
    }

    #[tokio::test]
    async fn a_name_that_is_already_registered_is_left_for_an_administrator() {
        let (da, dn) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, ta) = auto_admin(da.path()).await;
        let (n, _, _) = core_with(dn.path(), "new-pc").await;
        // Somebody signs up under the administrator's own name.
        n.signup_start(sign_up("admin", "Tester", ta))
            .await
            .unwrap();
        until("the request waits under Administration", 15, || async {
            a.pending_enrollments().await.len() == 1
        })
        .await;
        let pending = a.pending_enrollments().await;
        assert!(
            pending[0].held_reason.contains("already registered"),
            "{}",
            pending[0].held_reason
        );
        assert_eq!(pending[0].requested_designation, "Tester");
        assert_eq!(n.identity_status().await.state, "pending");
        assert_eq!(a.users().await.len(), 1, "nobody was registered");

        // The administrator rejects it: the person sees why and is asked again.
        a.admin_reject(&pending[0].row.request_id, "use your own name")
            .await
            .unwrap();
        until("the sign-up ended", 15, || async {
            n.identity_status().await.state == "none"
        })
        .await;
        let st = n.identity_status().await;
        assert!(
            st.pending_message
                .as_deref()
                .is_some_and(|m| m.contains("use your own name")),
            "{:?}",
            st.pending_message
        );
        assert!(n.signup_profile().await.is_none());

        // With automatic registration off, every request waits, as before.
        a.admin_set_auto_register(false).await.unwrap();
        n.signup_start(sign_up("Meera Joshi", "Accountant", ta))
            .await
            .unwrap();
        until("the request waits", 15, || async {
            a.pending_enrollments().await.len() == 1
        })
        .await;
        assert_eq!(a.pending_enrollments().await[0].held_reason, "");
        assert_eq!(n.identity_status().await.state, "pending");
        a.shutdown().await;
        n.shutdown().await;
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

    /// Module F2: the settings lock on an administrator device and on an employee's
    /// device, with the password hash arriving through the signed policy.
    #[tokio::test]
    async fn settings_lock_opens_only_with_the_administrator_password() {
        let (da, dn) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // Not enrolled: nothing is locked (decision D4).
        let (fresh, _, _) = core_with(tempfile::tempdir().unwrap().path(), "fresh-pc").await;
        assert!(!fresh.settings_lock_status().await.required);
        assert!(fresh.require_settings_session().await.is_ok());
        fresh.shutdown().await;

        let (a, n) = enrolled_pair(da.path(), dn.path()).await;
        // Enrolled, no password yet: locked everywhere, and there is nothing to enter.
        for core in [&a, &n] {
            let s = core.settings_lock_status().await;
            assert!(s.required && !s.password_set && !s.unlocked);
            assert!(core.require_settings_session().await.is_err());
            assert!(core.settings_unlock("anything at all").await.is_err());
        }
        assert_eq!(n.settings_lock_status().await.failed_attempts, 0);

        // Only an administrator device can set it, and not a weak one.
        assert!(n
            .admin_set_settings_password("long enough 123")
            .await
            .is_err());
        assert!(a.admin_set_settings_password("short").await.is_err());
        a.admin_set_settings_password("long enough 123")
            .await
            .unwrap();
        let stored = a.current_policy().await.settings_password_hash.unwrap();
        assert!(stored.starts_with("$argon2id$") && !stored.contains("long enough"));

        // The employee's device receives the hash with the policy.
        let n2 = n.clone();
        assert!(
            wait_for(
                move || {
                    let n = n2.clone();
                    Box::pin(async move { n.settings_lock_status().await.password_set })
                },
                10
            )
            .await,
            "the policy did not reach the employee's device"
        );

        // Wrong passwords are counted and audited; the lock stays shut.
        assert!(n.settings_unlock("long enough 124").await.is_err());
        assert!(n.settings_unlock("").await.is_err());
        let s = n.settings_lock_status().await;
        assert_eq!(
            (s.failed_attempts, s.unlocked, s.retry_after_secs),
            (2, false, 0)
        );
        assert!(!n.settings_open());

        // The right one opens a session and clears the count.
        let s = n.settings_unlock("long enough 123").await.unwrap();
        assert!(s.unlocked && s.failed_attempts == 0);
        assert!(s.seconds_left > 4 * 60 && s.seconds_left <= 5 * 60);
        assert!(n.require_settings_session().await.is_ok());
        assert!(n.settings_open());
        let log = n.audit_recent(Some("security".into()), 50).await;
        assert!(log.iter().any(|r| r.action == "settings_unlocked"));
        assert_eq!(
            log.iter()
                .filter(|r| r.action == "settings_unlock_failed")
                .count(),
            2
        );
        assert!(log
            .iter()
            .all(|r| !r.detail.clone().unwrap_or_default().contains("long enough")));

        // Lock now.
        assert!(!n.settings_lock_now().await.unlocked);
        assert!(n.require_settings_session().await.is_err());

        // After five wrong passwords a waiting time applies, even to the right one.
        for _ in 0..5 {
            assert!(n.settings_unlock("wrong wrong wrong").await.is_err());
        }
        let s = n.settings_lock_status().await;
        assert_eq!(s.failed_attempts, 5);
        assert!(s.retry_after_secs > 0 && s.retry_after_secs <= 30);
        let e = n.settings_unlock("long enough 123").await.unwrap_err();
        assert!(e.contains("Too many"), "{e}");
        assert!(!n.settings_open());

        // A session ends when the administrator replaces the password, and the
        // waiting time of the old one does not outlive it on the administrator's own
        // device. Publishing an ordinary policy keeps the password.
        a.settings_unlock("long enough 123").await.unwrap();
        let mut edited = a.current_policy().await;
        edited.settings_password_hash = None;
        edited.settings_lock_minutes = 500;
        edited.auto_download_mb = 3;
        a.admin_publish_policy(edited).await.unwrap();
        let p = a.current_policy().await;
        assert_eq!(p.settings_password_hash.as_deref(), Some(stored.as_str()));
        assert_eq!(p.settings_lock_minutes, 60, "brought inside its bounds");
        assert!(
            a.settings_open(),
            "an ordinary policy change keeps the session"
        );
        a.admin_set_settings_password("another one 4567")
            .await
            .unwrap();
        assert!(!a.settings_open());
        assert!(a.settings_unlock("long enough 123").await.is_err());
        assert!(a.settings_unlock("another one 4567").await.is_ok());
        a.shutdown().await;
        n.shutdown().await;
    }

    /// Module F5: employee IDs are allocated by one device, in order, and a second
    /// allocation of the same ID is refused by every device that saw the first.
    #[tokio::test]
    async fn employee_ids_come_from_the_registration_authority() {
        use qtonz_identity::documents::{EmployeeRecord, SignedDocument};
        use qtonz_proto::policy::PolicyKind;
        let (da, dn, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, n) = enrolled_pair(da.path(), dn.path()).await;
        // The creator is QPL001, the first to join QPL002; nobody typed either.
        let view = a.directory_view().await;
        assert_eq!(
            a.identity_status().await.employee_id.as_deref(),
            Some("QPL001")
        );
        assert_eq!(
            n.identity_status().await.employee_id.as_deref(),
            Some("QPL002")
        );
        assert!(view.is_registration_authority);
        assert_eq!(view.next_employee_id, "QPL003");
        assert_eq!(view.registrations.len(), 2);
        assert_eq!(view.registrations[1].registered_by, a.device_id().to_hex());
        let log = a.audit_recent(Some("admin".into()), 50).await;
        assert!(log
            .iter()
            .any(|r| r.action == "employee_registered" && r.subject.as_deref() == Some("QPL002")));

        // A typed ID is never accepted for somebody new.
        let typed = EmployeeRecord {
            employee_id: "QPL050".into(),
            display_name: "Typed".into(),
            department_id: "IT".into(),
            designation: "".into(),
            email: "".into(),
            is_admin: false,
            status: "active".into(),
            name_revision: 0,
        };
        assert!(a.admin_upsert_employee(typed.clone()).await.is_err());
        assert!(a.admin_create_preauth(typed, 1).await.is_err());

        // A second administrator device is not the authority: it cannot register a
        // new employee, and says so without allocating anything.
        let key = a
            .org_export_key("correct horse battery", None)
            .await
            .unwrap();
        n.org_import_key(crate::api::identity::ImportOrgKeyRequest {
            path: key,
            passphrase: "correct horse battery".into(),
            employee_id: None,
            display_name: None,
            department_id: None,
            designation: None,
        })
        .await
        .unwrap();
        assert!(!n.directory_view().await.is_registration_authority);
        let tn = n.config().await.discovery.messaging_port;
        let (c, _, _) = core_with(dc.path(), "third-pc").await;
        c.enroll_start(JoinRequest {
            display_name: "Somebody Else".into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(tn),
            token: None,
            designation: None,
        })
        .await
        .unwrap();
        let n2 = n.clone();
        assert!(
            wait_for(
                move || {
                    let n = n2.clone();
                    Box::pin(async move { !n.pending_enrollments().await.is_empty() })
                },
                10
            )
            .await
        );
        let pending = n.pending_enrollments().await;
        assert_eq!(pending[0].row.requested_employee, None);
        let approve = |employee: &str| AuthorizationRequest {
            employee_id: employee.into(),
            display_name: "".into(),
            department_id: "".into(),
            designation: "".into(),
            roles: vec![],
            device_name: "".into(),
            platform: "".into(),
            expires_days: None,
        };
        let e = n
            .admin_approve(&pending[0].row.request_id, approve(""))
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("registration authority"), "{e}");
        assert_eq!(
            n.pending_enrollments().await.len(),
            1,
            "the request still waits"
        );
        assert_eq!(n.directory_view().await.next_employee_id, "QPL003");
        assert!(n
            .admin_approve(&pending[0].row.request_id, approve("QPL404"))
            .await
            .is_err());
        // It can approve a further device of an existing employee: the ID and the
        // name are the ones the directory has, not what the new device asked for.
        let s = n
            .admin_approve(&pending[0].row.request_id, approve("QPL002"))
            .await
            .unwrap();
        assert_eq!(
            (s.employee_id.as_str(), s.display_name.as_str()),
            ("QPL002", "Newbie")
        );
        let c2 = c.clone();
        assert!(
            wait_for(
                move || {
                    let c = c2.clone();
                    Box::pin(async move { c.identity_status().await.state == "enrolled" })
                },
                10
            )
            .await
        );
        assert_eq!(
            c.identity_status().await.employee_id.as_deref(),
            Some("QPL002")
        );
        assert_eq!(n.directory_view().await.registrations.len(), 2);

        // The authority moves to the second device; from then on only it allocates.
        n.admin_take_registration_authority().await.unwrap();
        let a2 = a.clone();
        assert!(
            wait_for(
                move || {
                    let a = a2.clone();
                    Box::pin(async move { !a.directory_view().await.is_registration_authority })
                },
                10
            )
            .await,
            "the first device did not learn that it is no longer the authority"
        );
        let dora = EmployeeRecord {
            employee_id: "".into(),
            display_name: "Dora".into(),
            department_id: "DEV".into(),
            designation: "".into(),
            email: "".into(),
            is_admin: false,
            status: "active".into(),
            name_revision: 0,
        };
        assert!(a.admin_create_preauth(dora.clone(), 1).await.is_err());
        let token = n.admin_create_preauth(dora, 1).await.unwrap();
        assert_eq!(token.employee_id, "QPL003");
        assert_eq!(n.directory_view().await.next_employee_id, "QPL004");

        // Somebody signs a directory in which QPL003 is a different registration
        // (as two devices allocating on their own would). Every device that saw the
        // first one refuses it and records why.
        let a3 = a.clone();
        assert!(
            wait_for(
                move || {
                    let a = a3.clone();
                    Box::pin(async move { a.directory_view().await.registrations.len() == 3 })
                },
                10
            )
            .await
        );
        let before = a.directory_view().await.versions.directory;
        let mut forged = n.current_directory().await;
        forged.registrations[2].registration_id = "00112233445566778899aabbccddeeff".into();
        let doc = SignedDocument::sign(
            &n.load_org_key().unwrap(),
            PolicyKind::DirectorySnapshot,
            before + 1,
            n.device_id(),
            crate::now_ms(),
            &forged,
        )
        .unwrap();
        let e = a
            .apply_document(&doc.encode().unwrap(), None)
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("duplicate allocation"), "{e}");
        assert_eq!(a.directory_view().await.versions.directory, before);
        let log = a.audit_recent(Some("security".into()), 50).await;
        let entry = log
            .iter()
            .find(|r| r.action == "registration_conflict")
            .expect("the refusal is in the security log");
        assert_eq!(entry.severity, "critical");
        assert!(entry.detail.clone().unwrap().contains("QPL003"));
        a.shutdown().await;
        n.shutdown().await;
        c.shutdown().await;
    }

    /// Module F7: an employee changes their own display name. It reaches every
    /// device, is written into the directory by the registration authority, is
    /// recorded, and cannot be used to change anything or anyone else.
    #[tokio::test]
    async fn an_employee_changes_their_own_display_name() {
        use qtonz_identity::name_change::NameChange;
        let (da, dn, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, n) = enrolled_pair(da.path(), dn.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        let name_of = |core: Arc<AppCore>, id: &'static str| async move {
            core.directory_view()
                .await
                .employees
                .into_iter()
                .find(|e| e.employee_id == id)
                .map(|e| e.display_name)
                .unwrap_or_default()
        };
        let conv = a.open_dm("QPL002").await.unwrap();
        a.send_message(&conv, "hello", None).await.unwrap();
        wait_texts(&n, &conv, &["hello"], 10).await;
        assert_eq!(a.conversations().await[0].display_title, "Newbie");

        // Refused before anything is signed: too short, a control character, a name
        // somebody else has (whatever its case or spacing), the name one already has.
        for bad in ["N", "Ni\tna", "admin", " CAROL ", "Newbie"] {
            assert!(n.change_display_name(bad).await.is_err(), "{bad:?}");
        }
        assert!(n.name_change_history(10).await.is_empty());

        let before = a.directory_view().await.versions.directory;
        n.change_display_name("  Nina   Patel ").await.unwrap();
        // At once on the device that made it, including what it announces of itself.
        assert_eq!(
            n.identity_status().await.display_name.as_deref(),
            Some("Nina Patel")
        );
        // On the others as soon as they receive it; old messages show the new name.
        until(
            "the administrator and Carol see the new name",
            10,
            || async {
                name_of(a.clone(), "QPL002").await == "Nina Patel"
                    && name_of(c.clone(), "QPL002").await == "Nina Patel"
            },
        )
        .await;
        assert_eq!(a.conversations().await[0].display_title, "Nina Patel");
        let active = a.employees_active().await;
        assert!(active.iter().any(|e| e.display_name == "Nina Patel"));
        assert!(!active.iter().any(|e| e.display_name == "Newbie"));
        // The registration authority wrote it into a signed directory.
        until("the directory carries the name", 10, || async {
            let raw = a.raw_directory().await;
            let e = raw
                .employees
                .iter()
                .find(|e| e.employee_id == "QPL002")
                .unwrap();
            e.display_name == "Nina Patel" && e.name_revision == 1
        })
        .await;
        assert!(a.directory_view().await.versions.directory > before);
        // Nothing else about the employee moved.
        let e = a
            .directory_view()
            .await
            .employees
            .into_iter()
            .find(|e| e.employee_id == "QPL002")
            .unwrap();
        assert_eq!(
            (e.department_id.as_str(), e.designation.as_str(), e.is_admin),
            ("DEV", "Engineer", false)
        );
        assert_eq!(
            n.identity_status().await.employee_id.as_deref(),
            Some("QPL002")
        );

        // Recorded on every device, with the device it was made on.
        for core in [&a, &n, &c] {
            let h = core.name_change_history(10).await;
            assert_eq!(h.len(), 1);
            assert_eq!(
                (
                    h[0].employee_id.as_str(),
                    h[0].old_name.as_str(),
                    h[0].new_name.as_str(),
                    h[0].revision
                ),
                ("QPL002", "Newbie", "Nina Patel", 1)
            );
            assert_eq!(h[0].device_id, n.device_id().to_hex());
            let log = core.audit_recent(Some("directory".into()), 20).await;
            assert!(log.iter().any(|r| r.action == "display_name_changed"));
        }

        // Not again within ten minutes; and nobody else may take the name now.
        let e = n
            .change_display_name("Nina P")
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("minute"), "{e}");
        assert!(c.change_display_name("nina patel").await.is_err());

        // Carol's device signs a change for Nina. Signed correctly, by a device of
        // the organization, and refused everywhere: it is not a device of Nina's.
        let org = a.trust.local().org_id;
        let forged =
            NameChange::sign(&c.key, org, "QPL002", "Carol Was Here", 2, crate::now_ms()).unwrap();
        for core in [&a, &n] {
            let e = core
                .accept_name_change(forged.clone(), Some(c.device_id()))
                .await
                .unwrap_err()
                .to_string();
            assert!(e.contains("not of QPL002"), "{e}");
        }
        // The same over the wire: refused, logged, name unchanged.
        a.on_name_changes(
            c.device_id(),
            qtonz_proto::policy::NameChanges {
                records: vec![serde_bytes::ByteBuf::from(forged.encode().unwrap())],
            },
        )
        .await;
        assert_eq!(name_of(a.clone(), "QPL002").await, "Nina Patel");
        assert!(a
            .audit_recent(Some("security".into()), 20)
            .await
            .iter()
            .any(|r| r.action == "name_change_refused"));
        // A record altered after signing does not verify.
        let mut altered =
            NameChange::sign(&n.key, org, "QPL002", "Nina Q", 2, crate::now_ms()).unwrap();
        altered.display_name = "Administrator".into();
        assert!(a
            .accept_name_change(altered, Some(n.device_id()))
            .await
            .is_err());

        // An old record arriving again changes nothing.
        let old = NameChange::sign(&n.key, org, "QPL002", "Newbie Again", 1, 5).unwrap();
        assert!(!a
            .accept_name_change(old, Some(n.device_id()))
            .await
            .unwrap());
        assert_eq!(name_of(a.clone(), "QPL002").await, "Nina Patel");

        // A name set by an administrator stands against the one the employee chose.
        let mut rec = a
            .directory_view()
            .await
            .employees
            .into_iter()
            .find(|e| e.employee_id == "QPL002")
            .unwrap();
        rec.display_name = "Nina P. (Accounts)".into();
        a.admin_upsert_employee(rec).await.unwrap();
        until(
            "Nina's device shows the administrator's choice",
            10,
            || async {
                n.identity_status().await.display_name.as_deref() == Some("Nina P. (Accounts)")
                    && name_of(c.clone(), "QPL002").await == "Nina P. (Accounts)"
            },
        )
        .await;
        a.shutdown().await;
        n.shutdown().await;
        c.shutdown().await;
    }

    /// Module F4: every text of an edited message is kept, with the same revision
    /// numbers on both devices; a broadcast can be edited by its sender; deleting a
    /// message removes its history.
    #[tokio::test]
    async fn edits_keep_a_history_on_every_device() {
        let (da, dn) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, n) = enrolled_pair(da.path(), dn.path()).await;
        let conv = a.open_dm("QPL002").await.unwrap();
        let m = a.send_message(&conv, "first", None).await.unwrap();
        wait_texts(&n, &conv, &["first"], 10).await;
        assert!(a.message_history(&m).await.unwrap().is_empty());
        assert!(
            a.edit_message(&conv, &m, "first").await.is_err(),
            "unchanged"
        );

        a.edit_message(&conv, &m, "second").await.unwrap();
        a.edit_message(&conv, &m, "third").await.unwrap();
        wait_texts(&n, &conv, &["third"], 10).await;
        for core in [&a, &n] {
            let h = core.message_history(&m).await.unwrap();
            let seen: Vec<(u32, &str, bool, bool)> = h
                .iter()
                .map(|r| (r.revision, r.text.as_str(), r.original, r.current))
                .collect();
            assert_eq!(
                seen,
                vec![
                    (0, "first", true, false),
                    (1, "second", false, false),
                    (2, "third", false, true)
                ]
            );
            assert!(core.messages(&conv, None, 10).await.unwrap()[0]
                .edited_ms
                .is_some());
        }
        // Only the author edits; the history is not changed by a refused attempt.
        assert!(n.edit_message(&conv, &m, "hijack").await.is_err());
        assert_eq!(n.message_history(&m).await.unwrap().len(), 3);

        // Deleted for everyone: the earlier texts go too, on both devices.
        a.delete_message(&conv, &m).await.unwrap();
        wait_texts(&n, &conv, &["<deleted>"], 10).await;
        assert!(a.message_history(&m).await.unwrap().is_empty());
        assert!(n.message_history(&m).await.unwrap().is_empty());

        // A broadcast: its sender can correct the text, a recipient cannot.
        let b = a.broadcast_everyone("Office closes at 5").await.unwrap();
        let n2 = n.clone();
        assert!(
            wait_for(
                move || {
                    let n = n2.clone();
                    Box::pin(async move { !n.broadcasts().await.is_empty() })
                },
                10
            )
            .await
        );
        assert!(n.edit_message(&b, &b, "Office closes at 9").await.is_err());
        a.edit_message(&b, &b, "Office closes at 6").await.unwrap();
        let n3 = n.clone();
        assert!(
            wait_for(
                move || {
                    let n = n3.clone();
                    Box::pin(async move {
                        let l = n.broadcasts().await;
                        l[0].row.text.as_deref() == Some("Office closes at 6")
                            && l[0].row.edited_ms.is_some()
                    })
                },
                10
            )
            .await,
            "the edited broadcast did not arrive"
        );
        let h = n.message_history(&b).await.unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(
            (h[0].text.as_str(), h[0].original),
            ("Office closes at 5", true)
        );
        a.shutdown().await;
        n.shutdown().await;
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
        let conv = a.open_dm("QPL002").await.unwrap();
        assert!(a.open_dm("QPL001").await.is_err(), "no DM with yourself");
        assert!(a.open_dm("QPL999").await.is_err(), "unknown employee");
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
            display_name: display.into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(ta),
            token: None,
            designation: None,
        })
        .await
        .unwrap();
        let mut request_id = None;
        for _ in 0..100 {
            if let Some(p) = a
                .pending_enrollments()
                .await
                .into_iter()
                // The request names nobody: it is found by the name asked for.
                .find(|p| p.row.requested_name.as_deref() == Some(display))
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
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("B knows Carol from the directory", 15, || async {
            b.users().await.iter().any(|u| u.employee_id == "QPL003")
        })
        .await;

        let gid = a
            .create_group(CreateGroupRequest {
                name: "Design".into(),
                description: "Screens and flows".into(),
                members: vec!["QPL002".into(), "QPL003".into()],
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
                members: vec!["QPL999".into()],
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
        assert_eq!(info.created_by, "QPL001");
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
        assert!(c.group_add_member(&gid, "QPL002").await.is_err());
        assert!(b
            .group_update(&gid, Some("Mine".into()), None, None)
            .await
            .is_err());
        a.group_set_admin(&gid, "QPL002", true).await.unwrap();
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
            &["QPL003".into(), "QPL777".into()],
        )
        .await
        .unwrap();
        wait_texts(&c, &gid, &["hello team", "@Carol please review"], 10).await;
        let note = c.notification_for(&gid).await.expect("mention notifies");
        assert_eq!(note.title, "Admin mentioned you in Design Team");
        assert_eq!(note.source, "group");
        assert!(
            b.notification_for(&gid).await.is_none(),
            "B is muted and not mentioned"
        );
        let last = c.messages(&gid, None, 10).await.unwrap().pop().unwrap();
        assert_eq!(last.mentions, vec!["QPL003".to_string()]);
        // Without a mention the title names the group and the body names the sender:
        // neither can be mistaken for a direct message.
        b.set_conversation_muted(&gid, false).await.unwrap();
        let note = b.notification_for(&gid).await.expect("group message");
        assert_eq!(note.source, "group");
        assert_eq!(note.title, "New message in Design Team");
        assert_eq!(note.body, "Admin: @Carol please review");
        b.set_conversation_muted(&gid, true).await.unwrap();
        let listed = c.conversations().await;
        let row = listed
            .iter()
            .find(|v| v.row.conversation_id.to_string() == gid)
            .unwrap();
        assert_eq!((row.source.as_str(), &row.peer_employee), ("group", &None));
        let hits = c.search_messages("review", None, 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].conversation_kind, "group");
        assert_eq!(hits[0].conversation_title.as_deref(), Some("Design Team"));

        // Carol is removed: she learns of it, keeps the history, receives nothing more.
        a.group_remove_member(&gid, "QPL003").await.unwrap();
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
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        let dm = a.open_dm("QPL002").await.unwrap();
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

        // An image: a preview travels in the message, and the file follows by itself
        // because Newbie has switched that on for pictures on this device.
        let mut prefs = b.config().await;
        assert!(!prefs.ui.auto_accept_images, "off unless the user says so");
        prefs.ui.auto_accept_images = true;
        b.update_config(prefs).await.unwrap();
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
            b.users().await.iter().any(|u| u.employee_id == "QPL003")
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
                members: vec!["QPL002".into(), "QPL003".into()],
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

    /* --------------------------------- accepting files, Received Files (H6) */

    /// Titles of the file popups a device has asked for since the last look.
    fn file_notices(rx: &mut broadcast::Receiver<CoreEvent>) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(CoreEvent::FileNotice(n)) => {
                    assert_eq!(n.category, "file");
                    assert!(n.message_id.is_some() && !n.key.is_empty());
                    out.push(n.title);
                }
                Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
        out
    }

    /// The file popups asked for, waiting until there are `n` of them (or five
    /// seconds have passed).
    async fn wait_notices(rx: &mut broadcast::Receiver<CoreEvent>, n: usize) -> Vec<String> {
        let mut out = Vec::new();
        for _ in 0..50 {
            out.extend(file_notices(rx));
            if out.len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        out
    }

    /// The file at `path` is there, whole.
    async fn wait_file(path: &std::path::Path, bytes: &[u8]) {
        for _ in 0..200 {
            if std::fs::read(path).is_ok_and(|b| b == bytes) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{} is not there or not whole", path.display());
    }

    /// What the recipients answered about a file, as this device knows it.
    async fn answers(core: &Arc<AppCore>, conv: &str, name: &str) -> Vec<(String, String)> {
        attachment_of(core, conv, name)
            .await
            .map(|a| {
                a.responses
                    .into_iter()
                    .map(|r| (r.employee_id, r.status))
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn wait_answer(core: &Arc<AppCore>, conv: &str, name: &str, who: &str, status: &str) {
        until(&format!("{who} {status} {name}"), 15, || async {
            answers(core, conv, name).await == vec![(who.to_string(), status.to_string())]
        })
        .await;
    }

    async fn send(
        core: &Arc<AppCore>,
        conv: &str,
        dir: &std::path::Path,
        name: &str,
        bytes: &[u8],
    ) -> String {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        core.send_file(conv, &path.display().to_string(), "")
            .await
            .unwrap()
    }

    /// Stage 7: what the chat list says about a conversation's latest message and
    /// its files. A file-only message is named by its file; a request that waits
    /// for an answer is counted until it is answered, on the recipient only; a
    /// forward is marked as one; a message deleted for everyone leaves neither a
    /// file name, a forward mark nor a waiting request.
    #[tokio::test]
    async fn the_chat_list_names_files_forwards_and_waiting_requests() {
        let (da, db, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let dm = a.open_dm("QPL002").await.unwrap();
        async fn row(
            core: &Arc<AppCore>,
            conv: &str,
        ) -> qtonz_store::repo::conversations::ConversationRow {
            core.conversations()
                .await
                .into_iter()
                .find(|c| c.row.conversation_id.to_string() == conv)
                .unwrap()
                .row
        }

        // A text: no file, no forward, nothing waiting.
        a.send_message(&dm, "hello", None).await.unwrap();
        wait_texts(&b, &dm, &["hello"], 15).await;
        let r = row(&b, &dm).await;
        assert_eq!((r.last_file_count, r.last_file_name.clone()), (0, None));
        assert!(!r.last_forwarded);
        assert_eq!(r.pending_files, 0);

        // A message that is only a file: named, and waiting on the recipient only.
        let first = send(&a, &dm, work.path(), "plan.txt", &pattern(2_000, 1)).await;
        wait_state(&b, &dm, "plan.txt", "remote", 15).await;
        let r = row(&b, &dm).await;
        assert_eq!(r.last_text.as_deref(), Some(""));
        assert_eq!(
            (r.last_file_count, r.last_file_name.as_deref()),
            (1, Some("plan.txt"))
        );
        assert_eq!(r.pending_files, 1);
        let ra = row(&a, &dm).await;
        assert_eq!(ra.last_file_name.as_deref(), Some("plan.txt"));
        assert_eq!(ra.pending_files, 0, "the sender has its own file");

        // A second request is counted with the first; the name is the latest one's.
        send(&a, &dm, work.path(), "notes.txt", &pattern(1_000, 2)).await;
        wait_state(&b, &dm, "notes.txt", "remote", 15).await;
        let r = row(&b, &dm).await;
        assert_eq!(r.last_file_name.as_deref(), Some("notes.txt"));
        assert_eq!(r.pending_files, 2);

        // Declined: answered, so no longer waiting.
        let plan = attachment_of(&b, &dm, "plan.txt").await.unwrap();
        b.decline_attachment(&first, &plan.attachment_id.to_hex())
            .await
            .unwrap();
        assert_eq!(row(&b, &dm).await.pending_files, 1);

        // A text after it: the latest message has no file, the request still waits.
        a.send_message(&dm, "see above", None).await.unwrap();
        wait_texts(&b, &dm, &["hello", "", "", "see above"], 15).await;
        let r = row(&b, &dm).await;
        assert_eq!((r.last_file_count, r.last_file_name.clone()), (0, None));
        assert_eq!(r.pending_files, 1);

        // A forward is marked on both sides, and names no file it does not carry.
        let hello = a.messages(&dm, None, 10).await.unwrap()[0]
            .message_id
            .to_string();
        let out = b
            .forward_message(&hello, std::slice::from_ref(&dm))
            .await
            .unwrap();
        assert_eq!(out.sent.len(), 1);
        wait_texts(&a, &dm, &["hello", "", "", "see above", "hello"], 15).await;
        for core in [&a, &b] {
            let r = row(core, &dm).await;
            assert!(r.last_forwarded);
            assert_eq!(r.last_text.as_deref(), Some("hello"));
            assert_eq!(r.last_file_count, 0);
        }

        // Deleted for everyone: the tombstone is not a forward.
        b.delete_message(&dm, &out.sent[0].message_id)
            .await
            .unwrap();
        until("the deletion reaches A", 15, || async {
            row(&a, &dm).await.last_text.is_none()
        })
        .await;
        assert!(!row(&a, &dm).await.last_forwarded);
        assert!(!row(&b, &dm).await.last_forwarded);

        // Deleting the chat here hides its messages: nothing waits in it any more,
        // and the list has no such row until a message arrives.
        b.delete_chat(&dm).await.unwrap();
        assert!(b
            .conversations()
            .await
            .iter()
            .all(|c| c.row.conversation_id.to_string() != dm));
        a.send_message(&dm, "back", None).await.unwrap();
        until("the chat returns on B", 15, || async {
            b.conversations()
                .await
                .iter()
                .any(|c| c.row.conversation_id.to_string() == dm)
        })
        .await;
        let r = row(&b, &dm).await;
        assert_eq!(r.last_text.as_deref(), Some("back"));
        assert_eq!(r.pending_files, 0);
        assert_eq!(r.unread_count, 1);
    }

    /// Stage 6 on one host, two devices. Nothing of a file is fetched before the
    /// recipient accepts it; declining and accepting are told to the sender by
    /// signed events; a verified file is copied into Received Files by conversation
    /// without ever overwriting; a folder that cannot be written does not fail the
    /// transfer; the chosen folder applies to the next file; all of it survives a
    /// restart.
    #[tokio::test]
    async fn a_file_waits_for_accept_and_lands_in_received_files() {
        let (da, db, work, elsewhere) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let dm = a.open_dm("QPL002").await.unwrap();
        let (mut a_news, mut b_news) = (a.bus().subscribe(), b.bus().subscribe());
        assert!(!b.config().await.ui.auto_accept_images);
        assert_eq!(
            b.received_dir().await.path,
            b.paths.received_dir.display().to_string()
        );
        assert!(!b.received_dir().await.custom);

        // A request, not a download: the description is here and nothing else.
        let report = pattern(700_000, 3);
        let sent = send(&a, &dm, work.path(), "Q3 report.txt", &report).await;
        wait_state(&b, &dm, "Q3 report.txt", "remote", 10).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let row = attachment_of(&b, &dm, "Q3 report.txt").await.unwrap();
        let id = row.attachment_id;
        assert_eq!(row.state, "remote");
        assert_eq!((row.partial_bytes, row.downloaded_ms), (0, None));
        assert!(row.local_path.is_none() && row.received_path.is_none());
        assert_eq!(b.blobs.part_len(&id), 0);
        assert!(b.blobs.find(&id).is_none());
        assert!(!b.blobs.dir(&id).exists(), "not a byte, not even a folder");
        assert!(b.transfers().is_empty());
        assert!(!b.paths.received_dir.exists());
        assert!(b.received_files().await.is_empty());
        assert!(answers(&a, &dm, "Q3 report.txt").await.is_empty());
        assert!(
            b.open_attachment(&sent, &id.to_hex()).await.is_err(),
            "nothing to open"
        );
        // The popup reads as a request.
        let n = b.notification_for(&dm).await.unwrap();
        assert_eq!(n.category, "file");
        assert_eq!(n.body, "Admin wants to send you Q3 report.txt (684 KB)");

        // Declined: still nothing here, and the sender is told. In a direct
        // conversation that is worth one card on the sender's screen.
        b.decline_attachment(&sent, &id.to_hex()).await.unwrap();
        assert_eq!(
            attachment_of(&b, &dm, "Q3 report.txt").await.unwrap().state,
            "declined"
        );
        wait_answer(&a, &dm, "Q3 report.txt", "QPL002", "declined").await;
        assert!(b.blobs.find(&id).is_none());
        assert_eq!(
            wait_notices(&mut a_news, 1).await,
            vec!["Newbie declined Q3 report.txt"]
        );
        // An answer is not a message: nothing unread, nothing new in the view.
        assert_eq!(a.conversations().await[0].row.unread_count, 0);
        assert_eq!(a.messages(&dm, None, 10).await.unwrap().len(), 1);
        assert!(a.notification_for(&dm).await.is_none());
        // Declining twice tells nobody twice.
        let events = a.dump_events(&dm).await.unwrap().len();
        b.decline_attachment(&sent, &id.to_hex()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(a.dump_events(&dm).await.unwrap().len(), events);

        // Accepted after all: the sender holds the file, so it still works.
        b.download_attachment(&sent, &id.to_hex()).await.unwrap();
        wait_state(&b, &dm, "Q3 report.txt", "local", 15).await;
        wait_answer(&a, &dm, "Q3 report.txt", "QPL002", "completed").await;
        assert_eq!(
            wait_notices(&mut b_news, 1).await,
            vec!["Received Q3 report.txt"]
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            file_notices(&mut a_news).is_empty(),
            "accepted and received are shown in the bubble, not popped up"
        );
        let row = attachment_of(&b, &dm, "Q3 report.txt").await.unwrap();
        let copy = b.paths.received_dir.join("Admin").join("Q3 report.txt");
        assert_eq!(row.received_path.as_deref(), Some(copy.to_str().unwrap()));
        assert!(row.downloaded_ms.is_some() && row.copy_error.is_none());
        assert_eq!(std::fs::read(&copy).unwrap(), report);
        // The application's own copy is another file: the one peers are served from.
        let own = std::path::PathBuf::from(row.local_path.clone().unwrap());
        assert!(own.starts_with(&b.paths.attachments_dir) && own != copy);
        std::fs::write(&copy, b"edited by the user").unwrap();
        assert_eq!(std::fs::read(&own).unwrap(), report);
        std::fs::write(&copy, &report).unwrap();
        // The sender's own file is not a received file.
        assert!(a.received_files().await.is_empty());
        assert!(!a.paths.received_dir.exists());
        assert_eq!(
            a.dump_events(&dm).await.unwrap(),
            b.dump_events(&dm).await.unwrap()
        );

        let list = b.received_files().await;
        assert_eq!(list.len(), 1);
        let f = &list[0];
        assert_eq!(
            (
                f.sender_name.as_str(),
                f.conversation_title.as_str(),
                f.source.as_str()
            ),
            ("Admin", "Admin", "direct")
        );
        assert!(f.can_jump && !f.missing && !f.copy_missing && !f.is_program);
        assert_eq!(f.location.as_deref(), Some(copy.to_str().unwrap()));

        // Another file of the same name is numbered; the first is untouched.
        let second = pattern(50_000, 9);
        let sent2 = send(&a, &dm, work.path(), "Q3 report.txt", &second).await;
        until("the second request", 10, || async {
            b.messages(&dm, None, 10).await.unwrap().len() == 2
        })
        .await;
        let id2 = b.messages(&dm, None, 10).await.unwrap()[1].attachments[0].attachment_id;
        b.download_attachment(&sent2, &id2.to_hex()).await.unwrap();
        let copy2 = b.paths.received_dir.join("Admin").join("Q3 report (2).txt");
        wait_file(&copy2, &second).await;
        until("recorded", 5, || async {
            b.received_files().await.len() == 2
        })
        .await;
        assert_eq!(std::fs::read(&copy).unwrap(), report);

        // The user deletes a copy: listed as gone from the folder, and put back.
        std::fs::remove_file(&copy).unwrap();
        let gone = b
            .received_files()
            .await
            .into_iter()
            .find(|f| f.attachment.attachment_id == id)
            .unwrap();
        assert!(gone.copy_missing && !gone.missing);
        assert_eq!(gone.location.as_deref(), Some(own.to_str().unwrap()));
        b.restore_received(&sent, &id.to_hex()).await.unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), report);
        // Both copies gone: missing, and fetched again from the sender.
        std::fs::remove_file(&copy).unwrap();
        std::fs::remove_file(&own).unwrap();
        let gone = b
            .received_files()
            .await
            .into_iter()
            .find(|f| f.attachment.attachment_id == id)
            .unwrap();
        assert!(gone.missing && gone.location.is_none());
        b.restore_received(&sent, &id.to_hex()).await.unwrap();
        wait_file(&copy, &report).await;
        wait_state(&b, &dm, "Q3 report.txt", "local", 5).await;
        wait_answer(&a, &dm, "Q3 report.txt", "QPL002", "completed").await;

        // The user chooses another folder: it applies to the next file only.
        let mut prefs = b.config().await;
        prefs.ui.download_dir = "relative/folder".into();
        assert!(b.update_config(prefs.clone()).await.is_err());
        let chosen = elsewhere.path().join("My downloads");
        prefs.ui.download_dir = chosen.display().to_string();
        // A personal preference: saved without an administrator session.
        let stored = b.config().await;
        let merged = crate::lock::merge_unprivileged(&stored, &crate::lock::redact_config(prefs))
            .expect("the download folder is a personal preference");
        b.update_config(merged).await.unwrap();
        let info = b.received_dir().await;
        assert!(info.custom);
        assert_eq!(info.path, chosen.display().to_string());
        assert_eq!(
            info.default_path,
            b.paths.received_dir.display().to_string()
        );
        let third = pattern(20_000, 5);
        let sent3 = send(&a, &dm, work.path(), "notes.txt", &third).await;
        wait_state(&b, &dm, "notes.txt", "remote", 10).await;
        let id3 = attachment_of(&b, &dm, "notes.txt")
            .await
            .unwrap()
            .attachment_id;
        b.download_attachment(&sent3, &id3.to_hex()).await.unwrap();
        let copy3 = chosen.join("Admin").join("notes.txt");
        wait_file(&copy3, &third).await;
        assert!(
            copy.is_file() && copy2.is_file(),
            "earlier files stay where they are"
        );
        assert!(!b
            .paths
            .received_dir
            .join("Admin")
            .join("notes.txt")
            .exists());

        // A folder that cannot be written (its parent is a file): the transfer
        // completes all the same, the reason is kept, and the file is opened from
        // the application's own store.
        let blocker = elsewhere.path().join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        let mut prefs = b.config().await;
        prefs.ui.download_dir = blocker.join("inside").display().to_string();
        b.update_config(prefs).await.unwrap();
        wait_answer(&a, &dm, "notes.txt", "QPL002", "completed").await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        file_notices(&mut b_news);
        let fourth = pattern(30_000, 6);
        let sent4 = send(&a, &dm, work.path(), "minutes.txt", &fourth).await;
        wait_state(&b, &dm, "minutes.txt", "remote", 10).await;
        let id4 = attachment_of(&b, &dm, "minutes.txt")
            .await
            .unwrap()
            .attachment_id;
        b.download_attachment(&sent4, &id4.to_hex()).await.unwrap();
        wait_state(&b, &dm, "minutes.txt", "local", 15).await;
        wait_answer(&a, &dm, "minutes.txt", "QPL002", "completed").await;
        let row4 = attachment_of(&b, &dm, "minutes.txt").await.unwrap();
        assert!(row4.received_path.is_none());
        assert!(
            row4.copy_error
                .as_deref()
                .unwrap()
                .contains("cannot create"),
            "{:?}",
            row4.copy_error
        );
        assert!(row4.downloaded_ms.is_some());
        assert_eq!(
            std::fs::read(row4.local_path.clone().unwrap()).unwrap(),
            fourth
        );
        assert_eq!(
            wait_notices(&mut b_news, 1).await,
            vec!["Received minutes.txt"]
        );
        let listed = b
            .received_files()
            .await
            .into_iter()
            .find(|f| f.attachment.attachment_id == id4)
            .unwrap();
        assert!(!listed.missing && !listed.copy_missing);
        assert_eq!(listed.location, row4.local_path);
        assert!(b.restore_received(&sent4, &id4.to_hex()).await.is_err());

        // Back to the default folder; with "Files" popups off, Do not disturb or a
        // muted conversation, a finished transfer is quiet.
        let mut prefs = b.config().await;
        prefs.ui.download_dir = String::new();
        prefs.ui.notify_files = false;
        b.update_config(prefs).await.unwrap();
        assert!(!b.received_dir().await.custom);
        let fifth = pattern(10_000, 7);
        let sent5 = send(&a, &dm, work.path(), "quiet.txt", &fifth).await;
        wait_state(&b, &dm, "quiet.txt", "remote", 10).await;
        let id5 = attachment_of(&b, &dm, "quiet.txt")
            .await
            .unwrap()
            .attachment_id;
        b.download_attachment(&sent5, &id5.to_hex()).await.unwrap();
        wait_state(&b, &dm, "quiet.txt", "local", 15).await;
        wait_file(
            &b.paths.received_dir.join("Admin").join("quiet.txt"),
            &fifth,
        )
        .await;
        wait_answer(&a, &dm, "quiet.txt", "QPL002", "completed").await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(file_notices(&mut b_news).is_empty());

        // A message deleted for everyone takes its copy in Received Files with it,
        // unless the user has changed that copy.
        std::fs::write(&copy2, b"my own notes now").unwrap();
        a.delete_message(&dm, &sent5).await.unwrap();
        a.delete_message(&dm, &sent2).await.unwrap();
        until("the unchanged copy is removed", 10, || async {
            !b.paths
                .received_dir
                .join("Admin")
                .join("quiet.txt")
                .exists()
        })
        .await;
        until("the list follows", 10, || async {
            b.received_files().await.len() == 3
        })
        .await;
        assert_eq!(std::fs::read(&copy2).unwrap(), b"my own notes now");

        // All of it is still so after a restart.
        let before: Vec<_> = b
            .received_files()
            .await
            .into_iter()
            .map(|f| {
                (
                    f.attachment.name,
                    f.attachment.received_path,
                    f.attachment.downloaded_ms,
                )
            })
            .collect();
        let b_paths = b.paths.clone();
        b.shutdown().await;
        drop(b);
        let b = AppCore::start(b_paths).await.unwrap();
        let after: Vec<_> = b
            .received_files()
            .await
            .into_iter()
            .map(|f| {
                (
                    f.attachment.name,
                    f.attachment.received_path,
                    f.attachment.downloaded_ms,
                )
            })
            .collect();
        assert_eq!(before, after);
        assert_eq!(
            attachment_of(&b, &dm, "Q3 report.txt").await.unwrap().state,
            "local"
        );
        assert_eq!(
            answers(&b, &dm, "minutes.txt").await,
            vec![("QPL002".to_string(), "completed".to_string())]
        );
        assert!(!b.config().await.ui.notify_files);

        a.shutdown().await;
        b.shutdown().await;
    }

    /// Stage 6: a transfer is paused (the partial file is kept, also across a
    /// restart) and resumed from where it stopped; cancelled (the partial file is
    /// discarded) and accepted again from the beginning; interrupted by the
    /// application closing and retried. Every file ends with the right bytes.
    #[tokio::test]
    async fn a_transfer_is_paused_resumed_cancelled_and_interrupted() {
        use std::sync::atomic::Ordering;
        let (da, db, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let dm = a.open_dm("QPL002").await.unwrap();
        const SIZE: usize = 6_000_000;
        let slow = |core: &Arc<AppCore>| core.test_chunk_delay_ms.store(40, Ordering::Relaxed);
        let running = |core: Arc<AppCore>| async move {
            core.transfers()
                .first()
                .is_some_and(|t| t.state == "active" && t.done_bytes > 0)
        };
        // Accept as soon as the sender is reachable again (after a restart).
        let accept = |core: Arc<AppCore>, message: String, file: String| async move {
            for _ in 0..300 {
                match core.download_attachment(&message, &file).await {
                    Ok(()) => return,
                    Err(e) if e.to_string().contains("reachable") => {
                        tokio::time::sleep(Duration::from_millis(100)).await
                    }
                    Err(e) => panic!("{e:#}"),
                }
            }
            panic!("the sender did not come back");
        };

        /* ---- pause, restart, resume ---- */
        let first = pattern(SIZE, 11);
        let m1 = send(&a, &dm, work.path(), "video.bin", &first).await;
        wait_state(&b, &dm, "video.bin", "remote", 10).await;
        let id1 = attachment_of(&b, &dm, "video.bin")
            .await
            .unwrap()
            .attachment_id;
        assert!(
            b.pause_transfer(&id1.to_hex()).is_err(),
            "nothing is running"
        );
        slow(&b);
        b.download_attachment(&m1, &id1.to_hex()).await.unwrap();
        assert_eq!(
            attachment_of(&b, &dm, "video.bin").await.unwrap().state,
            "downloading"
        );
        until("the transfer is running", 15, || running(b.clone())).await;
        b.pause_transfer(&id1.to_hex()).unwrap();
        wait_state(&b, &dm, "video.bin", "paused", 10).await;
        assert!(b.transfers().is_empty());
        let kept = b.blobs.part_len(&id1);
        assert!(kept > 0 && kept < SIZE as u64, "{kept}");
        assert_eq!(
            attachment_of(&b, &dm, "video.bin")
                .await
                .unwrap()
                .partial_bytes,
            kept
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(b.blobs.part_len(&id1), kept, "nothing arrives while paused");
        assert!(b.blobs.find(&id1).is_none());
        // Pausing is not an answer: the sender reads "accepted" and goes on doing so.
        wait_answer(&a, &dm, "video.bin", "QPL002", "accepted").await;

        // Still paused after a restart, with the partial file.
        let b_paths = b.paths.clone();
        b.shutdown().await;
        drop(b);
        let b = AppCore::start(b_paths).await.unwrap();
        let row = attachment_of(&b, &dm, "video.bin").await.unwrap();
        assert_eq!((row.state.as_str(), row.partial_bytes), ("paused", kept));
        assert_eq!(b.blobs.part_len(&id1), kept);

        // Resumed: it continues from what was kept and ends as the right file.
        slow(&b);
        accept(b.clone(), m1.clone(), id1.to_hex()).await;
        until("it continues from the partial file", 15, || async {
            b.transfers().first().is_some_and(|t| t.done_bytes >= kept)
        })
        .await;
        b.test_chunk_delay_ms.store(0, Ordering::Relaxed);
        wait_state(&b, &dm, "video.bin", "local", 30).await;
        wait_answer(&a, &dm, "video.bin", "QPL002", "completed").await;
        let row = attachment_of(&b, &dm, "video.bin").await.unwrap();
        assert_eq!(std::fs::read(row.local_path.unwrap()).unwrap(), first);
        assert_eq!(std::fs::read(row.received_path.unwrap()).unwrap(), first);
        assert_eq!(b.blobs.part_len(&id1), 0);

        /* ---- cancel, accept again ---- */
        let second = pattern(SIZE, 22);
        let m2 = send(&a, &dm, work.path(), "backup.bin", &second).await;
        wait_state(&b, &dm, "backup.bin", "remote", 10).await;
        let id2 = attachment_of(&b, &dm, "backup.bin")
            .await
            .unwrap()
            .attachment_id;
        slow(&b);
        b.download_attachment(&m2, &id2.to_hex()).await.unwrap();
        until("the second transfer is running", 15, || running(b.clone())).await;
        b.cancel_transfer(&id2.to_hex(), None).await.unwrap();
        wait_state(&b, &dm, "backup.bin", "cancelled", 10).await;
        assert_eq!(
            b.blobs.part_len(&id2),
            0,
            "a cancelled transfer keeps nothing"
        );
        assert!(b.blobs.find(&id2).is_none());
        assert!(b.transfers().is_empty());
        wait_answer(&a, &dm, "backup.bin", "QPL002", "cancelled").await;
        assert_eq!(b.received_files().await.len(), 1);
        // A paused transfer can be cancelled too (it is not running then).
        b.download_attachment(&m2, &id2.to_hex()).await.unwrap();
        until("running again", 15, || running(b.clone())).await;
        b.pause_transfer(&id2.to_hex()).unwrap();
        wait_state(&b, &dm, "backup.bin", "paused", 10).await;
        assert!(b.blobs.part_len(&id2) > 0);
        b.cancel_transfer(&id2.to_hex(), Some(&m2)).await.unwrap();
        assert_eq!(
            attachment_of(&b, &dm, "backup.bin").await.unwrap().state,
            "cancelled"
        );
        assert_eq!(b.blobs.part_len(&id2), 0);
        // Accepted again: from the beginning, and whole.
        b.test_chunk_delay_ms.store(0, Ordering::Relaxed);
        b.download_attachment(&m2, &id2.to_hex()).await.unwrap();
        wait_state(&b, &dm, "backup.bin", "local", 30).await;
        let row = attachment_of(&b, &dm, "backup.bin").await.unwrap();
        assert_eq!(std::fs::read(row.local_path.unwrap()).unwrap(), second);
        wait_answer(&a, &dm, "backup.bin", "QPL002", "completed").await;

        /* ---- the application closes in the middle, then a retry ---- */
        let third = pattern(SIZE, 33);
        let m3 = send(&a, &dm, work.path(), "archive.bin", &third).await;
        wait_state(&b, &dm, "archive.bin", "remote", 10).await;
        let id3 = attachment_of(&b, &dm, "archive.bin")
            .await
            .unwrap()
            .attachment_id;
        slow(&b);
        b.download_attachment(&m3, &id3.to_hex()).await.unwrap();
        until("the third transfer is running", 15, || running(b.clone())).await;
        let b_paths = b.paths.clone();
        b.shutdown().await;
        drop(b);
        let b = AppCore::start(b_paths).await.unwrap();
        let row = attachment_of(&b, &dm, "archive.bin").await.unwrap();
        assert_eq!(row.state, "interrupted");
        assert!(row.transfer_error.is_some());
        until("what had arrived is on disk", 5, || async {
            b.blobs.part_len(&id3) > 0
        })
        .await;
        assert!(b.blobs.part_len(&id3) < SIZE as u64);
        assert!(b.blobs.find(&id3).is_none());
        assert!(b.transfers().is_empty());
        // The sender was told "accepted" once and is not told again by the retry.
        wait_answer(&a, &dm, "archive.bin", "QPL002", "accepted").await;
        let events = a.dump_events(&dm).await.unwrap().len();
        accept(b.clone(), m3.clone(), id3.to_hex()).await;
        wait_state(&b, &dm, "archive.bin", "local", 30).await;
        let row = attachment_of(&b, &dm, "archive.bin").await.unwrap();
        assert_eq!(std::fs::read(row.local_path.unwrap()).unwrap(), third);
        assert!(row.transfer_error.is_none());
        wait_answer(&a, &dm, "archive.bin", "QPL002", "completed").await;
        assert_eq!(
            a.dump_events(&dm).await.unwrap().len(),
            events + 1,
            "only the completion"
        );
        assert_eq!(b.received_files().await.len(), 3);

        a.shutdown().await;
        b.shutdown().await;
    }

    /// Stage 6: a transfer whose bytes are not the file, or that the holder cannot
    /// give whole, ends as failed; nothing is kept and nothing is copied to Received
    /// Files; the sender is told; a retry with a good copy completes.
    #[tokio::test]
    async fn a_damaged_or_short_file_fails_and_is_never_copied() {
        let (da, db, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let dm = a.open_dm("QPL002").await.unwrap();
        let (mut a_news, mut b_news) = (a.bus().subscribe(), b.bus().subscribe());
        let good = pattern(900_000, 4);
        let sent = send(&a, &dm, work.path(), "contract.pdf", &good).await;
        wait_state(&b, &dm, "contract.pdf", "remote", 10).await;
        let id = attachment_of(&b, &dm, "contract.pdf")
            .await
            .unwrap()
            .attachment_id;
        let a_copy = attachment_of(&a, &dm, "contract.pdf")
            .await
            .unwrap()
            .local_path
            .unwrap();

        // The sender's copy is damaged on disk, same size: every byte arrives and
        // the SHA-256 of the whole does not match the message.
        let mut damaged = good.clone();
        damaged[123_456] ^= 0x01;
        std::fs::write(&a_copy, &damaged).unwrap();
        b.download_attachment(&sent, &id.to_hex()).await.unwrap();
        wait_state(&b, &dm, "contract.pdf", "failed", 20).await;
        let row = attachment_of(&b, &dm, "contract.pdf").await.unwrap();
        assert!(
            row.transfer_error.as_deref().unwrap().contains("checksum"),
            "{:?}",
            row.transfer_error
        );
        assert!(row.local_path.is_none() && row.received_path.is_none());
        assert_eq!(row.downloaded_ms, None);
        assert!(b.blobs.find(&id).is_none());
        assert_eq!(b.blobs.part_len(&id), 0, "the wrong bytes are not kept");
        assert!(!b.paths.received_dir.exists(), "nothing was copied");
        assert!(b.received_files().await.is_empty());
        assert!(b.open_attachment(&sent, &id.to_hex()).await.is_err());
        wait_answer(&a, &dm, "contract.pdf", "QPL002", "failed").await;
        assert_eq!(
            wait_notices(&mut b_news, 1).await,
            vec!["Could not receive contract.pdf"]
        );
        assert_eq!(
            wait_notices(&mut a_news, 1).await,
            vec!["Newbie could not receive contract.pdf"]
        );

        // The sender's copy is cut short: it is not served as if it were whole.
        std::fs::write(&a_copy, &good[..500_000]).unwrap();
        b.download_attachment(&sent, &id.to_hex()).await.unwrap();
        wait_state(&b, &dm, "contract.pdf", "failed", 20).await;
        assert!(b.blobs.find(&id).is_none());
        assert!(!b.paths.received_dir.exists());
        assert_eq!(
            wait_notices(&mut b_news, 1).await.len(),
            1,
            "a new failure is news again"
        );
        wait_answer(&a, &dm, "contract.pdf", "QPL002", "failed").await;

        // With the real file back, a retry completes and the copy is made.
        std::fs::write(&a_copy, &good).unwrap();
        b.download_attachment(&sent, &id.to_hex()).await.unwrap();
        wait_state(&b, &dm, "contract.pdf", "local", 20).await;
        wait_answer(&a, &dm, "contract.pdf", "QPL002", "completed").await;
        let row = attachment_of(&b, &dm, "contract.pdf").await.unwrap();
        assert!(row.transfer_error.is_none());
        assert_eq!(std::fs::read(row.received_path.unwrap()).unwrap(), good);

        a.shutdown().await;
        b.shutdown().await;
    }

    /// Stage 6: a picture waits for Accept like any file. It is accepted without
    /// asking only when the user switched that on for this device, only within the
    /// size the organization allows, and the sender learns of it the same way.
    #[tokio::test]
    async fn pictures_wait_for_accept_unless_the_user_allows_them() {
        let (da, db, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let dm = a.open_dm("QPL002").await.unwrap();
        let picture = |name: &str, shade: u8| {
            let path = work.path().join(name);
            image::RgbImage::from_fn(320, 200, |x, y| {
                image::Rgb([(x % 256) as u8, (y % 256) as u8, shade])
            })
            .save(&path)
            .unwrap();
            path.display().to_string()
        };

        // An installation from before the switch existed has it off as well.
        let old: crate::config::UiConfig =
            serde_json::from_str(r#"{"theme":"dark","notify_files":true}"#).unwrap();
        assert!(!old.auto_accept_images && old.download_dir.is_empty());

        // Off (the default): the preview is shown, the picture is not fetched.
        a.send_file(&dm, &picture("one.png", 10), "").await.unwrap();
        wait_state(&b, &dm, "one.png", "remote", 10).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let one = attachment_of(&b, &dm, "one.png").await.unwrap();
        assert_eq!(one.state, "remote");
        assert!(one.thumb.is_some());
        assert!(b.blobs.find(&one.attachment_id).is_none());
        assert_eq!(b.blobs.part_len(&one.attachment_id), 0);
        assert!(answers(&a, &dm, "one.png").await.is_empty());

        // The user declines it, and then switches pictures on.
        b.decline_attachment(&one.message_id.to_string(), &one.attachment_id.to_hex())
            .await
            .unwrap();
        // Switched on: the next picture comes by itself, and the sender is told.
        let mut prefs = b.config().await;
        prefs.ui.auto_accept_images = true;
        b.update_config(prefs).await.unwrap();
        a.send_file(&dm, &picture("two.png", 20), "").await.unwrap();
        wait_state(&b, &dm, "two.png", "local", 20).await;
        wait_answer(&a, &dm, "two.png", "QPL002", "completed").await;
        assert!(b.paths.received_dir.join("Admin").join("two.png").is_file());
        // The picture the user declined is not fetched behind their back.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            attachment_of(&b, &dm, "one.png").await.unwrap().state,
            "declined"
        );

        // The organization allows none: the switch does not go past that.
        a.admin_publish_policy(qtonz_identity::documents::PolicyBundle {
            auto_download_mb: 0,
            ..Default::default()
        })
        .await
        .unwrap();
        until("B has the policy", 15, || async {
            b.current_policy().await.auto_download_mb == 0
        })
        .await;
        a.send_file(&dm, &picture("four.png", 40), "")
            .await
            .unwrap();
        wait_state(&b, &dm, "four.png", "remote", 10).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            attachment_of(&b, &dm, "four.png").await.unwrap().state,
            "remote"
        );
        assert_eq!(
            attachment_of(&b, &dm, "one.png").await.unwrap().state,
            "declined"
        );

        a.shutdown().await;
        b.shutdown().await;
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
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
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
        assert_eq!(read.actor_employee.as_deref(), Some("QPL001"));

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
        a.admin_set_employee_status("QPL003", false).await.unwrap();
        until(
            "Carol's device is disconnected from A and B",
            10,
            || async {
                a.connected_peers().await.len() == 1
                    && !b
                        .connected_peers()
                        .await
                        .iter()
                        .any(|p| p.info.employee_id.as_str() == "QPL003")
            },
        )
        .await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(
            !a.connected_peers()
                .await
                .iter()
                .any(|p| p.info.employee_id.as_str() == "QPL003"),
            "a deactivated employee's device must not reconnect"
        );
        assert!(a.open_dm("QPL003").await.is_err());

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
    async fn active_employees_follow_live_connections_and_remember_last_seen() {
        let (da, db, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        let find = |list: &[crate::api::identity::EmployeeStatus], id: &str| {
            list.iter()
                .find(|e| e.employee_id == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id} is not listed"))
        };

        until("A sees both colleagues online", 15, || async {
            let l = a.employees_active().await;
            l.len() == 3
                && l.iter()
                    .filter(|e| !e.is_self)
                    .all(|e| e.presence == "online")
        })
        .await;
        let list = a.employees_active().await;
        // Everyone in the directory is listed, sorted by name, with their details.
        let names: Vec<&str> = list.iter().map(|e| e.display_name.as_str()).collect();
        assert_eq!(names, vec!["Admin", "Carol", "Newbie"]);
        let me = find(&list, "QPL001");
        assert!(me.is_self && me.is_admin);
        assert_eq!(me.presence, "online");
        assert_eq!(me.department_name, "IT");
        assert_eq!(me.designation, "Administrator");
        assert!(me.devices.iter().any(|d| d.this_device && d.connected));
        let carol = find(&list, "QPL003");
        assert_eq!(carol.devices.len(), 1);
        assert_eq!(carol.devices[0].device_name, "third-pc");
        assert!(carol.devices[0].connected && !carol.devices[0].this_device);
        assert!(carol.devices[0].connected_since_ms.is_some());

        // A status change is the one the device itself reports on its connection.
        b.set_presence("busy").await.unwrap();
        until("A sees Newbie busy", 5, || async {
            find(&a.employees_active().await, "QPL002").presence == "busy"
        })
        .await;

        // Carol's computer goes away: offline, never a remembered "online".
        let before = qtonz_store::now_ms();
        c.shutdown().await;
        drop(c);
        until("A sees Carol offline", 10, || async {
            find(&a.employees_active().await, "QPL003").presence == "offline"
        })
        .await;
        let carol = find(&a.employees_active().await, "QPL003");
        assert!(!carol.devices[0].connected);
        assert_eq!(carol.devices[0].presence, "offline");
        assert_eq!(carol.devices[0].connected_since_ms, None);
        let seen = carol.last_seen_ms.expect("a last seen time");
        assert!(
            seen >= before - 1_000 && seen <= qtonz_store::now_ms(),
            "last seen {seen} is not about when she left ({before})"
        );
        // Newbie is still there and still busy.
        assert_eq!(find(&a.employees_active().await, "QPL002").presence, "busy");

        // Last seen survives a restart of this device; presence does not.
        let paths = a.paths.clone();
        a.shutdown().await;
        drop(a);
        let a = AppCore::start(paths).await.unwrap();
        let list = a.employees_active().await;
        let carol = find(&list, "QPL003");
        assert_eq!(carol.presence, "offline");
        assert_eq!(carol.last_seen_ms, Some(seen));
        // Nobody is shown as present merely because they were before the restart.
        let newbie = find(&list, "QPL002");
        if newbie.presence != "offline" {
            assert!(
                a.connected_peers().await.len() == 1,
                "a status other than offline needs a live connection"
            );
        }
        // B has been dialing A while it was down and may be waiting out a backoff
        // of up to a minute. On a network, the announcement of the restarted device
        // ends that wait (`on_discovered` resets the backoff); between loopback
        // sockets the announcement does not arrive on every system, so the test
        // does what the announcement does.
        b.peers.reset_backoff(&a.device_id());
        until("Newbie is back after the restart", 15, || async {
            find(&a.employees_active().await, "QPL002").presence == "busy"
        })
        .await;
        a.shutdown().await;
        b.shutdown().await;
    }

    #[tokio::test]
    async fn a_notification_says_what_it_is_and_follows_the_switches() {
        let (da, dn) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, n) = enrolled_pair(da.path(), dn.path()).await;
        let conv = a.open_dm("QPL002").await.unwrap();
        let m1 = a
            .send_message(&conv, "budget meeting at 3", None)
            .await
            .unwrap();
        wait_texts(&n, &conv, &["budget meeting at 3"], 10).await;

        // Everything the popup needs to label the card and to open the message.
        let note = n.notification_for(&conv).await.expect("a notification");
        assert_eq!(note.category, "direct");
        assert_eq!(note.category_label, "Direct message");
        assert_eq!(note.sender, "Admin");
        assert_eq!(note.place, "");
        assert_eq!(note.message_id.as_deref(), Some(m1.as_str()));
        assert_eq!(note.key, format!("message:{m1}"));
        assert!(note.sound);
        // Reported again, it is the same news: the shell shows one card per key.
        assert_eq!(n.notification_for(&conv).await.unwrap().key, note.key);

        // Sounds off: the card is still shown, silently.
        let mut cfg = n.config().await;
        cfg.ui.notification_sound = false;
        n.update_config(cfg.clone()).await.unwrap();
        assert!(!n.notification_for(&conv).await.unwrap().sound);

        // Direct messages switched off: nothing for a direct message.
        cfg.ui.notify_direct = false;
        n.update_config(cfg.clone()).await.unwrap();
        assert!(n.notification_for(&conv).await.is_none());

        // An answer to one of this employee's own messages is told all the same.
        let m2 = n.send_message(&conv, "which room?", None).await.unwrap();
        wait_texts(&a, &conv, &["budget meeting at 3", "which room?"], 10).await;
        let m3 = a.send_message(&conv, "room 4", Some(&m2)).await.unwrap();
        wait_texts(
            &n,
            &conv,
            &["budget meeting at 3", "which room?", "room 4"],
            10,
        )
        .await;
        let note = n.notification_for(&conv).await.expect("a reply is told");
        assert_eq!(note.category, "reply");
        assert_eq!(note.category_label, "Reply");
        assert_eq!(note.message_id.as_deref(), Some(m3.as_str()));

        // The switches of other kinds do not touch direct messages.
        cfg.ui.notify_direct = true;
        cfg.ui.notify_groups = false;
        cfg.ui.notify_channels = false;
        cfg.ui.notify_broadcasts = false;
        n.update_config(cfg.clone()).await.unwrap();
        a.send_message(&conv, "see you there", None).await.unwrap();
        wait_texts(
            &n,
            &conv,
            &[
                "budget meeting at 3",
                "which room?",
                "room 4",
                "see you there",
            ],
            10,
        )
        .await;
        assert_eq!(n.notification_for(&conv).await.unwrap().category, "direct");

        // Everything off at once.
        cfg.ui.notifications_enabled = false;
        n.update_config(cfg).await.unwrap();
        assert!(n.notification_for(&conv).await.is_none());
        a.shutdown().await;
        n.shutdown().await;
    }

    #[tokio::test]
    async fn typing_presence_search_stars_and_notifications() {
        let da = tempfile::tempdir().unwrap();
        let dn = tempfile::tempdir().unwrap();
        let (a, n) = enrolled_pair(da.path(), dn.path()).await;
        let conv = a.open_dm("QPL002").await.unwrap();
        let m1 = a
            .send_message(&conv, "budget meeting at 3", None)
            .await
            .unwrap();
        wait_texts(&n, &conv, &["budget meeting at 3"], 10).await;

        // Notification content, and the three reasons not to show one.
        let note = n.notification_for(&conv).await.expect("a notification");
        assert_eq!(note.title, "Direct message from Admin");
        assert_eq!(note.source, "direct");
        assert_eq!(note.body, "budget meeting at 3");
        assert_eq!(n.conversations().await[0].source, "direct");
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
        assert_eq!(got, (conv.clone(), "QPL001".to_string(), true));
        assert_eq!(a.dump_events(&conv).await.unwrap().len(), 1);

        // Search and Saved Messages are local to the device.
        let hits = n.search_messages("budg", None, 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message.message_id.to_string(), m1);
        assert_eq!(hits[0].conversation_kind, "dm");
        assert!(n
            .search_messages("payroll", None, 10)
            .await
            .unwrap()
            .is_empty());
        n.save_message(&m1).await.unwrap();
        assert_eq!(n.saved_messages().await.len(), 1);
        assert!(a.saved_messages().await.is_empty());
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
            display_name: "Newbie".into(),
            admin_host: Some("127.0.0.1".into()),
            admin_port: Some(ta),
            token: None,
            designation: None,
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
        assert_eq!(summary.employee_id, "QPL002");

        let n2 = n.clone();
        assert!(
            wait_for(
                move || {
                    let n = n2.clone();
                    // Membership is stored first and the documents of the approval are
                    // applied right after it: wait for both.
                    Box::pin(async move {
                        let s = n.identity_status().await;
                        s.state == "enrolled" && s.versions.directory >= 2
                    })
                },
                10
            )
            .await,
            "N not enrolled"
        );
        let ns = n.identity_status().await;
        assert_eq!(ns.employee_id.as_deref(), Some("QPL002"));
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
        assert_eq!(ap[0].info.employee_id.as_str(), "QPL002");
        assert_eq!(a.network_status().await.peers_online, 1);

        // Directory view on A lists both devices; N's device is connected.
        let dv = a.directory_view().await;
        assert_eq!(dv.devices.len(), 2);
        assert!(dv
            .devices
            .iter()
            .any(|d| d.employee_id == "QPL002" && d.connected));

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
            .find(|d| d.employee_id == "QPL002")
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

    /// Module E3 on one host, three real devices over TLS: a company broadcast reaches
    /// the employee who is on, waits for the one who is off, is shown as a broadcast
    /// and never as a conversation, and reports delivery and reading only as far as
    /// the sender has been told.
    #[tokio::test]
    async fn company_broadcast_is_delivered_queued_read_and_never_a_conversation() {
        let (da, db, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to A", 15, || async {
            a.connected_peers().await.len() == 2
        })
        .await;

        // Carol's computer is switched off before the broadcast is sent.
        let carol_paths = c.paths.clone();
        c.shutdown().await;
        drop(c);
        until("A sees Carol gone", 10, || async {
            a.connected_peers().await.len() == 1
        })
        .await;

        assert!(a.broadcast_everyone("   ").await.is_err(), "empty text");
        let id = a
            .broadcast_everyone("Office closed on Friday")
            .await
            .unwrap();

        // Newbie has it, as a broadcast from Admin.
        until("B has the broadcast", 10, || async {
            b.broadcasts().await.len() == 1
        })
        .await;
        let got = b.broadcasts().await.remove(0);
        assert_eq!(got.row.conversation_id.to_string(), id);
        assert_eq!(got.source, "everyone");
        assert_eq!(got.sender_name, "Admin");
        assert!(!got.mine);
        assert_eq!(got.row.text.as_deref(), Some("Office closed on Friday"));
        assert_eq!(got.row.recipient_count, 2);
        assert_eq!(got.row.unread_count, 1);
        // It is not a conversation one can write in, on either side.
        for core in [&a, &b] {
            assert!(
                core.conversations()
                    .await
                    .iter()
                    .all(|c| c.row.conversation_id.to_string() != id),
                "a broadcast must not be listed as a conversation"
            );
        }
        assert!(b.send_message(&id, "Reply to all", None).await.is_err());
        let note = b.notification_for(&id).await.expect("a notification");
        assert_eq!(note.title, "New company broadcast from Admin");
        assert_eq!(note.body, "Office closed on Friday");
        assert_eq!(note.source, "everyone");
        let hits = b.search_messages("closed", None, 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].conversation_kind, "broadcast_all");

        // The sender is told about Newbie and about nobody else; Carol's copy waits.
        until("A knows B has it", 10, || async {
            a.broadcast_status(&id)
                .await
                .unwrap()
                .broadcast
                .row
                .delivered_count
                == 1
        })
        .await;
        let st = a.broadcast_status(&id).await.unwrap();
        assert!(st.broadcast.mine);
        assert_eq!(st.recipients.len(), 2);
        let who = |st: &crate::api::messaging::BroadcastStatus, id: &str| {
            st.recipients
                .iter()
                .find(|r| r.employee_id == id)
                .cloned()
                .unwrap()
        };
        assert!(who(&st, "QPL002").delivered_ms.is_some() && who(&st, "QPL002").connected);
        assert_eq!(who(&st, "QPL002").read_ms, None);
        assert_eq!(who(&st, "QPL003").delivered_ms, None);
        assert!(!who(&st, "QPL003").connected);
        assert_eq!(who(&st, "QPL003").display_name, "Carol");
        assert!(
            a.network_status().await.pending_messages >= 1,
            "Carol's copy must stay queued"
        );

        // Newbie reads it and reacts.
        b.mark_read(&id).await.unwrap();
        b.react(&id, &id, "👍", false).await.unwrap();
        assert_eq!(b.broadcasts().await[0].row.unread_count, 0);
        until("A sees the read marker and the reaction", 10, || async {
            let st = a.broadcast_status(&id).await.unwrap();
            st.broadcast.row.read_count == 1 && st.broadcast.reactions.len() == 1
        })
        .await;
        let st = a.broadcast_status(&id).await.unwrap();
        assert!(who(&st, "QPL002").read_ms.is_some());
        assert_eq!(st.broadcast.reactions[0].employee_id, "QPL002");
        assert_eq!(
            st.broadcast.row.delivered_count, 1,
            "still nothing from Carol"
        );

        // Carol's computer comes back: she gets the broadcast, once, with the reaction.
        let c = AppCore::start(carol_paths).await.unwrap();
        until("Carol has the broadcast", 20, || async {
            c.broadcasts().await.len() == 1
        })
        .await;
        until("A knows Carol has it", 10, || async {
            a.broadcast_status(&id)
                .await
                .unwrap()
                .broadcast
                .row
                .delivered_count
                == 2
        })
        .await;
        until("Carol sees the reaction", 10, || async {
            c.broadcasts().await[0].reactions.len() == 1
        })
        .await;
        let hers = c.broadcasts().await;
        assert_eq!(hers.len(), 1);
        assert_eq!(hers[0].row.unread_count, 1);
        assert_eq!(c.messages(&id, None, 50).await.unwrap().len(), 1);
        until("nothing is left in A's queue", 10, || async {
            a.network_status().await.pending_messages == 0
        })
        .await;

        // Only the sender can take it back.
        assert!(b.delete_message(&id, &id).await.is_err());
        a.delete_message(&id, &id).await.unwrap();
        until("the deletion reaches B and Carol", 10, || async {
            b.broadcasts().await[0].row.deleted_ms.is_some()
                && c.broadcasts().await[0].row.deleted_ms.is_some()
        })
        .await;
        assert_eq!(b.broadcasts().await[0].row.text, None);

        a.shutdown().await;
        b.shutdown().await;
        c.shutdown().await;
    }

    /// Module E4 on one host, three real devices: a broadcast to a department reaches
    /// the people of that department and nobody else, a broadcast to chosen people
    /// reaches exactly those, and any employee may send either.
    #[tokio::test]
    async fn department_and_selected_broadcasts_reach_exactly_their_audience() {
        use crate::api::messaging::SendBroadcastRequest;
        let (da, db, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        // Admin is in IT; Newbie and Carol are in DEV.
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone knows everyone", 20, || async {
            b.users().await.len() == 3
                && c.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;
        let to_dept = |d: &str, text: &str| SendBroadcastRequest {
            audience: "departments".into(),
            departments: vec![d.into()],
            recipients: vec![],
            text: text.into(),
            files: vec![],
        };
        let ids = |list: Vec<crate::api::messaging::BroadcastView>| -> Vec<String> {
            list.iter()
                .map(|x| x.row.conversation_id.to_string())
                .collect()
        };

        // Requests that name nobody are refused before anything is stored.
        assert!(
            a.broadcast_send(to_dept("SALES", "x")).await.is_err(),
            "unknown department"
        );
        assert!(
            a.broadcast_send(to_dept("IT", "x")).await.is_err(),
            "only the sender is in IT"
        );
        let mut none = to_dept("DEV", "x");
        none.departments.clear();
        assert!(
            a.broadcast_send(none).await.is_err(),
            "no department chosen"
        );
        for bad in [vec!["QPL001"], vec!["QPL999"], vec![]] {
            let req = SendBroadcastRequest {
                audience: "selected".into(),
                departments: vec![],
                recipients: bad.iter().map(|x| x.to_string()).collect(),
                text: "x".into(),
                files: vec![],
            };
            assert!(a.broadcast_send(req).await.is_err(), "{bad:?}");
        }
        assert!(a
            .broadcast_send(SendBroadcastRequest {
                audience: "channel".into(),
                text: "x".into(),
                ..Default::default()
            })
            .await
            .is_err());
        assert!(a.broadcasts().await.is_empty());

        // The administrator, who is not in DEV, addresses DEV: both of its people.
        let dev = a
            .broadcast_send(to_dept("DEV", "Build freeze on Thursday"))
            .await
            .unwrap();
        until("B and C have the department broadcast", 10, || async {
            ids(b.broadcasts().await).contains(&dev) && ids(c.broadcasts().await).contains(&dev)
        })
        .await;
        let got = b.broadcasts().await.remove(0);
        assert_eq!(got.source, "department");
        assert_eq!(got.row.kind, "broadcast_dept");
        assert_eq!(got.row.audience, "departments");
        assert_eq!(got.row.departments, vec!["DEV"]);
        assert_eq!(got.row.recipient_count, 2);
        let note = b.notification_for(&dev).await.expect("a notification");
        assert_eq!(
            note.title,
            format!(
                "New department broadcast to {} from Admin",
                got.department_names.join(", ")
            )
        );
        assert_eq!(note.source, "department");
        assert_eq!(note.body, "Build freeze on Thursday");

        // Newbie, an ordinary employee, addresses a department that is not theirs:
        // allowed (decision D1), and Carol is not part of it.
        let it = b
            .broadcast_send(to_dept("IT", "Printer on floor 2 is down"))
            .await
            .unwrap();
        until("A has Newbie's broadcast", 10, || async {
            ids(a.broadcasts().await).contains(&it)
        })
        .await;
        // Newbie addresses their own department: the others in it, never themselves.
        let own = b
            .broadcast_send(to_dept("DEV", "Stand-up moved to 10:30"))
            .await
            .unwrap();
        until("Carol has it", 10, || async {
            ids(c.broadcasts().await).contains(&own)
        })
        .await;
        let st = b.broadcast_status(&own).await.unwrap();
        assert_eq!(
            st.recipients
                .iter()
                .map(|r| r.employee_id.as_str())
                .collect::<Vec<_>>(),
            vec!["QPL003"]
        );

        // Chosen people: Carol only. Naming yourself or someone twice changes nothing.
        let sel = a
            .broadcast_send(SendBroadcastRequest {
                audience: "selected".into(),
                departments: vec![],
                recipients: vec!["QPL003".into(), "QPL001".into(), " QPL003 ".into()],
                text: "Please see me at 4".into(),
                files: vec![],
            })
            .await
            .unwrap();
        until("Carol has the selected broadcast", 10, || async {
            ids(c.broadcasts().await).contains(&sel)
        })
        .await;
        let hers = c.broadcasts().await;
        let s = hers
            .iter()
            .find(|x| x.row.conversation_id.to_string() == sel)
            .unwrap();
        assert_eq!(s.source, "selected");
        assert_eq!(s.row.recipient_count, 1);
        assert_eq!(
            c.notification_for(&sel).await.unwrap().title,
            "New broadcast from Admin"
        );

        // Give anything misdirected time to arrive, then check who holds what.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (la, lb, lc) = (
            ids(a.broadcasts().await),
            ids(b.broadcasts().await),
            ids(c.broadcasts().await),
        );
        assert!(!lc.contains(&it), "Carol is not in IT");
        assert!(!la.contains(&own), "Admin is not in DEV");
        assert!(!lb.contains(&sel), "Newbie was not chosen");
        assert_eq!((la.len(), lb.len(), lc.len()), (3, 3, 3));
        // Not being addressed also means the text is not on that computer at all.
        assert!(c
            .search_messages("Printer", None, 10)
            .await
            .unwrap()
            .is_empty());
        assert!(b
            .search_messages("see me", None, 10)
            .await
            .unwrap()
            .is_empty());
        assert!(c.messages(&it, None, 10).await.unwrap().is_empty());

        a.shutdown().await;
        b.shutdown().await;
        c.shutdown().await;
    }

    /// Module E4b on one host, three real devices: creating a department channel
    /// needs a permission from the signed directory; the channel's members are the
    /// people of the department and change when an administrator moves someone.
    #[tokio::test]
    async fn department_channel_needs_permission_and_follows_the_directory() {
        use crate::api::messaging::CreateChannelRequest;
        let (da, db, dc) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        // Admin is in IT; Newbie and Carol are in DEV.
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to everyone", 20, || async {
            b.users().await.len() == 3
                && c.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;
        let req = |name: &str| CreateChannelRequest {
            department_id: "DEV".into(),
            name: name.into(),
            description: "Build and release talk".into(),
        };
        let channel = |list: Vec<crate::api::messaging::ConversationView>, id: &str| {
            list.into_iter()
                .find(|x| x.row.conversation_id.to_string() == id)
        };

        // Nobody has the permission yet, not even the administrator.
        assert!(!b.channel_can_create().await && !a.channel_can_create().await);
        let refused = b.channel_create(req("Releases")).await.unwrap_err();
        assert!(refused.to_string().contains("permission"), "{refused}");
        // Only an administrator can grant it.
        assert!(b.admin_set_channel_creator("QPL002", true).await.is_err());
        assert!(a.admin_set_channel_creator("QPL999", true).await.is_err());

        a.admin_set_channel_creator("QPL002", true).await.unwrap();
        a.admin_set_channel_creator("QPL002", true).await.unwrap(); // already granted
        assert_eq!(a.directory_view().await.channel_grants.len(), 1);
        until("Newbie's device has the permission", 10, || async {
            b.channel_can_create().await
        })
        .await;
        until("Carol's device knows about the grant", 10, || async {
            c.directory_view().await.channel_grants.len() == 1
        })
        .await;
        assert!(!c.channel_can_create().await, "the grant is Newbie's alone");
        assert!(b
            .channel_create(CreateChannelRequest {
                department_id: "SALES".into(),
                name: "x".into(),
                description: String::new(),
            })
            .await
            .is_err());

        let id = b.channel_create(req("Releases")).await.unwrap();
        until("Carol has the channel", 10, || async {
            channel(c.conversations().await, &id).is_some()
        })
        .await;
        let hers = channel(c.conversations().await, &id).unwrap();
        assert_eq!(hers.row.kind, "channel");
        assert_eq!(hers.source, "channel");
        assert_eq!(hers.display_title, "Releases");
        assert_eq!(hers.department_name.as_deref(), Some("DEV"));
        assert_eq!(hers.row.members, vec!["QPL002", "QPL003"]);
        assert!(hers.i_am_member);

        b.send_message(&id, "Release 2.4 is cut", None)
            .await
            .unwrap();
        until("Carol has the message", 10, || async {
            c.messages(&id, None, 10).await.unwrap().len() == 1
        })
        .await;
        let note = c.notification_for(&id).await.expect("a notification");
        assert_eq!(note.title, "New message in Releases");
        assert_eq!(note.body, "Newbie: Release 2.4 is cut");
        assert_eq!(note.source, "channel");
        c.send_message(&id, "Thanks", None).await.unwrap();
        until("Newbie has the answer", 10, || async {
            b.messages(&id, None, 10).await.unwrap().len() == 2
        })
        .await;
        // The administrator is in another department: no channel, no text.
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(channel(a.conversations().await, &id).is_none());
        assert!(a
            .search_messages("Release", None, 10)
            .await
            .unwrap()
            .is_empty());
        assert!(a.send_message(&id, "Hello?", None).await.is_err());

        // The administrator moves into DEV: the channel arrives with its history.
        let mut me = a
            .directory_view()
            .await
            .employees
            .into_iter()
            .find(|e| e.employee_id == "QPL001")
            .unwrap();
        me.department_id = "DEV".into();
        a.admin_upsert_employee(me).await.unwrap();
        until(
            "the administrator has the channel and its history",
            90,
            || async {
                channel(a.conversations().await, &id).is_some()
                    && a.messages(&id, None, 10).await.unwrap().len() == 2
            },
        )
        .await;
        assert_eq!(
            channel(b.conversations().await, &id).unwrap().row.members,
            vec!["QPL001", "QPL002", "QPL003"]
        );

        // Carol is moved out: she keeps what she has, gets nothing new, cannot post.
        let mut carol = a
            .directory_view()
            .await
            .employees
            .into_iter()
            .find(|e| e.employee_id == "QPL003")
            .unwrap();
        carol.department_id = "IT".into();
        a.admin_upsert_employee(carol).await.unwrap();
        until("Carol's device knows she left DEV", 10, || async {
            channel(c.conversations().await, &id).is_some_and(|x| !x.i_am_member)
        })
        .await;
        until("Newbie's device knows too", 10, || async {
            channel(b.conversations().await, &id).is_some_and(|x| x.row.members.len() == 2)
        })
        .await;
        b.send_message(&id, "After Carol left", None).await.unwrap();
        until("the administrator has the new message", 10, || async {
            a.messages(&id, None, 10).await.unwrap().len() == 3
        })
        .await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(c.messages(&id, None, 10).await.unwrap().len(), 2);
        assert!(c.send_message(&id, "Still here?", None).await.is_err());

        // Withdrawing the permission stops new channels and keeps the existing one.
        a.admin_set_channel_creator("QPL002", false).await.unwrap();
        until("Newbie's device lost the permission", 10, || async {
            !b.channel_can_create().await
        })
        .await;
        assert!(b.channel_create(req("Another")).await.is_err());
        let grants = a.directory_view().await.channel_grants;
        assert_eq!(grants.len(), 1, "the grant is kept, marked revoked");
        assert!(grants[0].revoked_ms.is_some());
        b.send_message(&id, "Still works", None).await.unwrap();
        until("the channel still works", 10, || async {
            a.messages(&id, None, 10).await.unwrap().len() == 4
        })
        .await;
        let audit = a.audit_recent(None, 50).await;
        for action in ["channel_creator_granted", "channel_creator_revoked"] {
            assert!(audit.iter().any(|r| r.action == action), "missing {action}");
        }

        a.shutdown().await;
        b.shutdown().await;
        c.shutdown().await;
    }

    /// Module E5 on one host, three real devices: a broadcast with four files, fetched
    /// at the same time and verified; only recipients can fetch; programs and scripts
    /// are refused; a damaged copy on the sender is detected and the file comes from
    /// another recipient.
    #[tokio::test]
    async fn broadcast_files_reach_recipients_only_and_are_verified() {
        use crate::api::messaging::SendBroadcastRequest;
        let (da, db, dc, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to everyone", 30, || async {
            b.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;
        let path = |name: &str| work.path().join(name).display().to_string();
        let write =
            |name: &str, bytes: &[u8]| std::fs::write(work.path().join(name), bytes).unwrap();
        let req = |audience: &str, to: &[&str], text: &str, files: &[&str]| SendBroadcastRequest {
            audience: audience.into(),
            departments: vec![],
            recipients: to.iter().map(|x| x.to_string()).collect(),
            text: text.into(),
            files: files.iter().map(|f| path(f)).collect(),
        };

        // Four files of different kinds, one of them a picture.
        let contents = [
            ("Audit checklist.txt", pattern(300_000, 1)),
            ("budget-2027.csv", pattern(180_000, 2)),
            ("minutes.pdf", {
                let mut v = b"%PDF-1.4\n".to_vec();
                v.extend(pattern(90_000, 3));
                v
            }),
        ];
        for (name, bytes) in &contents {
            write(name, bytes);
        }
        image::RgbImage::from_fn(640, 480, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 120])
        })
        .save(work.path().join("floor-plan.png"))
        .unwrap();
        let names = [
            "Audit checklist.txt",
            "budget-2027.csv",
            "minutes.pdf",
            "floor-plan.png",
        ];

        // Refused before anything is sent: programs and scripts (by name or by
        // content), more than ten files, a missing file, nothing at all.
        let mut mz = vec![b'M', b'Z'];
        mz.extend(pattern(4000, 1));
        write("setup.exe", &mz);
        write("notes.txt", &mz);
        write("deploy.ps1", b"Remove-Item C:\\ -Recurse");
        for bad in ["setup.exe", "notes.txt", "deploy.ps1"] {
            let err = a
                .broadcast_send(req("everyone", &[], "Please install", &[bad]))
                .await
                .unwrap_err()
                .to_string();
            assert!(err.contains("program or script"), "{bad}: {err}");
        }
        let eleven: Vec<String> = (0..11).map(|i| format!("f{i}.txt")).collect();
        for f in &eleven {
            write(f, f.as_bytes());
        }
        let eleven: Vec<&str> = eleven.iter().map(String::as_str).collect();
        assert!(a
            .broadcast_send(req("everyone", &[], "x", &eleven))
            .await
            .is_err());
        assert!(a
            .broadcast_send(req("everyone", &[], "x", &["missing.txt"]))
            .await
            .is_err());
        assert!(a
            .broadcast_send(req("everyone", &[], "  ", &[]))
            .await
            .is_err());
        assert!(a.broadcasts().await.is_empty());

        // To Newbie alone, four files and a text; the same file named twice counts once.
        let mut list = names.to_vec();
        list.push("budget-2027.csv");
        let id = a
            .broadcast_send(req(
                "selected",
                &["QPL002"],
                "Documents for the audit",
                &list,
            ))
            .await
            .unwrap();
        until("B has the broadcast with its files", 10, || async {
            b.broadcasts()
                .await
                .first()
                .is_some_and(|x| x.attachments.len() == 4)
        })
        .await;
        let got = b.broadcasts().await.remove(0);
        assert_eq!(got.row.text.as_deref(), Some("Documents for the audit"));
        let mut have: Vec<&str> = got.attachments.iter().map(|x| x.name.as_str()).collect();
        have.sort();
        let mut want = names.to_vec();
        want.sort();
        assert_eq!(have, want);
        // The sender holds all four from the start.
        assert!(a.broadcasts().await[0]
            .attachments
            .iter()
            .all(|x| x.state == "local"));
        // Nothing comes by itself: the picture waits for Accept like the documents,
        // with its preview already there.
        tokio::time::sleep(Duration::from_millis(1000)).await;
        for name in names {
            assert_eq!(attachment_of(&b, &id, name).await.unwrap().state, "remote");
        }
        let pic = attachment_of(&b, &id, "floor-plan.png").await.unwrap();
        assert!(pic.thumb.is_some());
        b.download_attachment(&id, &pic.attachment_id.to_hex())
            .await
            .unwrap();
        wait_state(&b, &id, "floor-plan.png", "local", 20).await;
        let pic = attachment_of(&b, &id, "floor-plan.png").await.unwrap();
        assert_eq!((pic.width, pic.height), (Some(640), Some(480)));
        assert!(pic.thumb.is_some());
        for (name, _) in &contents {
            assert_eq!(attachment_of(&b, &id, name).await.unwrap().state, "remote");
        }
        // All three asked for at once.
        for (name, _) in &contents {
            let file = attachment_of(&b, &id, name)
                .await
                .unwrap()
                .attachment_id
                .to_hex();
            b.download_attachment(&id, &file).await.unwrap();
        }
        for (name, bytes) in &contents {
            wait_state(&b, &id, name, "local", 30).await;
            let at = attachment_of(&b, &id, name)
                .await
                .unwrap()
                .local_path
                .unwrap();
            assert_eq!(&std::fs::read(at).unwrap(), bytes, "{name}");
        }
        assert!(b.transfers().is_empty());

        // Carol was not addressed: she has no broadcast, and knowing the ids of the
        // broadcast and of a file gets her nothing from the sender or from Newbie.
        assert!(c.broadcasts().await.is_empty());
        let csv = attachment_of(&b, &id, "budget-2027.csv").await.unwrap();
        for holder in [&a, &b] {
            let fetch = qtonz_files::FetchRequest {
                addr: format!("127.0.0.1:{}", holder.file_port_bound().await.unwrap())
                    .parse()
                    .unwrap(),
                expect_device: holder.device_id(),
                attachment_id: csv.attachment_id,
                conversation_id: qtonz_proto::ConversationId::parse(&id).unwrap(),
                name: "x".into(),
                expected_size: csv.size,
                cancel: tokio_util::sync::CancellationToken::new(),
            };
            match qtonz_files::fetch(&c.file_tls, &c.blobs, &fetch, |_, _| {}).await {
                Err(qtonz_files::FilesError::Refused(r)) => assert_eq!(r, "forbidden"),
                other => panic!("{other:?}"),
            }
        }

        // To everyone, files only. Newbie fetches; then the sender's copy is damaged
        // on disk (same size). Carol asks the sender first, sees that the bytes do
        // not match the broadcast, and gets the file from Newbie instead.
        let plan_bytes = pattern(400_000, 9);
        write("evacuation-plan.bin", &plan_bytes);
        let all = a
            .broadcast_send(req("everyone", &[], "", &["evacuation-plan.bin"]))
            .await
            .unwrap();
        wait_state(&b, &all, "evacuation-plan.bin", "remote", 10).await;
        wait_state(&c, &all, "evacuation-plan.bin", "remote", 10).await;
        assert_eq!(
            c.notification_for(&all).await.unwrap().title,
            "New company broadcast from Admin"
        );
        let plan = attachment_of(&b, &all, "evacuation-plan.bin")
            .await
            .unwrap();
        let plan_id = plan.attachment_id.to_hex();
        b.download_attachment(&all, &plan_id).await.unwrap();
        wait_state(&b, &all, "evacuation-plan.bin", "local", 20).await;
        let a_copy = attachment_of(&a, &all, "evacuation-plan.bin")
            .await
            .unwrap()
            .local_path
            .unwrap();
        let mut damaged = plan_bytes.clone();
        damaged[2000] ^= 0xFF;
        std::fs::write(&a_copy, &damaged).unwrap();
        c.download_attachment(&all, &plan_id).await.unwrap();
        wait_state(&c, &all, "evacuation-plan.bin", "local", 30).await;
        let c_copy = attachment_of(&c, &all, "evacuation-plan.bin")
            .await
            .unwrap()
            .local_path
            .unwrap();
        assert_eq!(std::fs::read(c_copy).unwrap(), plan_bytes);

        // Deleting the broadcast ends access to its files.
        a.delete_message(&id, &id).await.unwrap();
        until("the deletion reaches B", 10, || async {
            b.broadcasts()
                .await
                .iter()
                .any(|x| x.row.conversation_id.to_string() == id && x.attachments.is_empty())
        })
        .await;
        let fetch = qtonz_files::FetchRequest {
            addr: format!("127.0.0.1:{}", a.file_port_bound().await.unwrap())
                .parse()
                .unwrap(),
            expect_device: a.device_id(),
            attachment_id: csv.attachment_id,
            conversation_id: qtonz_proto::ConversationId::parse(&id).unwrap(),
            name: "x".into(),
            expected_size: csv.size,
            cancel: tokio_util::sync::CancellationToken::new(),
        };
        let again = qtonz_files::BlobStore::new(work.path().join("b-after-delete"));
        match qtonz_files::fetch(&b.file_tls, &again, &fetch, |_, _| {}).await {
            Err(qtonz_files::FilesError::Refused(r)) => assert_eq!(r, "not_found"),
            other => panic!("{other:?}"),
        }

        for core in [a, b, c] {
            core.shutdown().await;
        }
    }

    /// Module E6 on one host, two real devices: a reaction to my message becomes one
    /// notification with who, what and where; reading it, switching the preference
    /// off, Do not disturb and a muted conversation behave as documented.
    #[tokio::test]
    async fn reaction_notifications_history_preferences_and_toast() {
        let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let mut events = a.bus().subscribe();
        let dm = a.open_dm("QPL002").await.unwrap();
        let hello = a
            .send_message(&dm, "Release 2.4 is out", None)
            .await
            .unwrap();
        until("B has the message", 10, || async {
            b.messages(&dm, None, 10).await.unwrap().len() == 1
        })
        .await;
        assert!(a.notifications().await.is_empty());
        assert_eq!(a.notifications_unread().await, 0);
        assert!(a.reaction_toast().await.is_none());

        b.react(&dm, &hello, "🔥", false).await.unwrap();
        until("A is told", 10, || async {
            a.notifications_unread().await == 1
        })
        .await;
        // The UI is told once, with the count and that a sound is due.
        let mut seen = None;
        while let Ok(ev) = events.try_recv() {
            if let CoreEvent::NotificationsChanged { unread, new, sound } = ev {
                assert!(seen.is_none(), "one event for one reaction");
                seen = Some((unread, new, sound));
            }
        }
        assert_eq!(seen, Some((1, 1, true)));
        let list = a.notifications().await;
        assert_eq!(list.len(), 1);
        let n = &list[0];
        assert_eq!(n.row.kind, "reaction");
        assert_eq!(n.row.actor.as_deref(), Some("QPL002"));
        assert_eq!(n.actor_name, "Newbie");
        assert_eq!(n.row.emoji.as_deref(), Some("🔥"));
        assert_eq!(n.source, "direct");
        assert_eq!(n.place, "Newbie");
        assert_eq!(n.excerpt.as_deref(), Some("Release 2.4 is out"));
        assert_eq!(n.row.message_id.map(|m| m.to_string()), Some(hello.clone()));
        assert!(!n.row.is_read);
        let toast = a.reaction_toast().await.expect("a desktop notification");
        assert_eq!(toast.title, "Newbie reacted 🔥 to your message");
        assert_eq!(toast.body, "Release 2.4 is out");
        // The one who reacted has nothing, and neither has A for A's own reaction.
        assert!(b.notifications().await.is_empty());
        a.react(&dm, &hello, "👍", false).await.unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(a.notifications().await.len(), 1);

        // Quiet when asked to be: Do not disturb, a muted conversation, the preference.
        a.set_presence("dnd").await.unwrap();
        assert!(a.reaction_toast().await.is_none());
        a.set_presence("online").await.unwrap();
        a.set_conversation_muted(&dm, true).await.unwrap();
        assert!(a.reaction_toast().await.is_none());
        a.set_conversation_muted(&dm, false).await.unwrap();
        assert!(a.reaction_toast().await.is_some());
        let mut cfg = a.config().await;
        cfg.ui.reaction_notifications = false;
        a.update_config(cfg.clone()).await.unwrap();
        assert_eq!(a.notifications_unread().await, 0, "the bell stays quiet");
        assert!(a.reaction_toast().await.is_none());
        assert_eq!(
            a.notifications().await.len(),
            1,
            "the history still lists it"
        );
        // B changes the reaction: a person has one on a message, so the entry
        // there is shows the new emoji, and there is still one entry.
        b.react(&dm, &hello, "😢", false).await.unwrap();
        until("the changed reaction is recorded", 10, || async {
            a.notifications().await[0].row.emoji.as_deref() == Some("😢")
        })
        .await;
        assert_eq!(a.notifications().await.len(), 1);
        while let Ok(ev) = events.try_recv() {
            if let CoreEvent::NotificationsChanged { unread, new, sound } = ev {
                assert_eq!(
                    (unread, new, sound),
                    (0, 0, false),
                    "nothing announced while off"
                );
            }
        }
        cfg.ui.reaction_notifications = true;
        cfg.ui.notification_sound = false;
        a.update_config(cfg).await.unwrap();
        assert_eq!(a.notifications_unread().await, 1);
        // The popup and the history say the same: the reaction as it is now.
        assert_eq!(
            a.reaction_toast().await.unwrap().title,
            "Newbie reacted 😢 to your message",
        );
        // The message itself shows one reaction of Newbie (and A's own), on both.
        for core in [&a, &b] {
            let m = core.messages(&dm, None, 10).await.unwrap().remove(0);
            let mut shown: Vec<(String, String)> = m
                .reactions
                .into_iter()
                .map(|r| (r.employee_id, r.emoji))
                .collect();
            shown.sort();
            assert_eq!(
                shown,
                vec![
                    ("QPL001".to_string(), "👍".to_string()),
                    ("QPL002".to_string(), "😢".to_string())
                ]
            );
        }

        // Reading it.
        let newest = a.notifications().await[0].row.id;
        a.notifications_mark_read(Some(newest)).await.unwrap();
        assert_eq!(a.notifications_unread().await, 0);
        assert!(a.reaction_toast().await.is_none());
        // Changed once more after it was read: corrected, and not announced again.
        b.react(&dm, &hello, "🔥", false).await.unwrap();
        until("the entry shows the fire again", 10, || async {
            a.notifications().await[0].row.emoji.as_deref() == Some("🔥")
        })
        .await;
        assert_eq!(a.notifications().await.len(), 1);
        assert_eq!(a.notifications_unread().await, 0);
        assert!(a.reaction_toast().await.is_none());
        a.notifications_mark_read(None).await.unwrap();
        assert_eq!(a.notifications_unread().await, 0);

        // A reaction to a broadcast I sent, with the sound switched off.
        while events.try_recv().is_ok() {}
        let bc = a
            .broadcast_everyone("Office closed on Friday")
            .await
            .unwrap();
        until("B has the broadcast", 10, || async {
            b.broadcasts().await.len() == 1
        })
        .await;
        b.react(&bc, &bc, "👍", false).await.unwrap();
        until("A is told about the broadcast reaction", 10, || async {
            a.notifications_unread().await == 1
        })
        .await;
        let n = a.notifications().await.remove(0);
        assert_eq!(
            (n.source.as_str(), n.place.as_str()),
            ("everyone", "Broadcast")
        );
        assert_eq!(
            a.reaction_toast().await.unwrap().title,
            "Newbie reacted 👍 to your broadcast"
        );
        let mut sounds = vec![];
        while let Ok(ev) = events.try_recv() {
            if let CoreEvent::NotificationsChanged { new, sound, .. } = ev {
                sounds.push((new, sound));
            }
        }
        assert_eq!(sounds, vec![(1, false)]);

        // The message is deleted: the notification stays, without quoting it.
        a.delete_message(&dm, &hello).await.unwrap();
        let old = a
            .notifications()
            .await
            .into_iter()
            .find(|n| n.row.emoji.as_deref() == Some("🔥"))
            .unwrap();
        assert!(old.row.message_deleted && old.excerpt.is_none());

        // Notifications survive a restart; they are this device's own record.
        let paths = a.paths.clone();
        a.shutdown().await;
        drop(a);
        let a = AppCore::start(paths).await.unwrap();
        assert_eq!(a.notifications().await.len(), 2);
        assert_eq!(a.notifications_unread().await, 1);
        a.shutdown().await;
        b.shutdown().await;
    }

    /// Round H, stage 10, on one host with two real devices: a person has one
    /// reaction on a message. Another emoji takes the place of the one before, the
    /// same emoji again takes it back, and what an older build would show is the
    /// same single reaction, because the earlier one is taken back explicitly.
    #[tokio::test]
    async fn a_person_has_one_reaction_on_a_message() {
        use qtonz_proto::events::{EventKind, Reaction};
        use qtonz_store::repo::messages as messages_repo;
        let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let dm = a.open_dm("QPL002").await.unwrap();
        let hello = a
            .send_message(&dm, "Release 2.5 is out", None)
            .await
            .unwrap();
        wait_texts(&b, &dm, &["Release 2.5 is out"], 15).await;
        // (employee, emoji) of every reaction shown on the message, sorted.
        let shown = |core: Arc<AppCore>, conv: String, id: String| async move {
            let mut v: Vec<(String, String)> = core
                .messages(&conv, None, 50)
                .await
                .unwrap()
                .into_iter()
                .find(|m| m.message_id.to_string() == id)
                .map(|m| m.reactions)
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r.employee_id, r.emoji))
                .collect();
            v.sort();
            v
        };
        // What a build from before the rule shows: every emoji not taken back.
        let rows = |core: Arc<AppCore>, id: String, who: &'static str| async move {
            let id = qtonz_proto::EventId::parse(&id).unwrap();
            core.store
                .run(move |c| messages_repo::reactions_given(c, &id, who))
                .await
                .unwrap()
        };
        let one = |emoji: &str| vec![("QPL002".to_string(), emoji.to_string())];
        let kinds = |core: Arc<AppCore>, conv: String| async move {
            core.dump_events(&conv)
                .await
                .unwrap()
                .into_iter()
                .map(|e| e.kind)
                .collect::<Vec<_>>()
        };

        // The first reaction: one event.
        b.react(&dm, &hello, "👍", false).await.unwrap();
        assert_eq!(shown(b.clone(), dm.clone(), hello.clone()).await, one("👍"));
        until("A sees the thumbs-up", 10, || async {
            shown(a.clone(), dm.clone(), hello.clone()).await == one("👍")
        })
        .await;
        let before = kinds(b.clone(), dm.clone()).await;

        // Another emoji takes its place, at once on B and then on A.
        b.react(&dm, &hello, "❤️", false).await.unwrap();
        assert_eq!(shown(b.clone(), dm.clone(), hello.clone()).await, one("❤️"));
        until("A sees the heart alone", 10, || async {
            shown(a.clone(), dm.clone(), hello.clone()).await == one("❤️")
        })
        .await;
        // Two events were written for it: the old one taken back, then the new one.
        let after = kinds(b.clone(), dm.clone()).await;
        assert_eq!(
            after[before.len()..],
            ["ReactionRemoved".to_string(), "ReactionAdded".to_string()]
        );
        for core in [&a, &b] {
            assert_eq!(
                rows(core.clone(), hello.clone(), "QPL002").await,
                vec!["❤️".to_string()],
                "an older build shows the same"
            );
        }
        // A was told once, and the entry shows the reaction as it is now.
        let told = a.notifications().await;
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].row.emoji.as_deref(), Some("❤️"));

        // The same emoji again takes it back.
        b.react(&dm, &hello, "❤️", true).await.unwrap();
        assert!(shown(b.clone(), dm.clone(), hello.clone()).await.is_empty());
        until("A sees no reaction", 10, || async {
            shown(a.clone(), dm.clone(), hello.clone()).await.is_empty()
        })
        .await;

        // A build from before the rule on B: two emojis with no removal between.
        let conv = AppCore::parse_conv(&dm).unwrap();
        let id = AppCore::parse_msg(&hello).unwrap();
        for emoji in ["🔥", "🎉"] {
            b.author(
                conv,
                EventKind::ReactionAdded,
                qtonz_proto::cbor::encode(&Reaction {
                    message_id: id,
                    emoji: emoji.into(),
                })
                .unwrap(),
            )
            .await
            .unwrap();
        }
        // Both devices show the later one alone, though both rows stand.
        assert_eq!(shown(b.clone(), dm.clone(), hello.clone()).await, one("🎉"));
        until("A shows the later one alone", 10, || async {
            shown(a.clone(), dm.clone(), hello.clone()).await == one("🎉")
        })
        .await;
        assert_eq!(rows(a.clone(), hello.clone(), "QPL002").await.len(), 2);
        // Choosing the one hidden behind it makes it the only one, in the rows too.
        b.react(&dm, &hello, "🔥", false).await.unwrap();
        until("A shows the fire alone", 10, || async {
            shown(a.clone(), dm.clone(), hello.clone()).await == one("🔥")
                && rows(a.clone(), hello.clone(), "QPL002").await == vec!["🔥".to_string()]
        })
        .await;
        // Two again, and the one shown is taken back: the other does not come forward.
        b.author(
            conv,
            EventKind::ReactionAdded,
            qtonz_proto::cbor::encode(&Reaction {
                message_id: id,
                emoji: "🎉".into(),
            })
            .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(shown(b.clone(), dm.clone(), hello.clone()).await, one("🎉"));
        b.react(&dm, &hello, "🎉", true).await.unwrap();
        assert!(shown(b.clone(), dm.clone(), hello.clone()).await.is_empty());
        until("A shows none, and no row is left standing", 10, || async {
            shown(a.clone(), dm.clone(), hello.clone()).await.is_empty()
                && rows(a.clone(), hello.clone(), "QPL002").await.is_empty()
        })
        .await;
        assert_eq!(a.notifications().await.len(), 1, "still one entry about B");

        // Each person has their own: A's reaction does not touch B's.
        b.react(&dm, &hello, "👍", false).await.unwrap();
        a.react(&dm, &hello, "👍", false).await.unwrap();
        a.react(&dm, &hello, "😂", false).await.unwrap();
        let both = vec![
            ("QPL001".to_string(), "😂".to_string()),
            ("QPL002".to_string(), "👍".to_string()),
        ];
        for core in [&a, &b] {
            until("both show one each", 10, || async {
                shown(core.clone(), dm.clone(), hello.clone()).await == both
            })
            .await;
        }

        // The same in Notes to Self and on a broadcast.
        let notes = a.notes_open().await.unwrap();
        let note = a.send_message(&notes, "buy stamps", None).await.unwrap();
        a.react(&notes, &note, "👍", false).await.unwrap();
        a.react(&notes, &note, "🙏", false).await.unwrap();
        assert_eq!(
            shown(a.clone(), notes.clone(), note.clone()).await,
            vec![("QPL001".to_string(), "🙏".to_string())]
        );
        let bc = a.broadcast_everyone("Fire drill at noon").await.unwrap();
        until("B has the broadcast", 10, || async {
            b.broadcasts().await.len() == 1
        })
        .await;
        b.react(&bc, &bc, "👍", false).await.unwrap();
        b.react(&bc, &bc, "😮", false).await.unwrap();
        until("A sees one reaction on the broadcast", 10, || async {
            let r = a.broadcast_status(&bc).await.unwrap().broadcast.reactions;
            r.len() == 1 && r[0].emoji == "😮" && r[0].employee_id == "QPL002"
        })
        .await;
        assert_eq!(b.broadcasts().await[0].reactions.len(), 1);

        // After a restart the same picture.
        let paths = a.paths.clone();
        a.shutdown().await;
        drop(a);
        let a = AppCore::start(paths).await.unwrap();
        assert_eq!(shown(a.clone(), dm.clone(), hello.clone()).await, both);
        a.shutdown().await;
        b.shutdown().await;
    }

    /// Round H, stage 10, on one host with three real devices: removing a broadcast
    /// from this computer, clearing them all, and the automatic clearing after
    /// twelve hours are this computer's own affair. Nothing is sent, the others
    /// keep theirs, nothing comes back, and nothing unread is cleared by itself.
    #[tokio::test]
    async fn clearing_broadcasts_is_local_and_never_takes_an_unread_one_by_itself() {
        use crate::api::messaging::SendBroadcastRequest;
        const HOUR: i64 = 60 * 60 * 1000;
        let (da, db, dc, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to everyone", 30, || async {
            b.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;
        // The broadcasts in a device's list, by id, sorted.
        let listed = |core: Arc<AppCore>| async move {
            let mut v: Vec<String> = core
                .broadcasts()
                .await
                .into_iter()
                .map(|x| x.row.conversation_id.to_string())
                .collect();
            v.sort();
            v
        };
        // What the rail and the task bar count: received and not read.
        let unread = |core: Arc<AppCore>| async move {
            core.broadcasts()
                .await
                .iter()
                .filter(|x| !x.mine && x.row.unread_count > 0)
                .count()
        };
        let events = |core: Arc<AppCore>, id: String| async move {
            core.dump_events(&id).await.unwrap().len()
        };
        let sorted = |ids: &[&String]| {
            let mut v: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
            v.sort();
            v
        };

        // Three broadcasts from Admin; the first carries a file.
        std::fs::write(work.path().join("rota.txt"), pattern(20_000, 4)).unwrap();
        let x1 = a
            .broadcast_send(SendBroadcastRequest {
                audience: "everyone".into(),
                departments: vec![],
                recipients: vec![],
                text: "The new rota".into(),
                files: vec![work.path().join("rota.txt").display().to_string()],
            })
            .await
            .unwrap();
        let x2 = a
            .broadcast_everyone("Office closed on Friday")
            .await
            .unwrap();
        let x3 = a.broadcast_everyone("Fire drill at noon").await.unwrap();
        let all = sorted(&[&x1, &x2, &x3]);
        for core in [&a, &b, &c] {
            until("everybody has all three", 15, || async {
                listed(core.clone()).await == all
            })
            .await;
        }
        assert_eq!(unread(b.clone()).await, 3);
        assert_eq!(unread(a.clone()).await, 0);
        // B accepts the file: it is in Received Files.
        let file = attachment_of(&b, &x1, "rota.txt").await.unwrap();
        b.download_attachment(&x1, &file.attachment_id.to_hex())
            .await
            .unwrap();
        wait_state(&b, &x1, "rota.txt", "local", 20).await;
        until("the copy is in Received Files", 10, || async {
            b.received_files()
                .await
                .first()
                .is_some_and(|f| f.attachment.received_path.is_some())
        })
        .await;
        let copy = b.received_files().await[0]
            .attachment
            .received_path
            .clone()
            .unwrap();
        assert!(std::path::Path::new(&copy).is_file());

        /* ---- automatic clearing ---- */
        let now = qtonz_store::now_ms();
        // Off unless the user says so: nothing goes, however old.
        assert!(!b.config().await.ui.broadcast_auto_clear);
        assert_eq!(b.broadcasts_auto_clear_at(now + 100 * HOUR, true).await, 0);
        assert_eq!(listed(b.clone()).await, all);
        // It is a personal preference: saved without an administrator session.
        let stored = b.config().await;
        let mut prefs = stored.clone();
        prefs.ui.broadcast_auto_clear = true;
        let merged = crate::lock::merge_unprivileged(&stored, &crate::lock::redact_config(prefs))
            .expect("a personal preference");
        assert!(merged.ui.broadcast_auto_clear);
        b.update_config(merged).await.unwrap();
        // On: nothing unread is ever taken, and nothing younger than twelve hours.
        assert_eq!(
            listed(b.clone()).await,
            all,
            "loading the list takes nothing yet"
        );
        assert_eq!(b.broadcasts_auto_clear_at(now + 100 * HOUR, true).await, 0);
        b.mark_read(&x1).await.unwrap();
        until("A knows that B has read the first", 10, || async {
            a.broadcast_status(&x1)
                .await
                .unwrap()
                .broadcast
                .row
                .read_count
                == 1
        })
        .await;
        assert_eq!(unread(b.clone()).await, 2);
        assert_eq!(b.broadcasts_auto_clear_at(now + 11 * HOUR, true).await, 0);
        let (log_b, queued) = (
            events(b.clone(), x1.clone()).await,
            b.network_status().await.pending_messages,
        );
        let mut seen = b.bus().subscribe();
        assert_eq!(b.broadcasts_auto_clear_at(now + 13 * HOUR, true).await, 1);
        assert_eq!(listed(b.clone()).await, sorted(&[&x2, &x3]));
        assert_eq!(
            unread(b.clone()).await,
            2,
            "the unread ones are still there"
        );
        // The interface is told, so the list and the counts follow.
        let mut told = false;
        while let Ok(ev) = seen.try_recv() {
            told |= matches!(ev, CoreEvent::MessagesChanged { .. });
        }
        assert!(told);
        // Nothing was sent and nothing left the log; the others have all three.
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(events(b.clone(), x1.clone()).await, log_b);
        assert_eq!(b.network_status().await.pending_messages, queued);
        assert_eq!(listed(a.clone()).await, all);
        assert_eq!(listed(c.clone()).await, all);
        assert_eq!(
            a.broadcast_status(&x1)
                .await
                .unwrap()
                .broadcast
                .row
                .read_count,
            1
        );
        // The file it brought stays in Received Files, and on disk.
        let files = b.received_files().await;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].attachment.name, "rota.txt");
        assert!(std::path::Path::new(&copy).is_file());
        // A second look removes nothing more.
        assert_eq!(b.broadcasts_auto_clear_at(now + 13 * HOUR, true).await, 0);

        /* ---- remove one ---- */
        // An unread one can be removed by hand; the count drops with it.
        b.broadcast_remove(&x2).await.unwrap();
        assert_eq!(listed(b.clone()).await, vec![x3.clone()]);
        assert_eq!(unread(b.clone()).await, 1);
        assert!(b.broadcast_remove(&x2).await.is_err(), "already removed");
        let dm = b.open_dm("QPL001").await.unwrap();
        assert!(b.broadcast_remove(&dm).await.is_err(), "not a broadcast");
        assert!(b.broadcast_status(&x2).await.is_ok(), "still stored");

        // It survives a restart, and reconnecting brings nothing back.
        let paths = b.paths.clone();
        b.shutdown().await;
        drop(b);
        let b = AppCore::start(paths).await.unwrap();
        assert!(b.config().await.ui.broadcast_auto_clear);
        assert_eq!(listed(b.clone()).await, vec![x3.clone()]);
        until("B is connected again", 20, || async {
            b.connected_peers().await.len() == 2
        })
        .await;
        // Something new in a removed broadcast arrives (Carol reacts to it), the
        // devices exchange what they hold: it stays removed.
        c.react(&x2, &x2, "👍", false).await.unwrap();
        let log_x2 = events(c.clone(), x2.clone()).await;
        until("Carol's reaction reaches B's log", 15, || async {
            events(b.clone(), x2.clone()).await == log_x2
        })
        .await;
        for peer in b.peers.connected().await {
            b.send_offer(peer.device_id()).await;
        }
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(listed(b.clone()).await, vec![x3.clone()]);
        assert_eq!(unread(b.clone()).await, 1);
        assert_eq!(listed(c.clone()).await, all);

        /* ---- clear all ---- */
        assert_eq!(unread(c.clone()).await, 3);
        let log_c = events(c.clone(), x3.clone()).await;
        assert_eq!(c.broadcasts_clear().await.unwrap(), 3);
        assert!(listed(c.clone()).await.is_empty());
        assert_eq!(unread(c.clone()).await, 0);
        assert_eq!(
            c.broadcasts_clear().await.unwrap(),
            0,
            "nothing left to clear"
        );
        assert_eq!(events(c.clone(), x3.clone()).await, log_c);
        assert_eq!(listed(a.clone()).await, all, "the sender has them");
        assert_eq!(listed(b.clone()).await, vec![x3.clone()]);
        // A new broadcast arrives as usual.
        let x4 = a.broadcast_everyone("Lift is repaired").await.unwrap();
        until("Carol has the new one alone", 10, || async {
            listed(c.clone()).await == vec![x4.clone()]
        })
        .await;
        until("B has it beside the one it kept", 10, || async {
            listed(b.clone()).await == sorted(&[&x3, &x4])
        })
        .await;

        /* ---- one's own, and what refers to a removed broadcast ---- */
        // Sent broadcasts are cleared by the time they were sent; the recipients keep theirs.
        let mut cfg = a.config().await;
        cfg.ui.broadcast_auto_clear = true;
        a.update_config(cfg).await.unwrap();
        assert_eq!(a.broadcasts_auto_clear_at(now + 11 * HOUR, true).await, 0);
        assert_eq!(
            a.broadcasts_auto_clear_at(qtonz_store::now_ms() + 13 * HOUR, true)
                .await,
            4
        );
        assert!(listed(a.clone()).await.is_empty());
        assert_eq!(listed(b.clone()).await, sorted(&[&x3, &x4]));
        // Somebody reacts to one of them: A is told, the entry says that the
        // broadcast is no longer here, and nothing comes back.
        b.react(&x3, &x3, "👍", false).await.unwrap();
        let about = |core: Arc<AppCore>, id: String| async move {
            core.notifications()
                .await
                .into_iter()
                .find(|n| n.row.message_id.map(|m| m.to_string()) == Some(id.clone()))
        };
        until("A is told about the reaction", 10, || async {
            about(a.clone(), x3.clone()).await.is_some()
        })
        .await;
        let n = about(a.clone(), x3.clone()).await.unwrap();
        assert!(n.row.message_hidden && !n.row.is_read);
        assert_eq!(n.place, "Broadcast");
        assert!(a.reaction_toast().await.is_some());
        assert!(listed(a.clone()).await.is_empty());
        assert!(a.broadcast_status(&x3).await.is_ok(), "still stored");

        a.shutdown().await;
        b.shutdown().await;
        c.shutdown().await;
    }

    /// Module E8 on one host, three real devices: deleting for me stays on one
    /// device; deleting for everyone removes the text and the files on every device
    /// as it arrives, reports who has confirmed and who has not, and reaches a device
    /// that was off; a deletion by someone who may not delete is refused.
    #[tokio::test]
    async fn deletion_for_me_for_everyone_files_and_status() {
        use crate::api::messaging::CreateGroupRequest;
        let (da, db, dc, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to everyone", 30, || async {
            b.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;
        let gid = a
            .create_group(CreateGroupRequest {
                name: "Payroll".into(),
                description: String::new(),
                members: vec!["QPL002".into(), "QPL003".into()],
                permissions: None,
            })
            .await
            .unwrap();
        let note = a
            .send_message(&gid, "Meeting moved to 3 pm", None)
            .await
            .unwrap();
        let sheet = work.path().join("salaries.bin");
        let sheet_bytes = pattern(200_000, 5);
        std::fs::write(&sheet, &sheet_bytes).unwrap();
        let file_msg = a
            .send_file(
                &gid,
                &sheet.display().to_string(),
                "Sent to the wrong group",
            )
            .await
            .unwrap();
        for core in [&b, &c] {
            wait_state(core, &gid, "salaries.bin", "remote", 15).await;
        }
        let file_id = attachment_of(&b, &gid, "salaries.bin")
            .await
            .unwrap()
            .attachment_id
            .to_hex();
        b.download_attachment(&file_msg, &file_id).await.unwrap();
        wait_state(&b, &gid, "salaries.bin", "local", 20).await;
        let on_a = std::path::PathBuf::from(
            attachment_of(&a, &gid, "salaries.bin")
                .await
                .unwrap()
                .local_path
                .unwrap(),
        );
        let on_b = std::path::PathBuf::from(
            attachment_of(&b, &gid, "salaries.bin")
                .await
                .unwrap()
                .local_path
                .unwrap(),
        );
        assert!(on_a.exists() && on_b.exists());
        let texts = |core: Arc<AppCore>, id: String| async move {
            core.messages(&id, None, 50)
                .await
                .unwrap()
                .into_iter()
                .map(|m| m.text.unwrap_or_else(|| "(deleted)".into()))
                .collect::<Vec<_>>()
        };

        // Delete for me, on Newbie's device: gone there, untouched elsewhere.
        b.delete_message_for_me(&note).await.unwrap();
        assert_eq!(
            texts(b.clone(), gid.clone()).await,
            vec!["Sent to the wrong group"]
        );
        assert!(b
            .search_messages("Meeting", None, 10)
            .await
            .unwrap()
            .is_empty());
        assert!(
            b.deletion_status(&note).await.unwrap().is_none(),
            "nothing was deleted for everyone"
        );
        tokio::time::sleep(Duration::from_millis(800)).await;
        for core in [&a, &c] {
            assert_eq!(
                texts(core.clone(), gid.clone()).await[0],
                "Meeting moved to 3 pm"
            );
        }
        assert!(b
            .delete_message_for_me(&uuid::Uuid::now_v7().to_string())
            .await
            .is_err());

        // Carol may not delete Admin's message for everyone.
        assert!(c.delete_message(&gid, &file_msg).await.is_err());
        assert!(a.deletion_status(&file_msg).await.unwrap().is_none());

        // Carol's computer goes off; then Admin deletes the file message for everyone.
        let carol_paths = c.paths.clone();
        c.shutdown().await;
        drop(c);
        until("A sees Carol gone", 10, || async {
            a.connected_peers().await.len() == 1
        })
        .await;
        a.delete_message(&gid, &file_msg).await.unwrap();
        // On Admin's device the text and the file are gone at once.
        assert_eq!(texts(a.clone(), gid.clone()).await[1], "(deleted)");
        assert!(!on_a.exists(), "the sender's copy of the file is removed");
        // Newbie's device removes both when the deletion arrives, and confirms.
        until("the deletion reaches B", 10, || async {
            texts(b.clone(), gid.clone()).await == vec!["(deleted)"] && !on_b.exists()
        })
        .await;
        until("A has B's confirmation", 10, || async {
            a.deletion_status(&file_msg)
                .await
                .unwrap()
                .unwrap()
                .confirmed
                == 1
        })
        .await;
        let st = a.deletion_status(&file_msg).await.unwrap().unwrap();
        assert!(st.issued_here);
        assert_eq!(
            (st.kind.as_str(), st.deleted_by_name.as_str()),
            ("author", "Admin")
        );
        assert_eq!(st.targets.len(), 2);
        let of = |st: &crate::api::messaging::DeletionStatus, emp: &str| {
            st.targets
                .iter()
                .find(|t| t.employee_id == emp)
                .cloned()
                .unwrap()
        };
        assert!(of(&st, "QPL002").confirmed_ms.is_some() && of(&st, "QPL002").connected);
        // Carol's computer is off: not confirmed, and said so.
        assert_eq!(of(&st, "QPL003").confirmed_ms, None);
        assert!(!of(&st, "QPL003").connected);
        assert_eq!(of(&st, "QPL003").device_name, "third-pc");
        let row = a.messages(&gid, None, 10).await.unwrap().pop().unwrap();
        assert_eq!((row.deletion_targets, row.deletion_confirmed), (2, 1));
        // Newbie's device knows of the deletion and claims nothing about the others.
        let theirs = b.deletion_status(&file_msg).await.unwrap().unwrap();
        assert!(!theirs.issued_here && theirs.targets.is_empty());
        assert_eq!(theirs.deleted_by_name, "Admin");
        let row = b.messages(&gid, None, 10).await.unwrap().pop().unwrap();
        assert_eq!((row.deletion_targets, row.deletion_confirmed), (0, 0));
        assert!(
            a.network_status().await.pending_messages >= 1,
            "queued for Carol"
        );

        // Carol's computer comes back: the deletion arrives and is confirmed.
        let c = AppCore::start(carol_paths).await.unwrap();
        until("the deletion reaches Carol", 30, || async {
            texts(c.clone(), gid.clone())
                .await
                .last()
                .map(String::as_str)
                == Some("(deleted)")
        })
        .await;
        until("A has Carol's confirmation", 15, || async {
            a.deletion_status(&file_msg)
                .await
                .unwrap()
                .unwrap()
                .confirmed
                == 2
        })
        .await;
        assert_eq!(
            c.messages(&gid, None, 10).await.unwrap().len(),
            2,
            "history is kept"
        );
        // Nobody can fetch the file any more, from anyone.
        assert!(attachment_of(&c, &gid, "salaries.bin").await.is_none());

        for core in [a, b, c] {
            core.shutdown().await;
        }
    }

    /* --------------------------------- message and chat actions (round H, 4) */

    /// Forwarding on one host with three devices: the forward reaches the target
    /// naming the original author, a file that is not on the forwarder's device is
    /// left out and said so, one that is can be downloaded from the forwarder by
    /// someone who was never in the original conversation, a forward of a forward
    /// keeps the first author, and a conversation one may not post in refuses.
    #[tokio::test]
    async fn a_forward_names_the_first_author_and_carries_the_file() {
        use crate::api::messaging::{CreateGroupRequest, GroupPermissionsView};
        let (da, db, dc, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to everyone", 30, || async {
            b.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;
        let forwards = |core: Arc<AppCore>, conv: String| async move {
            core.messages(&conv, None, 50)
                .await
                .unwrap()
                .into_iter()
                .filter(|m| m.forwarded_from_employee.is_some())
                .collect::<Vec<_>>()
        };

        // Carol writes to Newbie, with a file. Admin is not in that conversation.
        let cb = c.open_dm("QPL002").await.unwrap();
        let sheet = work.path().join("sheet.bin");
        let sheet_bytes = pattern(150_000, 9);
        std::fs::write(&sheet, &sheet_bytes).unwrap();
        let file_msg = c
            .send_file(&cb, &sheet.display().to_string(), "Quarter numbers")
            .await
            .unwrap();
        let note = c
            .send_message(&cb, "Keep this to yourself", None)
            .await
            .unwrap();
        wait_state(&b, &cb, "sheet.bin", "remote", 15).await;
        wait_texts(&b, &cb, &["Quarter numbers", "Keep this to yourself"], 15).await;
        assert!(a.messages(&cb, None, 10).await.unwrap().is_empty());
        let ab = b.open_dm("QPL001").await.unwrap();

        // Newbie has not downloaded the file: the text goes, the file is named as
        // left out.
        let out = b
            .forward_message(&file_msg, std::slice::from_ref(&ab))
            .await
            .unwrap();
        assert_eq!(out.sent.len(), 1);
        assert!(out.failed.is_empty());
        assert_eq!(out.skipped_files, vec!["sheet.bin".to_string()]);
        until("the forward reaches A", 15, || async {
            forwards(a.clone(), ab.clone()).await.len() == 1
        })
        .await;
        let got = forwards(a.clone(), ab.clone()).await.remove(0);
        assert_eq!(got.message_id.to_string(), out.sent[0].message_id);
        assert_eq!(got.sender_employee, "QPL002", "the forwarder sent it");
        assert_eq!(got.text.as_deref(), Some("Quarter numbers"));
        assert_eq!(got.forwarded_from_employee.as_deref(), Some("QPL003"));
        assert_eq!(got.forwarded_from_name.as_deref(), Some("Carol"));
        assert!(got.attachments.is_empty() && got.reply_to.is_none());

        // With the file on Newbie's device it travels with the forward, and Admin
        // downloads it from Newbie.
        let file_id = attachment_of(&b, &cb, "sheet.bin")
            .await
            .unwrap()
            .attachment_id
            .to_hex();
        b.download_attachment(&file_msg, &file_id).await.unwrap();
        wait_state(&b, &cb, "sheet.bin", "local", 20).await;
        let out = b
            .forward_message(&file_msg, std::slice::from_ref(&ab))
            .await
            .unwrap();
        assert!(out.skipped_files.is_empty() && out.failed.is_empty());
        let second = out.sent[0].message_id.clone();
        // On Newbie's own device the forwarded copy is there at once.
        assert_eq!(
            attachment_of(&b, &ab, "sheet.bin").await.unwrap().state,
            "local"
        );
        wait_state(&a, &ab, "sheet.bin", "remote", 15).await;
        // Carol is not in the conversation the forward went to: only Newbie can
        // give Admin the file there.
        a.download_attachment(&second, &file_id).await.unwrap();
        wait_state(&a, &ab, "sheet.bin", "local", 20).await;
        let on_a = attachment_of(&a, &ab, "sheet.bin")
            .await
            .unwrap()
            .local_path
            .unwrap();
        assert_eq!(std::fs::read(on_a).unwrap(), sheet_bytes);
        let got = a
            .messages(&ab, None, 10)
            .await
            .unwrap()
            .into_iter()
            .find(|m| m.message_id.to_string() == second)
            .unwrap();
        assert_eq!(got.forwarded_from_employee.as_deref(), Some("QPL003"));
        assert_eq!(got.attachments.len(), 1);

        // A forward of the forward: Admin passes it to Carol, and it still names
        // Carol, not Newbie.
        let ac = a.open_dm("QPL003").await.unwrap();
        let out = a
            .forward_message(&second, std::slice::from_ref(&ac))
            .await
            .unwrap();
        assert_eq!((out.sent.len(), out.skipped_files.len()), (1, 0));
        until("the second forward reaches Carol", 15, || async {
            forwards(c.clone(), ac.clone()).await.len() == 1
        })
        .await;
        let got = forwards(c.clone(), ac.clone()).await.remove(0);
        assert_eq!(got.sender_employee, "QPL001");
        assert_eq!(got.forwarded_from_employee.as_deref(), Some("QPL003"));
        assert_eq!(got.forwarded_from_name.as_deref(), Some("Carol"));
        // Carol has that very file, but a file from somebody else is a request
        // until she answers it: accepted, it is complete at once from her own
        // bytes, without a transfer.
        assert_eq!(got.attachments[0].state, "remote");
        c.download_attachment(&got.message_id.to_string(), &file_id)
            .await
            .unwrap();
        assert_eq!(
            attachment_of(&c, &ac, "sheet.bin").await.unwrap().state,
            "local"
        );
        assert!(c.transfers().is_empty());
        wait_answer(&a, &ac, "sheet.bin", "QPL003", "completed").await;

        // A group where only administrators post: Newbie's forward is refused
        // there and still goes to the direct conversation named with it.
        let quiet = a
            .create_group(CreateGroupRequest {
                name: "Announcements".into(),
                description: String::new(),
                members: vec!["QPL002".into()],
                permissions: Some(GroupPermissionsView {
                    allow_member_invite: false,
                    allow_member_post: false,
                    share_history_on_join: false,
                }),
            })
            .await
            .unwrap();
        until("B has the group", 15, || async {
            b.conversations()
                .await
                .iter()
                .any(|v| v.row.conversation_id.to_string() == quiet)
        })
        .await;
        // The list says where one may write, so the interface does not offer it.
        let can_post = |core: Arc<AppCore>, id: String| async move {
            core.conversations()
                .await
                .into_iter()
                .find(|v| v.row.conversation_id.to_string() == id)
                .map(|v| v.can_post)
        };
        assert_eq!(can_post(b.clone(), quiet.clone()).await, Some(false));
        assert_eq!(can_post(a.clone(), quiet.clone()).await, Some(true));
        assert_eq!(can_post(b.clone(), ab.clone()).await, Some(true));
        let nowhere = qtonz_proto::ConversationId::new().to_string();
        let events_in_group = b.dump_events(&quiet).await.unwrap().len();
        let out = b
            .forward_message(
                &note,
                &[quiet.clone(), ab.clone(), nowhere.clone(), ab.clone()],
            )
            .await
            .unwrap();
        assert_eq!(out.sent.len(), 1, "once to the direct conversation");
        assert_eq!(out.sent[0].conversation_id, ab);
        assert_eq!(out.failed.len(), 2);
        assert_eq!(out.failed[0].conversation_id, quiet);
        assert_eq!(
            out.failed[0].reason,
            "you may not post in that conversation"
        );
        assert_eq!(out.failed[1].conversation_id, nowhere);
        assert_eq!(b.dump_events(&quiet).await.unwrap().len(), events_in_group);
        until("the third forward reaches A", 15, || async {
            forwards(a.clone(), ab.clone()).await.len() == 3
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(texts(&a, &quiet).await.is_empty(), "nothing in the group");
        // An administrator of that group can forward into it.
        let out = a
            .forward_message(&second, std::slice::from_ref(&quiet))
            .await
            .unwrap();
        assert!(out.failed.is_empty());

        // Nothing to choose, an unknown message, and a message deleted for everyone.
        assert!(b.forward_message(&note, &[]).await.is_err());
        assert!(b
            .forward_message(&uuid::Uuid::now_v7().to_string(), std::slice::from_ref(&ab))
            .await
            .is_err());
        c.delete_message(&cb, &note).await.unwrap();
        until("the deletion reaches B", 15, || async {
            texts(&b, &cb).await.last().map(String::as_str) == Some("<deleted>")
        })
        .await;
        assert!(b
            .forward_message(&note, std::slice::from_ref(&ab))
            .await
            .is_err());

        // The name a forward carries is what its sender's computer said. For an
        // employee this device's directory lists, the directory's name is shown
        // whatever the forward says; the carried name is for somebody it does
        // not list. (Stage 8, hardening.)
        {
            use qtonz_proto::cbor;
            use qtonz_proto::events::{EventKind, ForwardedFrom, MessageCreated};
            let claim = |text: &str, id: &str, name: &str| {
                cbor::encode(&MessageCreated {
                    text: text.into(),
                    mentions: vec![],
                    reply_to: None,
                    attachments: vec![],
                    forwarded_from: Some(ForwardedFrom {
                        employee_id: qtonz_proto::EmployeeId::new(id),
                        display_name: name.into(),
                    }),
                })
                .unwrap()
            };
            let conv = AppCore::parse_conv(&cb).unwrap();
            for (text, id, name) in [
                ("I resign", "QPL001", "The Managing Director"),
                ("See you", "QPL999", "A Former Colleague"),
            ] {
                c.author(conv, EventKind::MessageCreated, claim(text, id, name))
                    .await
                    .unwrap();
            }
            until("both claims reach Newbie", 15, || async {
                forwards(b.clone(), cb.clone()).await.len() == 2
            })
            .await;
            let shown = forwards(b.clone(), cb.clone()).await;
            let admin = b
                .users()
                .await
                .into_iter()
                .find(|u| u.employee_id == "QPL001")
                .unwrap()
                .display_name;
            let name_of = |text: &str| {
                shown
                    .iter()
                    .find(|m| m.text.as_deref() == Some(text))
                    .unwrap()
                    .forwarded_from_name
                    .clone()
            };
            assert_ne!(admin, "The Managing Director");
            assert_eq!(name_of("I resign"), Some(admin));
            assert_eq!(name_of("See you").as_deref(), Some("A Former Colleague"));
        }

        for core in [a, b, c] {
            core.shutdown().await;
        }
    }

    /// Mark as unread, Saved Messages and Delete chat on two devices: each stays on
    /// the device it was done on, survives a restart, and deleting for everyone
    /// still reaches a saved copy.
    #[tokio::test]
    async fn unread_marks_saved_messages_and_a_deleted_chat_stay_on_this_device() {
        let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let conv = a.open_dm("QPL002").await.unwrap();
        let m1 = a.send_message(&conv, "one", None).await.unwrap();
        let m2 = a.send_message(&conv, "two", None).await.unwrap();
        let m3 = a.send_message(&conv, "three", None).await.unwrap();
        wait_texts(&b, &conv, &["one", "two", "three"], 15).await;
        let of = |core: Arc<AppCore>, id: String| async move {
            core.conversations()
                .await
                .into_iter()
                .find(|v| v.row.conversation_id.to_string() == id)
        };
        let events = |core: Arc<AppCore>, id: String| async move {
            core.dump_events(&id).await.unwrap().len()
        };

        /* ---- mark as unread ---- */
        b.mark_read(&conv).await.unwrap();
        until("A sees that B has read", 15, || async {
            of(a.clone(), conv.clone()).await.unwrap().read_by_others >= 3
        })
        .await;
        let read = of(a.clone(), conv.clone()).await.unwrap().read_by_others;
        assert_eq!(
            of(b.clone(), conv.clone()).await.unwrap().row.unread_count,
            0
        );
        let (ea, eb) = (
            events(a.clone(), conv.clone()).await,
            events(b.clone(), conv.clone()).await,
        );

        b.mark_message_unread(&m2).await.unwrap();
        let row = of(b.clone(), conv.clone()).await.unwrap().row;
        assert_eq!(row.unread_count, 2, "from the marked message on");
        assert!(row.marked_unread);
        // No event was written and A's picture of what B has read is as it was.
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(events(b.clone(), conv.clone()).await, eb);
        assert_eq!(events(a.clone(), conv.clone()).await, ea);
        assert_eq!(b.network_status().await.pending_messages, 0);
        let on_a = of(a.clone(), conv.clone()).await.unwrap();
        assert_eq!(on_a.read_by_others, read);
        assert!(!on_a.row.marked_unread);

        // Reading it again ends the mark, and writes nothing: it was read already.
        b.mark_read(&conv).await.unwrap();
        let row = of(b.clone(), conv.clone()).await.unwrap().row;
        assert_eq!((row.unread_count, row.marked_unread), (0, false));
        assert_eq!(events(b.clone(), conv.clone()).await, eb);

        // The whole conversation, as the chat list will offer it.
        b.mark_conversation_unread(&conv, true).await.unwrap();
        let row = of(b.clone(), conv.clone()).await.unwrap().row;
        assert_eq!((row.unread_count, row.marked_unread), (1, true));
        b.mark_conversation_unread(&conv, false).await.unwrap();
        let row = of(b.clone(), conv.clone()).await.unwrap().row;
        assert_eq!((row.unread_count, row.marked_unread), (0, false));
        assert_eq!(events(b.clone(), conv.clone()).await, eb);
        assert!(b
            .mark_message_unread(&uuid::Uuid::now_v7().to_string())
            .await
            .is_err());
        // A mark survives a restart.
        b.mark_message_unread(&m3).await.unwrap();
        let paths = b.paths.clone();
        b.shutdown().await;
        drop(b);
        let b = AppCore::start(paths).await.unwrap();
        let row = of(b.clone(), conv.clone()).await.unwrap().row;
        assert_eq!((row.unread_count, row.marked_unread), (1, true));
        b.mark_read(&conv).await.unwrap();

        /* ---- saved messages ---- */
        b.save_message(&m1).await.unwrap();
        b.save_message(&m3).await.unwrap();
        b.save_message(&m3).await.unwrap();
        assert!(b
            .save_message(&uuid::Uuid::now_v7().to_string())
            .await
            .is_err());
        let saved = b.saved_messages().await;
        assert_eq!(saved.len(), 2);
        let one = saved
            .iter()
            .find(|s| s.message_id.to_string() == m1)
            .unwrap();
        assert_eq!(one.text.as_deref(), Some("one"));
        assert_eq!(
            (one.conversation_title.as_str(), one.sender_name.as_str()),
            ("Admin", "Admin"),
            "a direct conversation is named after the other person"
        );
        assert!(one.can_open && !one.deleted);
        assert!(a.saved_messages().await.is_empty(), "saving is local");
        let rows = b.messages(&conv, None, 10).await.unwrap();
        assert_eq!(
            rows.iter().map(|m| m.is_saved).collect::<Vec<_>>(),
            vec![true, false, true]
        );
        b.unsave_message(&m3).await.unwrap();
        assert_eq!(b.saved_messages().await.len(), 1);
        b.save_message(&m3).await.unwrap();
        assert_eq!(events(b.clone(), conv.clone()).await, eb);

        /* ---- delete chat ---- */
        b.delete_chat(&conv).await.unwrap();
        assert!(
            of(b.clone(), conv.clone()).await.is_none(),
            "gone from the list"
        );
        assert!(texts(&b, &conv).await.is_empty());
        assert!(b.search_messages("two", None, 10).await.unwrap().is_empty());
        // The saved copies stay, and say that their chat is not here to open.
        let saved = b.saved_messages().await;
        assert_eq!(saved.len(), 2);
        assert!(saved.iter().all(|s| !s.can_open && s.text.is_some()));
        // Nothing was sent: A has the whole conversation, and the same events.
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(texts(&a, &conv).await, vec!["one", "two", "three"]);
        assert!(of(a.clone(), conv.clone()).await.is_some());
        assert_eq!(events(b.clone(), conv.clone()).await, eb);
        assert_eq!(events(a.clone(), conv.clone()).await, ea);
        assert!(b
            .delete_chat(&qtonz_proto::ConversationId::new().to_string())
            .await
            .is_err());

        // It stays deleted across a restart.
        let paths = b.paths.clone();
        b.shutdown().await;
        drop(b);
        let b = AppCore::start(paths).await.unwrap();
        until("B is connected again", 30, || async {
            a.connected_peers().await.len() == 1 && b.connected_peers().await.len() == 1
        })
        .await;
        assert!(of(b.clone(), conv.clone()).await.is_none());
        assert!(texts(&b, &conv).await.is_empty());
        assert_eq!(b.saved_messages().await.len(), 2);

        // A deletes a saved message for everyone: the saved text goes too, though
        // the chat it was in is deleted here. A deletion is not a new message.
        a.delete_message(&conv, &m1).await.unwrap();
        until("the saved copy loses its text", 15, || async {
            b.saved_messages()
                .await
                .iter()
                .any(|s| s.message_id.to_string() == m1 && s.deleted && s.text.is_none())
        })
        .await;
        let saved = b.saved_messages().await;
        assert_eq!(saved.len(), 2, "the entry stays and says what happened");
        let three = saved
            .iter()
            .find(|s| s.message_id.to_string() == m3)
            .unwrap();
        assert_eq!(three.text.as_deref(), Some("three"));
        assert!(of(b.clone(), conv.clone()).await.is_none());

        // A new message brings the chat back, with only that message.
        a.send_message(&conv, "four", None).await.unwrap();
        wait_texts(&b, &conv, &["four"], 15).await;
        let row = of(b.clone(), conv.clone()).await.unwrap().row;
        assert_eq!(row.unread_count, 1);
        assert_eq!(row.last_text.as_deref(), Some("four"));
        b.send_message(&conv, "five", None).await.unwrap();
        wait_texts(
            &a,
            &conv,
            &["<deleted>", "two", "three", "four", "five"],
            15,
        )
        .await;
        assert_eq!(texts(&b, &conv).await, vec!["four", "five"]);

        // Deleted again and opened from the directory: back in the list, empty.
        b.delete_chat(&conv).await.unwrap();
        assert!(of(b.clone(), conv.clone()).await.is_none());
        assert_eq!(b.open_dm("QPL001").await.unwrap(), conv);
        assert!(of(b.clone(), conv.clone()).await.is_some());
        assert!(texts(&b, &conv).await.is_empty());

        for core in [a, b] {
            core.shutdown().await;
        }
    }

    /// Notes to Self (`docs/11` §5): a conversation with nobody else in it. Text and
    /// a file are kept, found by the search, edited, deleted and saved as in any
    /// chat; nothing of it is queued for, sent to or taken from another employee;
    /// it is the first entry of the list whatever is pinned or newer, is never
    /// unread and cannot be deleted, muted, pinned or marked; and it is all there
    /// after a restart.
    #[tokio::test]
    async fn notes_to_self_stay_with_their_owner_and_come_first() {
        use qtonz_files::FileAuthority;
        let (da, db, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let a_emp = a.employee_id().unwrap();
        let (a_dev, b_dev) = (a.key.device_id(), b.key.device_id());

        /* ---- created once, and a kind of its own ---- */
        assert!(a.conversations().await.iter().all(|v| !v.is_notes));
        let notes = a.notes_open().await.unwrap();
        let notes_id = qtonz_proto::ConversationId::for_notes(&a_emp);
        assert_eq!(notes, notes_id.to_string());
        assert_eq!(
            a.notes_open().await.unwrap(),
            notes,
            "opened again, not made again"
        );
        assert!(
            a.open_dm(a_emp.as_str()).await.is_err(),
            "notes are not a direct conversation with oneself"
        );
        let list = a.conversations().await;
        assert_eq!(list.iter().filter(|v| v.is_notes).count(), 1);
        let v = &list[0];
        assert!(v.is_notes && v.can_post && v.i_am_member && !v.peer_connected);
        assert_eq!(v.display_title, "Notes to Self");
        assert_eq!((v.row.kind.as_str(), v.source.as_str()), ("notes", "notes"));
        assert_ne!(crate::source::label(&v.source), "Direct");
        assert_eq!(
            v.row.members,
            vec![a_emp.to_string()],
            "nobody else is in it"
        );
        assert_eq!(v.peer_employee, None);

        /* ---- text, a file, search, reply, edit, saved ---- */
        let n1 = a
            .send_message(&notes, "the door code is 4411", None)
            .await
            .unwrap();
        let list_file = work.path().join("shopping list.txt");
        std::fs::write(&list_file, pattern(20_000, 5)).unwrap();
        let n2 = a
            .send_file(&notes, &list_file.display().to_string(), "for saturday")
            .await
            .unwrap();
        let rows = a.messages(&notes, None, 10).await.unwrap();
        assert_eq!(
            texts(&a, &notes).await,
            vec!["the door code is 4411", "for saturday"]
        );
        // With one device there is nobody to wait for: stored, never "pending".
        assert!(rows.iter().all(|m| m.send_state == "stored"), "{rows:?}");
        let file = rows[1].attachments[0].clone();
        assert_eq!(file.state, "local");
        let on_disk = std::path::PathBuf::from(file.local_path.clone().unwrap());
        assert!(on_disk.is_file());
        let hits = a.search_messages("door", None, 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].conversation_kind, "notes");
        assert_eq!(hits[0].conversation_title.as_deref(), Some("Notes to Self"));
        assert_eq!(
            a.search_messages("saturday", Some(&notes), 10)
                .await
                .unwrap()
                .len(),
            1
        );
        a.send_message(&notes, "changed on Monday", Some(&n1))
            .await
            .unwrap();
        a.edit_message(&notes, &n1, "the door code is 7788")
            .await
            .unwrap();
        assert_eq!(
            texts(&a, &notes).await,
            vec!["the door code is 7788", "for saturday", "changed on Monday"]
        );
        assert_eq!(a.search_messages("7788", None, 10).await.unwrap().len(), 1);
        assert!(a
            .search_messages("4411", None, 10)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(a.message_history(&n1).await.unwrap().len(), 2);
        let last = a.messages(&notes, None, 10).await.unwrap().pop().unwrap();
        assert_eq!(last.reply_text.as_deref(), Some("the door code is 7788"));
        a.save_message(&n1).await.unwrap();
        let saved = a.saved_messages().await;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].conversation_title, "Notes to Self");
        assert_eq!(saved[0].conversation_kind, "notes");

        /* ---- nothing leaves for another employee ---- */
        let queued = |core: Arc<AppCore>| async move {
            core.store
                .run(move |c| {
                    Ok(c.query_row(
                        "SELECT COUNT(*) FROM sync_queue q JOIN events e ON e.id = q.event_id
                         WHERE e.conversation_id = ?1",
                        (notes_id,),
                        |r| r.get::<_, i64>(0),
                    )?)
                })
                .await
                .unwrap()
        };
        let holds = |core: Arc<AppCore>| async move {
            core.store
                .run(move |c| {
                    Ok((
                        qtonz_store::repo::conversations::exists(c, &notes_id)?,
                        c.query_row(
                            "SELECT COUNT(*) FROM events WHERE conversation_id = ?1",
                            (notes_id,),
                            |r| r.get::<_, i64>(0),
                        )?,
                    ))
                })
                .await
                .unwrap()
        };
        assert_eq!(queued(a.clone()).await, 0, "queued for nobody");
        assert_eq!(a.network_status().await.pending_messages, 0);
        let written = holds(a.clone()).await.1;
        assert!(written >= 4);
        // A tells B everything it holds for B, and B asks for this conversation by
        // its id: neither brings B a single event of it.
        a.send_offer(b_dev).await;
        let ask = b
            .sync_run(move |s| s.offer_for(a_dev, Some(&[notes_id]), false))
            .await
            .unwrap()
            .expect("an offer naming the conversation");
        assert!(
            b.peers
                .send(&a_dev, Frame::new(FrameType::SyncOffer, &ask).unwrap())
                .await
        );
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(holds(b.clone()).await, (false, 0));
        assert!(b.messages(&notes, None, 10).await.unwrap().is_empty());
        assert!(b
            .search_messages("door", None, 10)
            .await
            .unwrap()
            .is_empty());
        assert!(b.conversations().await.iter().all(|v| !v.is_notes));
        // Nor the file: the file server gives it to members only.
        let authority = crate::files::CoreAuthority {
            store: a.store.clone(),
            trust: a.trust.clone(),
        };
        let refused = authority.locate(
            b_dev,
            &qtonz_proto::file::FileRequest {
                attachment_id: file.attachment_id,
                conversation_id: notes_id,
                offset: 0,
                max_chunk: 65536,
            },
        );
        assert_eq!(refused.err().as_deref(), Some("forbidden"));

        // B's own notes are another conversation, and A hears nothing of them.
        let b_notes = b.notes_open().await.unwrap();
        assert_ne!(b_notes, notes);
        b.send_message(&b_notes, "mine alone", None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(a.messages(&b_notes, None, 10).await.unwrap().is_empty());
        assert_eq!(b.network_status().await.pending_messages, 0);
        assert_eq!(
            a.conversations()
                .await
                .iter()
                .filter(|v| v.is_notes)
                .count(),
            1
        );

        /* ---- a forged event from another employee is refused ---- */
        // B's device pretends that A's notes are a conversation between the two:
        // it writes that into its own database and sends a properly signed message
        // there over the authenticated connection.
        let before = texts(&a, &notes).await;
        b.store
            .run(move |c| {
                c.execute(
                    "INSERT INTO conversations (conversation_id, kind, created_ms, updated_ms) VALUES (?1, 'dm', 1, 1)",
                    (notes_id,),
                )?;
                for e in ["QPL001", "QPL002"] {
                    c.execute(
                        "INSERT INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms) VALUES (?1, ?2, 'member', 0, 1)",
                        (notes_id, e),
                    )?;
                }
                Ok(())
            })
            .await
            .unwrap();
        b.send_message(&notes, "I was here", None).await.unwrap();
        until("A refuses the forged note", 15, || async {
            a.store
                .run(|c| {
                    Ok(c.query_row(
                        "SELECT COUNT(*) FROM audit_log WHERE action = 'events_rejected'",
                        [],
                        |r| r.get::<_, i64>(0),
                    )?)
                })
                .await
                .unwrap()
                > 0
        })
        .await;
        assert_eq!(texts(&a, &notes).await, before);
        assert_eq!(
            holds(a.clone()).await.1,
            written,
            "not even kept in the log"
        );
        assert_eq!(
            a.conversations().await[0].row.members,
            vec![a_emp.to_string()]
        );

        /* ---- first in the list, never unread ---- */
        let dm = a.open_dm("QPL002").await.unwrap();
        a.send_message(&dm, "newer than any note", None)
            .await
            .unwrap();
        a.set_conversation_pinned(&dm, true).await.unwrap();
        wait_texts(&b, &dm, &["newer than any note"], 15).await;
        let hello = b.send_message(&dm, "hello", None).await.unwrap();
        wait_texts(&a, &dm, &["newer than any note", "hello"], 15).await;
        let list = a.conversations().await;
        assert!(list[0].is_notes, "above a pinned, newer conversation");
        assert_eq!(list[1].row.conversation_id.to_string(), dm);
        assert!(list[1].row.is_pinned && !list[0].row.is_pinned);
        assert_eq!(list[0].row.unread_count, 0);
        assert_eq!(
            list.iter().map(|v| v.row.unread_count).sum::<u32>(),
            1,
            "the unread total is B's message alone"
        );
        assert!(a.notification_for(&notes).await.is_none());
        // It cannot be deleted, muted, pinned or marked as unread.
        assert!(a.delete_chat(&notes).await.is_err());
        assert!(a.set_conversation_muted(&notes, true).await.is_err());
        assert!(a.set_conversation_pinned(&notes, true).await.is_err());
        assert!(a.mark_conversation_unread(&notes, true).await.is_err());
        assert!(a.mark_message_unread(&n1).await.is_err());
        a.mark_read(&notes).await.unwrap();
        let list = a.conversations().await;
        let v = &list[0];
        assert!(v.is_notes && !v.row.is_muted && !v.row.marked_unread);
        assert_eq!(v.row.unread_count, 0);
        assert_eq!(texts(&a, &notes).await, before);
        assert_eq!(holds(a.clone()).await.1, written, "reading wrote no event");

        /* ---- a forward into the notes, and deleting a note ---- */
        let out = a
            .forward_message(&hello, std::slice::from_ref(&notes))
            .await
            .unwrap();
        assert_eq!((out.sent.len(), out.failed.len()), (1, 0));
        let kept = a.messages(&notes, None, 10).await.unwrap().pop().unwrap();
        assert_eq!(kept.text.as_deref(), Some("hello"));
        assert_eq!(kept.forwarded_from_name.as_deref(), Some("Newbie"));
        assert_eq!(queued(a.clone()).await, 0);
        // One kind of deletion: the note and its file are gone, with no line left
        // saying that something was deleted.
        a.delete_message(&notes, &n2).await.unwrap();
        assert_eq!(
            texts(&a, &notes).await,
            vec!["the door code is 7788", "changed on Monday", "hello"]
        );
        assert!(!on_disk.exists(), "the file went with the note");
        assert!(a
            .search_messages("saturday", None, 10)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(queued(a.clone()).await, 0);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(holds(b.clone()).await.1, 1, "B holds its own forgery only");

        /* ---- all of it after a restart ---- */
        let paths = a.paths.clone();
        a.shutdown().await;
        drop(a);
        let a = AppCore::start(paths).await.unwrap();
        assert_eq!(a.notes_open().await.unwrap(), notes);
        let list = a.conversations().await;
        assert!(list[0].is_notes);
        assert_eq!(list.iter().filter(|v| v.is_notes).count(), 1);
        assert_eq!(
            texts(&a, &notes).await,
            vec!["the door code is 7788", "changed on Monday", "hello"]
        );
        assert_eq!(a.search_messages("7788", None, 10).await.unwrap().len(), 1);
        assert_eq!(a.saved_messages().await.len(), 1);
        assert_eq!(list[0].row.last_text.as_deref(), Some("hello"));

        for core in [a, b] {
            core.shutdown().await;
        }
    }

    /// Deleting a group chat is not leaving the group: the member list is as it
    /// was on every device, the change notices of before are gone from this view,
    /// and the next message arrives.
    #[tokio::test]
    async fn deleting_a_group_chat_does_not_leave_the_group() {
        use crate::api::messaging::CreateGroupRequest;
        let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let gid = a
            .create_group(CreateGroupRequest {
                name: "Design".into(),
                description: String::new(),
                members: vec!["QPL002".into()],
                permissions: None,
            })
            .await
            .unwrap();
        a.send_message(&gid, "kick-off on Monday", None)
            .await
            .unwrap();
        wait_texts(&b, &gid, &["kick-off on Monday"], 15).await;
        assert!(!b.group_notices(&gid).await.unwrap().is_empty());

        b.delete_chat(&gid).await.unwrap();
        assert!(b.conversations().await.is_empty());
        assert!(b.group_notices(&gid).await.unwrap().is_empty());
        tokio::time::sleep(Duration::from_millis(800)).await;
        for core in [&a, &b] {
            let info = core.group_info(&gid).await.unwrap();
            assert_eq!(info.members.len(), 2, "still a member");
        }
        assert_eq!(
            b.group_info(&gid).await.unwrap().my_role.as_deref(),
            Some("member")
        );

        a.send_message(&gid, "moved to Tuesday", None)
            .await
            .unwrap();
        wait_texts(&b, &gid, &["moved to Tuesday"], 15).await;
        let view = b.conversations().await.remove(0);
        assert!(view.i_am_member);
        assert_eq!(view.display_title, "Design");
        b.send_message(&gid, "fine", None).await.unwrap();
        wait_texts(
            &a,
            &gid,
            &["kick-off on Monday", "moved to Tuesday", "fine"],
            15,
        )
        .await;

        for core in [a, b] {
            core.shutdown().await;
        }
    }

    /* -------------------------------------------------------------- startup */

    use crate::startup::{StartupOptions, StartupReport, StartupStep, StepState};

    type Reports = Arc<StdMutex<Vec<StartupReport>>>;

    fn collecting(peers: Duration, sync: Duration) -> (StartupOptions, Reports) {
        let seen: Reports = Arc::new(StdMutex::new(Vec::new()));
        let sink = seen.clone();
        (
            StartupOptions {
                progress: Some(Arc::new(move |r| sink.lock().unwrap().push(r))),
                wait_for_peers: peers,
                wait_for_sync: sync,
            },
            seen,
        )
    }

    /// The last thing reported for a step.
    fn outcome(seen: &Reports, step: StartupStep) -> StartupReport {
        seen.lock()
            .unwrap()
            .iter()
            .rev()
            .find(|r| r.step == step)
            .cloned()
            .unwrap_or_else(|| panic!("{step:?} was never reported"))
    }

    /// Module E9: every step is reported, in the order carried out, each beginning
    /// before it ends; a device that is not enrolled waits for nobody.
    #[tokio::test]
    async fn startup_reports_every_step_in_order_and_does_not_wait_when_there_is_nobody() {
        let dir = tempfile::tempdir().unwrap();
        let (first, _, _) = core_with(dir.path(), "fresh-pc").await;
        let paths = first.paths.clone();
        first.shutdown().await;
        drop(first);

        let (opts, seen) = collecting(Duration::from_secs(20), Duration::from_secs(20));
        let began = Instant::now();
        let core = AppCore::start_with(paths, opts).await.unwrap();
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "nobody to wait for, yet it took {:?}",
            began.elapsed()
        );
        let reports = seen.lock().unwrap().clone();
        // Every step the core is responsible for: begun once, finished once, in order.
        let mine = &StartupStep::ALL[..8];
        let order: Vec<StartupStep> = reports
            .iter()
            .filter(|r| r.state == StepState::Running)
            .map(|r| r.step)
            .collect();
        assert_eq!(order, mine);
        for (i, step) in mine.iter().enumerate() {
            let of: Vec<&StartupReport> = reports.iter().filter(|r| r.step == *step).collect();
            assert_eq!(of.len(), 2, "{step:?}: {of:?}");
            assert_eq!(of[0].state, StepState::Running);
            assert_ne!(of[1].state, StepState::Running);
            assert_ne!(of[1].state, StepState::Failed);
            assert!(!of[1].detail.is_empty(), "{step:?} says nothing");
            assert_eq!(of[1].label, step.label());
            // The next step begins only after this one has ended.
            if let Some(next) = mine.get(i + 1) {
                let end = reports.iter().rposition(|r| r.step == *step).unwrap();
                let start = reports.iter().position(|r| r.step == *next).unwrap();
                assert!(end < start, "{next:?} began before {step:?} ended");
            }
        }
        assert!(outcome(&seen, StartupStep::Database)
            .detail
            .contains(&format!(
                "schema version {}",
                qtonz_store::migrate::LATEST_VERSION
            )));
        assert_eq!(
            outcome(&seen, StartupStep::TrustedPeers).state,
            StepState::Skipped
        );
        assert_eq!(
            outcome(&seen, StartupStep::Connections).state,
            StepState::Skipped
        );
        assert_eq!(outcome(&seen, StartupStep::Sync).state, StepState::Done);
        assert_eq!(
            outcome(&seen, StartupStep::Discovery).state,
            StepState::Done
        );
        // The dashboard is the shell's to report.
        assert!(reports.iter().all(|r| r.step != StartupStep::Dashboard));
        core.shutdown().await;
    }

    /// Module E9: with no usable network interface the application still starts,
    /// says so, waits for nobody, and has the conversations stored on the computer.
    #[tokio::test]
    async fn startup_without_a_network_still_opens_stored_conversations() {
        let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let dm = a.send_dm("QPL002", "See you at the stand-up").await;
        assert!(dm.is_ok());
        until("B has the message", 10, || async {
            b.conversations()
                .await
                .iter()
                .any(|c| c.row.unread_count == 1)
        })
        .await;
        // A message B writes while nobody will be there to take it.
        let paths = b.paths.clone();
        a.shutdown().await;
        drop(a);
        until("B sees A gone", 10, || async {
            b.connected_peers().await.is_empty()
        })
        .await;
        b.send_dm("QPL001", "Running late").await.unwrap();
        b.shutdown().await;
        drop(b);

        // No interface is usable: the selection allows none.
        let mut cfg = AppConfig::load_or_create(&paths.config_path).unwrap();
        cfg.discovery.interfaces.mode = qtonz_net::config::InterfaceMode::Manual;
        cfg.discovery.interfaces.enabled.clear();
        cfg.save(&paths.config_path).unwrap();

        let (opts, seen) = collecting(Duration::from_secs(20), Duration::from_secs(20));
        let began = Instant::now();
        let b = AppCore::start_with(paths, opts).await.unwrap();
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "no network must not be waited for: {:?}",
            began.elapsed()
        );
        let net = outcome(&seen, StartupStep::Interfaces);
        assert_eq!(net.state, StepState::Warning);
        assert!(
            net.detail.contains("No network connection"),
            "{}",
            net.detail
        );
        assert_eq!(
            outcome(&seen, StartupStep::TrustedPeers).state,
            StepState::Done
        );
        let conn = outcome(&seen, StartupStep::Connections);
        assert_eq!(
            (conn.state, conn.detail.as_str()),
            (StepState::Skipped, "No network connection")
        );
        let sync = outcome(&seen, StartupStep::Sync);
        assert_eq!(sync.state, StepState::Warning);
        assert!(sync.detail.starts_with("1 waiting"), "{}", sync.detail);

        // Offline, and everything that was stored is there.
        assert!(!b.network_status().await.lan_connected);
        let convs = b.conversations().await;
        assert_eq!(convs.len(), 1);
        let texts: Vec<String> = b
            .messages(&convs[0].row.conversation_id.to_string(), None, 10)
            .await
            .unwrap()
            .into_iter()
            .filter_map(|m| m.text)
            .collect();
        assert_eq!(texts, vec!["See you at the stand-up", "Running late"]);
        assert_eq!(b.search_messages("stand", None, 5).await.unwrap().len(), 1);
        // Writing still works; it waits like everything else.
        b.send_dm("QPL001", "Written offline").await.unwrap();
        assert_eq!(b.network_status().await.pending_messages, 2);
        b.shutdown().await;
    }

    /// Module E9: when the other computers are simply off, startup gives them the
    /// time it was told to and no more, then carries on.
    #[tokio::test]
    async fn startup_gives_absent_peers_a_bounded_time() {
        let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let paths = b.paths.clone();
        b.shutdown().await;
        drop(b);
        a.shutdown().await;
        drop(a);

        let (opts, seen) = collecting(Duration::from_millis(1200), Duration::from_secs(20));
        let began = Instant::now();
        let b = AppCore::start_with(paths.clone(), opts).await.unwrap();
        let took = began.elapsed();
        assert!(
            took >= Duration::from_millis(1200),
            "gave up early: {took:?}"
        );
        assert!(took < Duration::from_secs(6), "waited too long: {took:?}");
        let conn = outcome(&seen, StartupStep::Connections);
        assert_eq!(conn.state, StepState::Warning);
        assert!(conn.detail.contains("None of 1 device"), "{}", conn.detail);
        assert_eq!(outcome(&seen, StartupStep::Sync).state, StepState::Done);
        b.shutdown().await;
        drop(b);

        // And when the other computer is there, the connection is reported at once.
        let a = AppCore::start(AppPaths::from_data_dir(da.path()))
            .await
            .unwrap();
        let (opts, seen) = collecting(Duration::from_secs(20), Duration::from_secs(5));
        let began = Instant::now();
        let b = AppCore::start_with(paths, opts).await.unwrap();
        assert!(
            began.elapsed() < Duration::from_secs(15),
            "{:?}",
            began.elapsed()
        );
        let conn = outcome(&seen, StartupStep::Connections);
        assert_eq!(conn.state, StepState::Done, "{}", conn.detail);
        assert!(
            conn.detail.starts_with("1 of 1 devices connected"),
            "{}",
            conn.detail
        );
        a.shutdown().await;
        b.shutdown().await;
    }

    /* ------------------------------- group and channel management (round H) */

    /// A picture file as a user would choose one: not square, partly transparent.
    fn picture_file(dir: &std::path::Path, name: &str, shade: u8) -> String {
        let img = image::RgbaImage::from_fn(300, 180, |x, y| {
            image::Rgba([
                shade,
                (x % 256) as u8,
                (y % 256) as u8,
                if x < 20 { 0 } else { 255 },
            ])
        });
        let path = dir.join(name);
        img.save(&path).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// The stored picture of a group or channel on this device.
    async fn stored_picture(core: &Arc<AppCore>, conv: &str) -> Option<Vec<u8>> {
        let id = AppCore::parse_conv(conv).unwrap();
        core.store
            .run(move |c| {
                use qtonz_store::repo::groups;
                let kind = groups::kind(c, &id)?.unwrap_or_default();
                Ok(groups::meta_of_kind(c, &id, &kind)?.and_then(|m| m.avatar))
            })
            .await
            .unwrap()
    }

    /// Round H stage 3 on two real devices: a group administrator sets, changes and
    /// removes the group's picture; the other member's device stores the same bytes;
    /// a member's attempt changes nothing anywhere; a file that is not a picture is
    /// refused; renaming and the picture leave the conversation and its messages as
    /// they were; everything survives a restart.
    #[tokio::test]
    async fn a_group_picture_is_set_by_administrators_and_reaches_the_members() {
        use crate::api::messaging::CreateGroupRequest;
        let (da, db, files) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let gid = a
            .create_group(CreateGroupRequest {
                name: "Design".into(),
                description: "Screens".into(),
                members: vec!["QPL002".into()],
                permissions: None,
            })
            .await
            .unwrap();
        until("B has the group", 10, || async {
            b.group_info(&gid).await.is_ok()
        })
        .await;
        a.send_message(&gid, "before the picture", None)
            .await
            .unwrap();
        wait_texts(&b, &gid, &["before the picture"], 10).await;

        let info = b.group_info(&gid).await.unwrap();
        assert_eq!(info.kind, "group");
        assert_eq!(info.created_by_name, "Admin");
        assert!(info.created_ms > 0);
        assert!(info.avatar.is_none() && !info.can_edit);
        assert!(a.group_info(&gid).await.unwrap().can_edit);

        // The administrator sets a picture from a file.
        let first = picture_file(files.path(), "first.png", 40);
        a.group_set_picture(&gid, Some(first.clone()))
            .await
            .unwrap();
        let on_a = stored_picture(&a, &gid).await.expect("stored on A");
        assert!(on_a.len() <= qtonz_sync::group::MAX_AVATAR_BYTES);
        let decoded = image::load_from_memory(&on_a).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (128, 128));
        assert_eq!(
            image::guess_format(&on_a).unwrap(),
            image::ImageFormat::Jpeg
        );
        until("B stores the same picture", 10, || async {
            stored_picture(&b, &gid).await.as_ref() == Some(&on_a)
        })
        .await;
        let shown = a.group_info(&gid).await.unwrap().avatar.unwrap();
        assert!(shown.starts_with("data:image/jpeg;base64,"));
        assert_eq!(
            b.group_info(&gid).await.unwrap().avatar.as_ref(),
            Some(&shown)
        );
        for core in [&a, &b] {
            let list = core.conversations().await;
            let row = list
                .iter()
                .find(|v| v.row.conversation_id.to_string() == gid)
                .unwrap();
            assert_eq!(row.row.avatar.as_ref(), Some(&shown));
        }
        // The same file again is not a second change.
        let events = a.dump_events(&gid).await.unwrap().len();
        a.group_set_picture(&gid, Some(first)).await.unwrap();
        assert_eq!(a.dump_events(&gid).await.unwrap().len(), events);

        // A member cannot set, change or remove it, and cannot rename. Nothing is
        // stored or sent by the attempt.
        let other = picture_file(files.path(), "other.png", 200);
        let refused = b
            .group_set_picture(&gid, Some(other.clone()))
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("administrator"), "{refused}");
        assert!(b.group_set_picture(&gid, None).await.is_err());
        assert!(b
            .group_update(&gid, Some("Mine".into()), None, None)
            .await
            .is_err());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(stored_picture(&a, &gid).await.as_ref(), Some(&on_a));
        assert_eq!(stored_picture(&b, &gid).await.as_ref(), Some(&on_a));
        assert_eq!(
            a.dump_events(&gid).await.unwrap(),
            b.dump_events(&gid).await.unwrap()
        );
        assert_eq!(a.dump_events(&gid).await.unwrap().len(), events);

        // What is not a picture is refused, whatever it is called.
        let fake = files.path().join("notes.jpg");
        std::fs::write(&fake, b"these are words, not pixels").unwrap();
        let refused = a
            .group_set_picture(&gid, Some(fake.to_string_lossy().into_owned()))
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("not a picture"), "{refused}");
        assert!(a
            .group_set_picture(
                &gid,
                Some(
                    files
                        .path()
                        .join("missing.png")
                        .to_string_lossy()
                        .into_owned()
                )
            )
            .await
            .is_err());
        assert_eq!(stored_picture(&a, &gid).await.as_ref(), Some(&on_a));

        // Rename and change the picture: still the one conversation, with the
        // message from before, on both devices.
        a.group_update(&gid, Some("Design Team".into()), None, None)
            .await
            .unwrap();
        a.group_set_picture(&gid, Some(other)).await.unwrap();
        let second = stored_picture(&a, &gid).await.unwrap();
        assert_ne!(second, on_a);
        until("B has the new name and picture", 10, || async {
            b.group_info(&gid).await.unwrap().name == "Design Team"
                && stored_picture(&b, &gid).await.as_ref() == Some(&second)
        })
        .await;
        b.send_message(&gid, "after the rename", None)
            .await
            .unwrap();
        for core in [&a, &b] {
            wait_texts(core, &gid, &["before the picture", "after the rename"], 10).await;
            let list = core.conversations().await;
            let groups: Vec<_> = list.iter().filter(|v| v.row.kind == "group").collect();
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].row.conversation_id.to_string(), gid);
            assert_eq!(groups[0].display_title, "Design Team");
            assert_eq!(groups[0].row.members.len(), 2);
        }
        let kinds: Vec<String> = b
            .group_notices(&gid)
            .await
            .unwrap()
            .into_iter()
            .map(|n| n.kind)
            .collect();
        assert_eq!(kinds, vec!["created", "picture", "renamed", "picture"]);

        // A restart keeps the picture, the name and the messages.
        b.shutdown().await;
        let b = AppCore::start(AppPaths::from_data_dir(db.path()))
            .await
            .unwrap();
        assert_eq!(stored_picture(&b, &gid).await.as_ref(), Some(&second));
        let info = b.group_info(&gid).await.unwrap();
        assert_eq!(info.name, "Design Team");
        assert!(info.avatar.is_some());
        assert_eq!(
            texts(&b, &gid).await,
            vec!["before the picture", "after the rename"]
        );

        // Removed while B was restarting or after: B ends up without one.
        a.group_set_picture(&gid, None).await.unwrap();
        assert!(a.group_info(&gid).await.unwrap().avatar.is_none());
        a.group_set_picture(&gid, None).await.unwrap(); // nothing left to remove
        until("B has no picture any more", 40, || async {
            stored_picture(&b, &gid).await.is_none()
        })
        .await;
        assert_eq!(
            a.dump_events(&gid).await.unwrap(),
            b.dump_events(&gid).await.unwrap()
        );

        a.shutdown().await;
        b.shutdown().await;
    }

    /// Round H stage 3: a department channel is renamed, described and given a
    /// picture by the person who created it; another member of the department is
    /// refused and changes nothing; the channel stays the same conversation with
    /// the same members and messages.
    #[tokio::test]
    async fn a_channel_is_renamed_by_its_creator_and_not_by_another_member() {
        use crate::api::messaging::CreateChannelRequest;
        let (da, db, dc, files) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        // Admin is in IT; Newbie (the creator) and Carol are in DEV.
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to everyone", 20, || async {
            b.users().await.len() == 3
                && c.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;
        a.admin_set_channel_creator("QPL002", true).await.unwrap();
        until("Newbie may create channels", 10, || async {
            b.channel_can_create().await
        })
        .await;
        until("Carol's device knows about the grant", 10, || async {
            c.directory_view().await.channel_grants.len() == 1
        })
        .await;
        let id = b
            .channel_create(CreateChannelRequest {
                department_id: "DEV".into(),
                name: "Releases".into(),
                description: "Build talk".into(),
            })
            .await
            .unwrap();
        until("Carol has the channel", 10, || async {
            c.group_info(&id).await.is_ok()
        })
        .await;
        b.send_message(&id, "before the rename", None)
            .await
            .unwrap();
        wait_texts(&c, &id, &["before the rename"], 10).await;

        // What the panel is told: where the members come from, who made it, and
        // who may change it.
        let hers = c.group_info(&id).await.unwrap();
        assert_eq!(hers.kind, "channel");
        assert_eq!(hers.name, "Releases");
        assert_eq!(hers.created_by, "QPL002");
        assert_eq!(hers.created_by_name, "Newbie");
        assert_eq!(hers.department_name.as_deref(), Some("DEV"));
        assert_eq!(hers.my_role.as_deref(), Some("member"));
        assert_eq!(hers.members.len(), 2);
        assert!(hers.members.iter().all(|m| m.role == "member"));
        assert!(!hers.can_edit && hers.avatar.is_none());
        assert!(b.group_info(&id).await.unwrap().can_edit);

        // Another member of the department is refused, and nothing is changed.
        let events = c.dump_events(&id).await.unwrap();
        let refused = c
            .group_update(&id, Some("Carol's".into()), None, None)
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("created the channel"),
            "{refused}"
        );
        assert!(c
            .group_update(&id, None, Some("mine now".into()), None)
            .await
            .is_err());
        let picture = picture_file(files.path(), "logo.png", 90);
        assert!(c
            .group_set_picture(&id, Some(picture.clone()))
            .await
            .is_err());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(c.dump_events(&id).await.unwrap(), events);
        assert_eq!(b.dump_events(&id).await.unwrap(), events);
        for core in [&b, &c] {
            let info = core.group_info(&id).await.unwrap();
            assert_eq!(
                (info.name.as_str(), info.description.as_str()),
                ("Releases", "Build talk")
            );
            assert!(info.avatar.is_none());
        }

        // The creator renames it, describes it and gives it a picture.
        b.group_update(
            &id,
            Some("Release notes".into()),
            Some("What shipped".into()),
            None,
        )
        .await
        .unwrap();
        b.group_set_picture(&id, Some(picture)).await.unwrap();
        let stored = stored_picture(&b, &id).await.expect("stored on B");
        until(
            "Carol sees the new name, description and picture",
            10,
            || async {
                let info = c.group_info(&id).await.unwrap();
                info.name == "Release notes"
                    && info.description == "What shipped"
                    && stored_picture(&c, &id).await.as_ref() == Some(&stored)
            },
        )
        .await;
        // A channel has no permissions, whoever asks.
        assert!(b
            .group_update(
                &id,
                None,
                None,
                Some(crate::api::messaging::GroupPermissionsView::default())
            )
            .await
            .is_err());
        // Saving the same again is not a change.
        let count = b.dump_events(&id).await.unwrap().len();
        b.group_update(
            &id,
            Some("Release notes".into()),
            Some("What shipped".into()),
            None,
        )
        .await
        .unwrap();
        assert_eq!(b.dump_events(&id).await.unwrap().len(), count);

        // The same conversation, members and messages as before, on both devices.
        c.send_message(&id, "after the rename", None).await.unwrap();
        for core in [&b, &c] {
            wait_texts(core, &id, &["before the rename", "after the rename"], 10).await;
            let list = core.conversations().await;
            let channels: Vec<_> = list.iter().filter(|v| v.row.kind == "channel").collect();
            assert_eq!(channels.len(), 1);
            assert_eq!(channels[0].row.conversation_id.to_string(), id);
            assert_eq!(channels[0].display_title, "Release notes");
            assert_eq!(channels[0].row.members.len(), 2);
            assert!(channels[0].row.avatar.is_some());
            assert!(channels[0].i_am_member);
        }
        // Membership is still the directory's business, not the panel's.
        assert!(b.group_add_member(&id, "QPL001").await.is_err());
        assert!(b.group_remove_member(&id, "QPL003").await.is_err());
        // The administrator is not in DEV, so that computer does not hold the
        // channel at all.
        assert!(a.group_info(&id).await.is_err());

        a.shutdown().await;
        b.shutdown().await;
        c.shutdown().await;
    }

    /// Stage 8, finding 4. Knowing the SHA-256 of a file is not a way to get it.
    /// Carol is in no conversation that carries Newbie's two files; her changed
    /// program posts a message to Newbie that names their hashes. On Newbie's
    /// device that is a request like any other (waiting, although the bytes are on
    /// its disk), Newbie's file server gives Carol nothing, and it still gives her
    /// nothing after Newbie accepted the "file" (which then completes from the
    /// bytes already here, with nobody reachable).
    #[tokio::test]
    async fn a_file_is_not_given_to_someone_who_only_names_its_hash() {
        use qtonz_proto::cbor;
        use qtonz_proto::events::{AttachmentMeta, EventKind, MessageCreated};
        let (da, db, dc, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let c = join_org(&a, dc.path(), "third-pc", "QPL003", "Carol").await;
        until("everyone is connected to everyone", 30, || async {
            b.users().await.len() == 3
                && b.connected_peers().await.len() == 2
                && c.connected_peers().await.len() == 2
        })
        .await;

        // Admin sends Newbie a file, which Newbie accepts; Newbie keeps another in
        // Notes to Self. Carol sees neither conversation.
        let ab = a.open_dm("QPL002").await.unwrap();
        let secret = pattern(120_000, 3);
        let secret_msg = send(&a, &ab, work.path(), "salaries.bin", &secret).await;
        wait_state(&b, &ab, "salaries.bin", "remote", 15).await;
        let secret_id = attachment_of(&b, &ab, "salaries.bin")
            .await
            .unwrap()
            .attachment_id;
        b.download_attachment(&secret_msg, &secret_id.to_hex())
            .await
            .unwrap();
        wait_state(&b, &ab, "salaries.bin", "local", 20).await;
        let notes = b.notes_open().await.unwrap();
        let diary = pattern(40_000, 5);
        send(&b, &notes, work.path(), "diary.bin", &diary).await;
        let diary_id = attachment_of(&b, &notes, "diary.bin")
            .await
            .unwrap()
            .attachment_id;
        assert!(a.messages(&notes, None, 10).await.unwrap().is_empty());

        // The bait: a message of Carol's to Newbie naming both hashes.
        let cb = c.open_dm("QPL002").await.unwrap();
        let named = |id, name: &str, size: usize| AttachmentMeta {
            id,
            name: name.into(),
            size: size as u64,
            mime: "application/octet-stream".into(),
            width: None,
            height: None,
            thumb: vec![],
        };
        let body = MessageCreated {
            text: String::new(),
            mentions: vec![],
            reply_to: None,
            attachments: vec![
                named(secret_id, "holiday.bin", secret.len()),
                named(diary_id, "cat.bin", diary.len()),
            ],
            forwarded_from: None,
        };
        let bait = c
            .author(
                AppCore::parse_conv(&cb).unwrap(),
                EventKind::MessageCreated,
                cbor::encode(&body).unwrap(),
            )
            .await
            .unwrap()
            .to_string();
        until("the bait reaches Newbie", 15, || async {
            attachment_of(&b, &cb, "cat.bin").await.is_some()
        })
        .await;
        // A request that waits for an answer, like any file from somebody else.
        for name in ["holiday.bin", "cat.bin"] {
            assert_eq!(
                attachment_of(&b, &cb, name).await.unwrap().state,
                "remote",
                "{name}: having the bytes is not having accepted them here"
            );
        }
        let waiting = |core: Arc<AppCore>, conv: String| async move {
            core.conversations()
                .await
                .into_iter()
                .find(|v| v.row.conversation_id.to_string() == conv)
                .map(|v| v.row.pending_files)
        };
        assert_eq!(waiting(b.clone(), cb.clone()).await, Some(2));

        // Carol asks Newbie's file server for them, as a member of that conversation.
        let ask = |name: &'static str, id: qtonz_proto::ContentHash| {
            let (c, cb, bait) = (c.clone(), cb.clone(), bait.clone());
            async move {
                c.download_attachment(&bait, &id.to_hex()).await.unwrap();
                until("Carol's request has ended", 20, || async {
                    c.transfers().is_empty()
                        && attachment_of(&c, &cb, name)
                            .await
                            .is_some_and(|x| x.state != "downloading")
                })
                .await;
                assert_eq!(
                    attachment_of(&c, &cb, name).await.unwrap().state,
                    "failed",
                    "{name} was handed over"
                );
                assert!(c.blobs.find(&id).is_none(), "{name} is on Carol's disk");
            }
        };
        ask("holiday.bin", secret_id).await;
        ask("cat.bin", diary_id).await;

        // Newbie is talked into accepting one. It is complete at once, from the
        // bytes that are here, and is copied for the user like any received file...
        b.download_attachment(&bait, &secret_id.to_hex())
            .await
            .unwrap();
        let row = attachment_of(&b, &cb, "holiday.bin").await.unwrap();
        assert_eq!(row.state, "local");
        assert!(b.transfers().is_empty());
        wait_file(
            std::path::Path::new(row.received_path.as_deref().unwrap()),
            &secret,
        )
        .await;
        wait_answer(&c, &cb, "holiday.bin", "QPL002", "completed").await;
        assert_eq!(waiting(b.clone(), cb.clone()).await, Some(1));
        // ...and that still shares nothing: no member of this conversation ever
        // gave Newbie those bytes here, so Newbie does not give them out here.
        ask("holiday.bin", secret_id).await;
        // The other conversations are as they were.
        assert_eq!(
            attachment_of(&b, &ab, "salaries.bin").await.unwrap().state,
            "local"
        );
        assert_eq!(
            attachment_of(&b, &cb, "cat.bin").await.unwrap().state,
            "remote"
        );

        // With nobody reachable, accepting a file whose bytes are here still works.
        c.shutdown().await;
        a.shutdown().await;
        until("Newbie is alone", 15, || async {
            b.connected_peers().await.is_empty()
        })
        .await;
        b.download_attachment(&bait, &diary_id.to_hex())
            .await
            .unwrap();
        assert_eq!(
            attachment_of(&b, &cb, "cat.bin").await.unwrap().state,
            "local"
        );
        b.shutdown().await;
    }

    /// Stage 8, finding 6. The same file in two conversations is two requests:
    /// declining, accepting and receiving it in one says nothing about the other,
    /// on this device and to the sender.
    #[tokio::test]
    async fn a_file_answered_in_one_conversation_is_not_answered_in_the_other() {
        use crate::api::messaging::CreateGroupRequest;
        let (da, db, work) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let ab = a.open_dm("QPL002").await.unwrap();
        let group = a
            .create_group(CreateGroupRequest {
                name: "Pair".into(),
                description: String::new(),
                members: vec!["QPL002".into()],
                permissions: None,
            })
            .await
            .unwrap();
        until("B has the group", 15, || async {
            b.conversations()
                .await
                .iter()
                .any(|v| v.row.conversation_id.to_string() == group)
        })
        .await;
        let bytes = pattern(90_000, 7);
        let direct = send(&a, &ab, work.path(), "plan.bin", &bytes).await;
        let in_group = send(&a, &group, work.path(), "plan.bin", &bytes).await;
        wait_state(&b, &ab, "plan.bin", "remote", 15).await;
        wait_state(&b, &group, "plan.bin", "remote", 15).await;
        let id = attachment_of(&b, &ab, "plan.bin")
            .await
            .unwrap()
            .attachment_id
            .to_hex();
        let state = |conv: String| {
            let b = b.clone();
            async move { attachment_of(&b, &conv, "plan.bin").await.unwrap().state }
        };

        // Declined in the direct conversation: the group's request still waits,
        // and the sender is told about the one that was answered.
        b.decline_attachment(&direct, &id).await.unwrap();
        assert_eq!(state(ab.clone()).await, "declined");
        assert_eq!(state(group.clone()).await, "remote");
        wait_answer(&a, &ab, "plan.bin", "QPL002", "declined").await;
        assert!(answers(&a, &group, "plan.bin").await.is_empty());

        // Accepted and received in the group: the direct one stays declined.
        b.download_attachment(&in_group, &id).await.unwrap();
        wait_state(&b, &group, "plan.bin", "local", 20).await;
        wait_answer(&a, &group, "plan.bin", "QPL002", "completed").await;
        assert_eq!(state(ab.clone()).await, "declined");
        assert_eq!(
            answers(&a, &ab, "plan.bin").await,
            vec![("QPL002".to_string(), "declined".to_string())]
        );
        assert_eq!(b.received_files().await.len(), 1);

        // "Accept anyway" there: complete at once, and only now told as received.
        b.download_attachment(&direct, &id).await.unwrap();
        assert_eq!(state(ab.clone()).await, "local");
        wait_answer(&a, &ab, "plan.bin", "QPL002", "completed").await;
        until("both copies are listed", 10, || async {
            b.received_files().await.len() == 2
        })
        .await;
        a.shutdown().await;
        b.shutdown().await;
    }

    /// Stage 8, finding 1. The ids of Notes to Self and of a direct conversation
    /// can be computed by anybody. If a conversation of another kind is stored
    /// under one, opening the notes or the direct conversation is an error and
    /// nothing is written into it.
    #[tokio::test]
    async fn a_conversation_squatting_on_a_computed_id_is_an_error() {
        let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (a, b) = enrolled_pair(da.path(), db.path()).await;
        let me = b.employee_id().unwrap();
        let notes = qtonz_proto::ConversationId::for_notes(&me);
        let dm = qtonz_proto::ConversationId::for_dm(&me, &a.employee_id().unwrap());
        let them = a.employee_id().unwrap().to_string();
        b.store
            .run(move |c| {
                for conv in [notes, dm] {
                    qtonz_store::repo::groups::create_shell(c, &conv, 1)?;
                    for who in [me.as_str(), them.as_str()] {
                        c.execute(
                            "INSERT INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms) VALUES (?1, ?2, 'member', 0, 1)",
                            (&conv, who),
                        )?;
                    }
                }
                Ok(())
            })
            .await
            .unwrap();
        let events = b.dump_events(&notes.to_string()).await.unwrap().len();
        let err = b.notes_open().await.unwrap_err().to_string();
        assert!(err.contains("nothing was written"), "{err}");
        assert!(b.notes_id().await.is_none());
        let err = b.open_dm("QPL001").await.unwrap_err().to_string();
        assert!(err.contains("nothing was written"), "{err}");
        assert!(b.send_dm("QPL001", "hello").await.is_err());
        assert_eq!(
            b.dump_events(&notes.to_string()).await.unwrap().len(),
            events
        );
        assert!(b.dump_events(&dm.to_string()).await.unwrap().is_empty());
        a.shutdown().await;
        b.shutdown().await;
    }

    /// Module E9: a start that cannot succeed says which step failed and why.
    #[tokio::test]
    async fn startup_failure_names_the_step() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_data_dir(dir.path());
        paths.ensure().unwrap();
        // Something that is not a database where the database should be.
        std::fs::create_dir_all(&paths.db_path).unwrap();
        std::env::set_var("QTONZ_NO_KEYCHAIN", "1");
        let (opts, seen) = collecting(Duration::ZERO, Duration::ZERO);
        assert!(AppCore::start_with(paths, opts).await.is_err());
        let last = seen.lock().unwrap().last().cloned().unwrap();
        assert_eq!(
            (last.step, last.state),
            (StartupStep::Database, StepState::Failed)
        );
        assert!(!last.detail.is_empty());
        assert_eq!(outcome(&seen, StartupStep::Config).state, StepState::Done);
    }
}
