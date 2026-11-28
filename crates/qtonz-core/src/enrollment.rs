//! Enrollment (`docs/05` §4): the administrator side (restricted sessions, SAS,
//! approve/reject, pre-auth auto-approval) and the joining side (find an admin,
//! request, show SAS, wait, apply the approval).

use crate::api::identity::{JoinRequest, PendingEnrollment, PendingSas};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail};
use qtonz_identity::authorization::AuthorizationRequest;
use qtonz_identity::{preauth, DeviceAuthorization};
use qtonz_net::transport::enroll::{
    self, AdminEnrollSession, EnrollError, RestrictedSession, ENROLL_TTL,
};
use qtonz_proto::enroll::{EnrollApproved, EnrollChallenge, EnrollRequest};
use qtonz_proto::peers::{PeerAddr, PeerEntry, PeerSource};
use qtonz_proto::policy::PolicyKind;
use qtonz_proto::{DeviceId, EmployeeId};
use qtonz_store::repo::{audit, identity as identity_repo, policy as policy_repo};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

#[derive(Default)]
pub struct JoinProgress {
    pub sas: Option<PendingSas>,
    pub message: Option<String>,
    pub cancel: Option<CancellationToken>,
}

#[derive(Default)]
pub struct EnrollmentState {
    /// Requests waiting for an administrator: the session, when it arrived, and why
    /// it was not registered automatically (empty with automatic registration off).
    pub(crate) admin_sessions: Mutex<HashMap<String, (AdminEnrollSession, Instant, String)>>,
    /// When employees were registered automatically, for the hourly limit.
    pub(crate) auto_times: StdMutex<Vec<Instant>>,
    pub(crate) join_task: StdMutex<Option<JoinHandle<()>>>,
    pub(crate) join: StdRwLock<JoinProgress>,
}

const RETRY_EVERY: Duration = Duration::from_secs(10);

impl AppCore {
    /* ------------------------------------------------------- admin side */

    pub(crate) fn spawn_restricted_consumer(
        self: &Arc<Self>,
        mut rx: mpsc::Receiver<RestrictedSession>,
    ) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(session) = rx.recv().await {
                let Some(core) = weak.upgrade() else { break };
                tokio::spawn(async move { core.handle_restricted(session).await });
            }
        });
    }

    async fn handle_restricted(self: Arc<Self>, session: RestrictedSession) {
        let remote = session.remote;
        if !self.has_org_key() || !self.trust.accepts_enrollment() {
            enroll::reject_session(
                session,
                "this device is not accepting enrollment; connect to an administrator device",
            )
            .await;
            return;
        }
        let local = self.trust.local();
        let Some(org_pubkey) = local.org_pubkey else {
            enroll::reject_session(session, "administrator device is not initialised").await;
            return;
        };
        let me = self.key.device_id();
        let org_id = local.org_id;
        let nonce = rand_nonce();
        let s = match AdminEnrollSession::open(session, move |req| EnrollChallenge {
            request_id: req.request_id,
            org_id,
            org_pubkey: org_pubkey.to_vec(),
            admin_device_id: me,
            nonce: nonce.to_vec(),
        })
        .await
        {
            Ok(s) => s,
            Err(e) => {
                warn!(%remote, "enrollment session failed before the challenge: {e}");
                return;
            }
        };
        let request_id = s.request.request_id.to_string();
        let now = qtonz_store::now_ms();
        let row = policy_repo::EnrollmentRow {
            request_id: request_id.clone(),
            device_id: s.device_id,
            device_pubkey: s.request.device_pubkey.clone(),
            // Nothing the joining device says about an employee ID is used.
            requested_employee: None,
            requested_name: Some(s.request.display_name.clone()),
            device_name: Some(s.request.device_name.clone()),
            platform: Some(s.request.platform.clone()),
            remote_addr: Some(remote.to_string()),
            sas_code: Some(s.sas.clone()),
            state: "pending".into(),
            decided_by: None,
            created_ms: now,
        };
        let row2 = row.clone();
        let _ = self
            .store
            .run(move |c| policy_repo::upsert_enrollment(c, &row2))
            .await;
        let _ = self
            .store
            .run({
                let dev = s.device_id;
                move |c| {
                    audit::log(
                        c,
                        now,
                        "security",
                        "enroll_request",
                        Some(&dev),
                        None,
                        Some(&remote.to_string()),
                        None,
                        "info",
                    )
                }
            })
            .await;
        info!(%remote, name = %s.request.display_name, sas = %s.sas, "enrollment request received");

        // Pre-authorization token: approve automatically when it matches (doc 05 §4.2).
        if let Some(token) = s.request.token.clone() {
            let dir = self.current_directory().await;
            let hash = preauth::token_hash(&token);
            let matching = dir
                .preauth
                .iter()
                // The token alone names the employee; the request does not.
                .find(|p| p.token_hash == hash && p.expires_ms > crate::now_ms())
                .cloned();
            if let Some(p) = matching {
                let req = AuthorizationRequest {
                    employee_id: p.employee_id.clone(),
                    display_name: if p.display_name.is_empty() {
                        s.request.display_name.clone()
                    } else {
                        p.display_name.clone()
                    },
                    department_id: p.department_id.clone(),
                    designation: p.designation.clone(),
                    roles: vec![],
                    device_name: s.request.device_name.clone(),
                    platform: s.request.platform.clone(),
                    expires_days: None,
                };
                match self.finish_approval(s, &req, "preauth-token").await {
                    Ok(_) => info!("enrollment auto-approved by pre-authorization token"),
                    Err(e) => warn!("pre-authorized enrollment failed: {e}"),
                }
                return;
            }
        }

        // Automatic registration (`docs/10` §4): no person compares a code. What this
        // device will not decide by itself stays in the list below.
        let mut held = String::new();
        if self.config.read().await.admin.auto_register {
            match self.auto_registration(&s.device_id, &s.request).await {
                crate::signup::AutoDecision::Register(req) => {
                    match self.finish_approval(s, &req, "automatic").await {
                        Ok(c) => info!(employee = %c.employee_id, "registered automatically"),
                        Err(e) => warn!("automatic registration failed: {e}"),
                    }
                    return;
                }
                crate::signup::AutoDecision::Refuse(reason) => {
                    let device_id = s.device_id;
                    let _ = s.reject(&reason).await;
                    let now = qtonz_store::now_ms();
                    let rid = request_id.clone();
                    let _ = self
                        .store
                        .run(move |c| {
                            policy_repo::decide_enrollment(c, &rid, "rejected", "automatic", now)?;
                            audit::log(
                                c,
                                now,
                                "security",
                                "enroll_rejected",
                                Some(&device_id),
                                None,
                                Some(&remote.to_string()),
                                Some(&reason),
                                "info",
                            )
                        })
                        .await;
                    return;
                }
                crate::signup::AutoDecision::Hold(why) => {
                    info!(%remote, "request left for an administrator: {why}");
                    held = why;
                }
            }
        }

        self.enroll
            .admin_sessions
            .lock()
            .await
            .insert(request_id.clone(), (s, Instant::now(), held));
        self.bus.emit(CoreEvent::EnrollmentsChanged(
            self.pending_enrollments().await,
        ));

        // Expire if nobody decides in time.
        let weak = Arc::downgrade(&self);
        tokio::spawn(async move {
            tokio::time::sleep(ENROLL_TTL).await;
            let Some(core) = weak.upgrade() else { return };
            let taken = core.enroll.admin_sessions.lock().await.remove(&request_id);
            if let Some((s, _, _)) = taken {
                let _ = s
                    .reject("no decision within the time limit; please try again")
                    .await;
                let now = qtonz_store::now_ms();
                let rid = request_id.clone();
                let _ = core
                    .store
                    .run(move |c| {
                        policy_repo::decide_enrollment(c, &rid, "expired", "timeout", now)
                    })
                    .await;
                core.bus.emit(CoreEvent::EnrollmentsChanged(
                    core.pending_enrollments().await,
                ));
            }
        });
    }

    async fn finish_approval(
        &self,
        session: AdminEnrollSession,
        req: &AuthorizationRequest,
        decided_by: &str,
    ) -> anyhow::Result<DeviceAuthorization> {
        let pk: [u8; 32] = session
            .request
            .device_pubkey
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("bad device public key"))?;
        if DeviceId::from_public_key(&pk) != session.device_id {
            bail!("request public key does not match the TLS identity");
        }
        let cert = self.issue_and_publish(&pk, req).await?;
        let dir_bytes = self
            .latest_document(PolicyKind::DirectorySnapshot)
            .await
            .map(|(_, b)| b)
            .unwrap_or_default();
        let pol_bytes = self
            .latest_document(PolicyKind::PolicyBundle)
            .await
            .map(|(_, b)| b)
            .unwrap_or_default();
        let rev_bytes = self
            .latest_document(PolicyKind::RevocationList)
            .await
            .map(|(_, b)| b)
            .unwrap_or_default();
        let seed_peers = self.seed_peers().await;
        let approved = EnrollApproved {
            request_id: session.request.request_id,
            auth_cert: cert.encode()?,
            directory_snapshot: dir_bytes,
            policy_bundle: pol_bytes,
            revocation_list: rev_bytes,
            seed_peers,
        };
        let request_id = session.request.request_id.to_string();
        let device_id = session.device_id;
        let remote = session.remote;
        let their_msg_port = session.hello.listen_ports.msg;
        session.approve(&approved).await?;
        let now = qtonz_store::now_ms();
        let by = decided_by.to_string();
        let emp = cert.employee_id.to_string();
        let _ = self
            .store
            .run(move |c| {
                policy_repo::decide_enrollment(c, &request_id, "approved", &by, now)?;
                audit::log(
                    c,
                    now,
                    "security",
                    "enroll_approved",
                    Some(&device_id),
                    Some(&emp),
                    Some(&remote.to_string()),
                    Some(&by),
                    "info",
                )
            })
            .await;
        // The new device will dial us; make sure we can dial it too.
        if let SocketAddr::V4(a) = remote {
            self.remember_address(device_id, SocketAddrV4::new(*a.ip(), their_msg_port));
        }
        self.peers.kick();
        self.bus.emit(CoreEvent::EnrollmentsChanged(
            self.pending_enrollments().await,
        ));
        self.bus.emit(CoreEvent::DirectoryChanged);
        Ok(cert)
    }

    async fn seed_peers(&self) -> Vec<PeerEntry> {
        let now = crate::now_ms();
        let mut out = Vec::new();
        for c in self.peers.connected().await {
            if let SocketAddr::V4(a) = c.remote {
                out.push(PeerEntry {
                    device_id: c.device_id(),
                    employee_id: Some(c.info.employee_id.clone()),
                    addrs: vec![PeerAddr {
                        ip: *a.ip(),
                        msg_port: c.info.listen_ports.msg,
                        file_port: c.info.listen_ports.file,
                    }],
                    last_seen_ms: now,
                    source: PeerSource::Direct,
                });
            }
        }
        out
    }

    /// Admin ▸ Pending devices ▸ Approve.
    pub async fn admin_approve(
        &self,
        request_id: &str,
        req: AuthorizationRequest,
    ) -> anyhow::Result<qtonz_identity::authorization::AuthorizationSummary> {
        // Checked before the waiting session is taken, so that a refusal leaves the
        // request where it is.
        {
            let dir = self.current_directory().await;
            let wanted = req.employee_id.trim();
            if wanted.is_empty() {
                self.require_registration_authority(&dir)?;
            } else if !dir.is_registered(wanted) {
                bail!("{wanted} is not a registered employee ID");
            }
        }
        let taken = self.enroll.admin_sessions.lock().await.remove(request_id);
        let Some((session, _, _)) = taken else {
            bail!("the request is no longer waiting (expired or the device disconnected)")
        };
        let by = self
            .trust
            .local()
            .employee_id
            .map(|e| e.to_string())
            .unwrap_or_else(|| "admin".into());
        let mut req = req;
        if req.device_name.trim().is_empty() {
            req.device_name = session.request.device_name.clone();
        }
        if req.platform.trim().is_empty() {
            req.platform = session.request.platform.clone();
        }
        // An empty employee ID means "a new employee": the next ID is allocated when
        // the authorization is issued. The name asked for is used for a new
        // employee only.
        if req.employee_id.trim().is_empty() && req.display_name.trim().is_empty() {
            req.display_name = session.request.display_name.clone();
        }
        let cert = self.finish_approval(session, &req, &by).await?;
        Ok(cert.summary())
    }

    pub async fn admin_reject(&self, request_id: &str, reason: &str) -> anyhow::Result<()> {
        let taken = self.enroll.admin_sessions.lock().await.remove(request_id);
        let Some((session, _, _)) = taken else {
            bail!("the request is no longer waiting")
        };
        let device_id = session.device_id;
        let _ = session
            .reject(if reason.trim().is_empty() {
                "rejected by administrator"
            } else {
                reason
            })
            .await;
        let now = qtonz_store::now_ms();
        let rid = request_id.to_string();
        let by = self
            .trust
            .local()
            .employee_id
            .map(|e| e.to_string())
            .unwrap_or_else(|| "admin".into());
        let reason = reason.to_string();
        let _ = self
            .store
            .run(move |c| {
                policy_repo::decide_enrollment(c, &rid, "rejected", &by, now)?;
                audit::log(
                    c,
                    now,
                    "security",
                    "enroll_rejected",
                    Some(&device_id),
                    None,
                    None,
                    Some(&reason),
                    "info",
                )
            })
            .await;
        self.bus.emit(CoreEvent::EnrollmentsChanged(
            self.pending_enrollments().await,
        ));
        Ok(())
    }

    pub async fn pending_enrollments(&self) -> Vec<PendingEnrollment> {
        let rows = self
            .store
            .run(|c| policy_repo::list_enrollments(c, Some("pending")))
            .await
            .unwrap_or_default();
        let live = self.enroll.admin_sessions.lock().await;
        rows.into_iter()
            .map(|row| {
                let l = live.get(&row.request_id);
                PendingEnrollment {
                    requested_designation: l
                        .map(|(s, _, _)| s.request.designation.clone())
                        .unwrap_or_default(),
                    held_reason: l.map(|(_, _, why)| why.clone()).unwrap_or_default(),
                    live: l.is_some(),
                    seconds_left: l
                        .map(|(_, t, _)| ENROLL_TTL.saturating_sub(t.elapsed()).as_secs())
                        .unwrap_or(0),
                    row,
                }
            })
            .filter(|p| p.live)
            .collect()
    }

    /* -------------------------------------------------------- join side */

    /// First-run ▸ Join organization. Runs in the background until approved,
    /// rejected or cancelled; progress is reported through `IdentityChanged`.
    pub async fn enroll_start(self: &Arc<Self>, req: JoinRequest) -> anyhow::Result<()> {
        if self.identity_state().await == "enrolled" {
            bail!("this device is already enrolled");
        }
        if req.display_name.trim().is_empty() {
            bail!("your name is required");
        }
        self.enroll_cancel().await;
        let now = qtonz_store::now_ms();
        self.store
            .run(move |c| identity_repo::set_enrollment_state(c, "pending", now))
            .await?;
        {
            let mut cfg = self.config.write().await;
            if cfg.device_name.trim().is_empty() {
                cfg.device_name = crate::config::default_device_name();
            }
        }
        let cancel = CancellationToken::new();
        {
            let mut j = self.enroll.join.write().unwrap();
            j.sas = None;
            j.message = Some("Looking for an administrator device…".into());
            j.cancel = Some(cancel.clone());
        }
        let core = self.clone();
        let task = tokio::spawn(async move { core.join_loop(req, cancel).await });
        *self.enroll.join_task.lock().unwrap() = Some(task);
        self.after_identity_change().await;
        Ok(())
    }

    pub async fn enroll_cancel(&self) {
        let (cancel, task) = {
            let c = self.enroll.join.write().unwrap().cancel.take();
            let t = self.enroll.join_task.lock().unwrap().take();
            (c, t)
        };
        if let Some(c) = cancel {
            c.cancel();
        }
        if let Some(t) = task {
            t.abort();
        }
        if self.identity_state().await == "pending" {
            let now = qtonz_store::now_ms();
            let _ = self
                .store
                .run(move |c| identity_repo::set_enrollment_state(c, "none", now))
                .await;
            {
                let mut j = self.enroll.join.write().unwrap();
                j.sas = None;
                j.message = None;
            }
            self.after_identity_change().await;
        }
    }

    async fn join_loop(self: Arc<Self>, req: JoinRequest, cancel: CancellationToken) {
        let request = EnrollRequest {
            request_id: uuid::Uuid::now_v7(),
            device_pubkey: self.key.public_key_bytes().to_vec(),
            // Sent empty: the registration authority allocates the ID (`docs/09` §2.4).
            employee_id: EmployeeId::new(""),
            display_name: req.display_name.trim().to_string(),
            device_name: self.config.read().await.device_name.clone(),
            platform: crate::platform::os_name().to_string(),
            nonce: rand_nonce().to_vec(),
            token: req.token.clone().filter(|t| !t.trim().is_empty()),
            designation: req
                .designation
                .as_deref()
                .map(crate::signup::clean_designation)
                .unwrap_or_default(),
        };
        loop {
            if cancel.is_cancelled() {
                return;
            }
            let candidates = self.enrollment_candidates(&req).await;
            if candidates.is_empty() {
                self.set_join_message("No administrator device found yet. Make sure one is running on this network, or enter its address.").await;
            }
            for addr in candidates {
                if cancel.is_cancelled() {
                    return;
                }
                self.set_join_message(&format!("Contacting {addr}…")).await;
                let me = self.clone();
                let on_sas = move |code: String, ch: EnrollChallenge| {
                    {
                        let mut j = me.enroll.join.write().unwrap();
                        j.sas = Some(PendingSas {
                            code: code.clone(),
                            admin_fingerprint: ch.admin_device_id.fingerprint(),
                            admin_addr: addr.to_string(),
                        });
                        j.message =
                            Some("Tell the administrator this code and wait for approval.".into());
                    }
                    // Remember where the administrator device is, so we can connect
                    // to it as soon as we are authorized.
                    if let SocketAddr::V4(a) = addr {
                        me.remember_address(ch.admin_device_id, a);
                    }
                    let me2 = me.clone();
                    tokio::spawn(async move { me2.after_identity_change().await });
                };
                let result = tokio::select! {
                    _ = cancel.cancelled() => return,
                    r = enroll::enroll(addr, &self.tls, &*self.auth, request.clone(), on_sas) => r,
                };
                match result {
                    Ok(approved) => match self.apply_enroll_approved(approved).await {
                        Ok(()) => {
                            info!("enrollment complete");
                            {
                                let mut j = self.enroll.join.write().unwrap();
                                j.sas = None;
                                j.message = None;
                                j.cancel = None;
                            }
                            self.after_identity_change().await;
                            return;
                        }
                        Err(e) => {
                            warn!("approval could not be applied: {e}");
                            self.set_join_message(&format!(
                                "Approval received but could not be applied: {e}"
                            ))
                            .await;
                        }
                    },
                    Err(EnrollError::Rejected(reason)) => {
                        warn!("enrollment rejected: {reason}");
                        {
                            let mut j = self.enroll.join.write().unwrap();
                            j.sas = None;
                            j.message = Some(format!("Rejected: {reason}"));
                            j.cancel = None;
                        }
                        let now = qtonz_store::now_ms();
                        let _ = self
                            .store
                            .run(move |c| identity_repo::set_enrollment_state(c, "none", now))
                            .await;
                        self.clear_signup().await;
                        self.after_identity_change().await;
                        return;
                    }
                    Err(EnrollError::Timeout(_)) => {
                        self.set_join_message("No decision within 10 minutes; retrying.")
                            .await;
                    }
                    Err(EnrollError::NotAccepting) => {
                        self.set_join_message(&format!(
                            "{addr} is not accepting enrollment; trying others."
                        ))
                        .await;
                    }
                    Err(e) => {
                        self.set_join_message(&format!("{addr}: {e}")).await;
                    }
                }
            }
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(RETRY_EVERY) => {}
            }
        }
    }

    async fn set_join_message(&self, msg: &str) {
        self.enroll.join.write().unwrap().message = Some(msg.to_string());
        self.after_identity_change().await;
    }

    /// Where to try enrolling: the configured admin host, then every discovered device
    /// that announced a non-zero organization (enrolled devices), then the rest.
    async fn enrollment_candidates(&self, req: &JoinRequest) -> Vec<SocketAddr> {
        let cfg = self.config.read().await.discovery.clone();
        let mut out: Vec<SocketAddr> = Vec::new();
        if let Some(host) = req.admin_host.as_ref().filter(|h| !h.trim().is_empty()) {
            let port = req.admin_port.unwrap_or(cfg.messaging_port);
            for ip in Self::resolve_v4(host).await {
                out.push(SocketAddr::V4(SocketAddrV4::new(ip, port)));
            }
        }
        let mut devices = self.devices().await;
        devices.sort_by_key(|d| (d.org_id.is_none(), !d.online));
        for d in devices {
            for a in &d.addresses {
                if let Ok(IpAddr::V4(ip)) = a.ip.parse::<IpAddr>() {
                    let sa = SocketAddr::V4(SocketAddrV4::new(ip, a.msg_port));
                    if !out.contains(&sa) {
                        out.push(sa);
                    }
                }
            }
        }
        out.truncate(20);
        out
    }

    async fn apply_enroll_approved(&self, approved: EnrollApproved) -> anyhow::Result<()> {
        let cert = DeviceAuthorization::decode(&approved.auth_cert)?;
        if cert.device_id != self.key.device_id() {
            bail!("the authorization is for another device");
        }
        let org_pubkey: [u8; 32] = cert
            .org_pubkey
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("bad organization key"))?;
        cert.verify(&org_pubkey, crate::now_ms())?;
        self.install_membership(&cert.org_id, &org_pubkey, &cert, false)
            .await?;
        // Registered: the name that was waiting is the directory's business now.
        self.clear_signup().await;
        for (label, bytes) in [
            ("directory", &approved.directory_snapshot),
            ("revocations", &approved.revocation_list),
            ("policy", &approved.policy_bundle),
        ] {
            if bytes.is_empty() {
                continue;
            }
            if let Err(e) = self.apply_document(bytes, None).await {
                warn!("could not apply {label} from approval: {e}");
            }
        }
        for p in &approved.seed_peers {
            for a in &p.addrs {
                self.remember_address(p.device_id, SocketAddrV4::new(a.ip, a.msg_port));
            }
        }
        let now = qtonz_store::now_ms();
        let dev = self.key.device_id();
        let emp = cert.employee_id.to_string();
        let _ = self
            .store
            .run(move |c| {
                audit::log(
                    c,
                    now,
                    "security",
                    "enrolled",
                    Some(&dev),
                    Some(&emp),
                    None,
                    None,
                    "info",
                )
            })
            .await;
        self.after_identity_change().await;
        self.peers.kick();
        Ok(())
    }
}

fn rand_nonce() -> [u8; 16] {
    let u = uuid::Uuid::new_v4();
    *u.as_bytes()
}
