//! Distribution of signed administrative documents (`docs/05` §7, `docs/02` §11):
//! verify under the pinned organization key, store, apply to the local tables,
//! acknowledge, and forward to peers that hold an older version.

use crate::api::identity::DocumentVersions;
use crate::app::AppCore;
use crate::bus::CoreEvent;
use crate::trust::{TrustEntry, TrustStatus};
use anyhow::{anyhow, Context};
use qtonz_identity::documents::{DirectorySnapshot, PolicyBundle, RevocationList, SignedDocument};
use qtonz_identity::DeviceAuthorization;
use qtonz_proto::hello::ByeReason;
use qtonz_proto::policy::{Policy, PolicyAck, PolicyKind};
use qtonz_proto::{DeviceId, Frame, FrameType};
use qtonz_store::repo::{
    audit, devices as devices_repo, directory as dir_repo, policy as policy_repo, settings,
};
use std::collections::HashSet;
use tracing::{info, warn};

/// What a policy bundle adds to discovery: one item per valid entry, either a
/// broadcast target or a manual peer. Entries that do not parse are skipped.
pub(crate) fn policy_additions(
    policy: &PolicyBundle,
) -> Vec<(
    Option<qtonz_net::BroadcastTarget>,
    Option<qtonz_net::ManualPeer>,
)> {
    let mut out = Vec::new();
    for cidr in &policy.broadcast_targets {
        if let Ok(net) = cidr.trim().parse::<ipnet::Ipv4Net>() {
            out.push((
                Some(qtonz_net::BroadcastTarget {
                    label: "Organization policy".into(),
                    network: net.trunc().to_string(),
                    broadcast: net.broadcast(),
                    enabled: true,
                }),
                None,
            ));
        }
    }
    for seed in &policy.seed_peers {
        let seed = seed.trim();
        if seed.is_empty() {
            continue;
        }
        // "host" or "host:messaging-port".
        let (host, port) = match seed.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok() && !h.is_empty() => {
                (h.to_string(), p.parse::<u16>().ok())
            }
            _ => (seed.to_string(), None),
        };
        let mut peer = qtonz_net::ManualPeer {
            label: "Organization policy".into(),
            host,
            ..Default::default()
        };
        if let Some(p) = port {
            peer.msg_port = p;
        }
        out.push((None, Some(peer)));
    }
    out
}

impl AppCore {
    pub(crate) fn our_versions(&self) -> DocumentVersions {
        let l = self.trust.local();
        DocumentVersions {
            directory: l.directory_version,
            revocation: l.revocation_version,
            policy: l.policy_version,
        }
    }

    pub(crate) async fn latest_document(&self, kind: PolicyKind) -> Option<(u64, Vec<u8>)> {
        let k = kind.as_str();
        self.store
            .run(move |c| policy_repo::latest_document(c, k))
            .await
            .ok()
            .flatten()
            .map(|(v, b)| (v as u64, b))
    }

    pub(crate) async fn current_directory(&self) -> DirectorySnapshot {
        let Some(pk) = self.trust.local().org_pubkey else {
            return DirectorySnapshot::default();
        };
        match self.latest_document(PolicyKind::DirectorySnapshot).await {
            Some((_, bytes)) => SignedDocument::decode(&bytes)
                .ok()
                .and_then(|d| {
                    d.verify_and_open::<DirectorySnapshot>(&pk, PolicyKind::DirectorySnapshot)
                        .ok()
                })
                .unwrap_or_default(),
            None => DirectorySnapshot::default(),
        }
    }

    pub(crate) async fn current_revocations(&self) -> RevocationList {
        let Some(pk) = self.trust.local().org_pubkey else {
            return RevocationList::default();
        };
        match self.latest_document(PolicyKind::RevocationList).await {
            Some((_, bytes)) => SignedDocument::decode(&bytes)
                .ok()
                .and_then(|d| {
                    d.verify_and_open::<RevocationList>(&pk, PolicyKind::RevocationList)
                        .ok()
                })
                .unwrap_or_default(),
            None => RevocationList::default(),
        }
    }

    /// The policy bundle currently in force (defaults until an admin publishes one).
    pub async fn current_policy(&self) -> PolicyBundle {
        let Some(pk) = self.trust.local().org_pubkey else {
            return PolicyBundle::default();
        };
        match self.latest_document(PolicyKind::PolicyBundle).await {
            Some((_, bytes)) => SignedDocument::decode(&bytes)
                .ok()
                .and_then(|d| {
                    d.verify_and_open::<PolicyBundle>(&pk, PolicyKind::PolicyBundle)
                        .ok()
                })
                .unwrap_or_default(),
            None => PolicyBundle::default(),
        }
    }

    /// Verify, store and apply a signed document. `Ok(true)` when it was new.
    pub(crate) async fn apply_document(
        &self,
        bytes: &[u8],
        from: Option<DeviceId>,
    ) -> anyhow::Result<bool> {
        let doc = SignedDocument::decode(bytes).context("decoding document")?;
        let local = self.trust.local();
        let org_pubkey = local
            .org_pubkey
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let now = qtonz_store::now_ms();
        let is_new = {
            let row = policy_repo::PolicyDoc {
                kind: doc.kind.as_str().into(),
                version: doc.version as i64,
                payload: bytes.to_vec(),
                issued_ms: doc.issued_ms as i64,
                issued_by_device: doc.issued_by,
                received_from: from,
            };
            // Verify before storing: a bad signature must never be persisted.
            match doc.kind {
                PolicyKind::DirectorySnapshot => {
                    doc.verify_and_open::<DirectorySnapshot>(&org_pubkey, doc.kind)?;
                }
                PolicyKind::RevocationList => {
                    doc.verify_and_open::<RevocationList>(&org_pubkey, doc.kind)?;
                }
                PolicyKind::PolicyBundle => {
                    doc.verify_and_open::<PolicyBundle>(&org_pubkey, doc.kind)?;
                }
            }
            self.store
                .run(move |c| policy_repo::insert_document(c, &row, now))
                .await?
        };
        let current = match doc.kind {
            PolicyKind::DirectorySnapshot => local.directory_version,
            PolicyKind::RevocationList => local.revocation_version,
            PolicyKind::PolicyBundle => local.policy_version,
        };
        if !is_new || doc.version <= current {
            return Ok(false);
        }
        match doc.kind {
            PolicyKind::DirectorySnapshot => {
                let snap: DirectorySnapshot = doc.verify_and_open(&org_pubkey, doc.kind)?;
                self.apply_directory(&snap, doc.version, &org_pubkey)
                    .await?;
            }
            PolicyKind::RevocationList => {
                let list: RevocationList = doc.verify_and_open(&org_pubkey, doc.kind)?;
                self.apply_revocations(&list, doc.version).await?;
            }
            PolicyKind::PolicyBundle => {
                let bundle: PolicyBundle = doc.verify_and_open(&org_pubkey, doc.kind)?;
                self.apply_policy(&bundle, doc.version).await?;
            }
        }
        let kind = doc.kind.as_str().to_string();
        let version = doc.version;
        let issued_by = doc.issued_by;
        let _ = self
            .store
            .run(move |c| {
                audit::log(
                    c,
                    now,
                    "admin",
                    "policy_applied",
                    Some(&issued_by),
                    None,
                    Some(&format!("{kind} v{version}")),
                    from.map(|f| f.short()).as_deref(),
                    "info",
                )
            })
            .await;
        info!(kind = doc.kind.as_str(), version = doc.version, from = ?from.map(|d| d.short()), "document applied");
        self.bus
            .emit(CoreEvent::IdentityChanged(self.identity_status().await));
        self.bus.emit(CoreEvent::DirectoryChanged);
        self.forward_document(&doc, bytes, from).await;
        Ok(true)
    }

    async fn apply_directory(
        &self,
        snap: &DirectorySnapshot,
        version: u64,
        org_pubkey: &[u8; 32],
    ) -> anyhow::Result<()> {
        let now = qtonz_store::now_ms();
        let revoked = self.current_revocations().await;
        let revoked_serials: HashSet<u64> = revoked.entries.iter().map(|e| e.serial).collect();
        let mut device_rows = Vec::new();
        for raw in &snap.authorizations {
            match DeviceAuthorization::decode(raw) {
                Ok(cert) if cert.verify(org_pubkey, now as u64).is_ok() => {
                    let status = if revoked_serials.contains(&cert.serial) {
                        "revoked"
                    } else {
                        "active"
                    };
                    device_rows.push(devices_repo::DeviceRow {
                        device_id: cert.device_id,
                        pubkey: cert.device_pubkey.clone(),
                        employee_id: cert.employee_id.to_string(),
                        device_name: cert.device_name.clone(),
                        platform: Some(cert.platform.clone()),
                        auth_cert: raw.to_vec(),
                        auth_serial: cert.serial as i64,
                        auth_issued_ms: cert.issued_ms as i64,
                        auth_expires_ms: cert.expires_ms.map(|e| e as i64),
                        status: status.into(),
                        revoked_reason: None,
                        last_seen_ms: None,
                        trust: if status == "active" {
                            "active".into()
                        } else {
                            "revoked_by_policy".into()
                        },
                    });
                }
                Ok(cert) => {
                    warn!(device = %cert.device_id.short(), "directory carries an invalid authorization; ignored")
                }
                Err(e) => warn!("directory carries an undecodable authorization: {e}"),
            }
        }
        let employees = snap.employees.clone();
        let departments = snap.departments.clone();
        let org_name = snap.org_name.clone();
        let channel_grants: Vec<(String, u64, Option<u64>)> = snap
            .channel_grants
            .iter()
            .map(|g| (g.employee_id.clone(), g.granted_ms, g.revoked_ms))
            .collect();
        let v = version as i64;
        self.store
            .run(move |c| {
                for e in &employees {
                    dir_repo::upsert_user(
                        c,
                        &dir_repo::UserRow {
                            employee_id: e.employee_id.clone(),
                            display_name: e.display_name.clone(),
                            department_id: Some(e.department_id.clone()),
                            designation: Some(e.designation.clone()),
                            email: Some(e.email.clone()),
                            is_admin: e.is_admin,
                            status: e.status.clone(),
                            directory_version: v,
                        },
                        now,
                    )?;
                }
                for d in &departments {
                    dir_repo::upsert_department(
                        c,
                        &dir_repo::DepartmentRow {
                            department_id: d.department_id.clone(),
                            name: d.name.clone(),
                            description: Some(d.description.clone()),
                        },
                        v,
                        now,
                    )?;
                }
                dir_repo::prune_older_than(c, v)?;
                let mut keep = Vec::new();
                for row in &device_rows {
                    // Users referenced by authorizations must exist (FK).
                    if !employees.iter().any(|e| e.employee_id == row.employee_id) {
                        dir_repo::upsert_user(
                            c,
                            &dir_repo::UserRow {
                                employee_id: row.employee_id.clone(),
                                display_name: row.employee_id.clone(),
                                department_id: None,
                                designation: None,
                                email: None,
                                is_admin: false,
                                status: "active".into(),
                                directory_version: v,
                            },
                            now,
                        )?;
                    }
                    devices_repo::upsert_device(c, row, now)?;
                    keep.push(row.auth_serial);
                }
                devices_repo::mark_missing_as_revoked(c, &keep, now)?;
                qtonz_store::repo::channels::replace_grants(c, &channel_grants)?;
                settings::set(c, "org_name", &org_name, "policy", now)?;
                Ok(())
            })
            .await?;
        *self.org_name.write().await = snap.org_name.clone();
        self.trust.update_local(|l| {
            l.directory_version = version;
            // Refresh our own display name / admin flag from the directory.
            if let Some(me) = l.employee_id.clone() {
                if let Some(rec) = snap.employees.iter().find(|e| e.employee_id == me.as_str()) {
                    l.display_name = rec.display_name.clone();
                    l.is_admin = l.is_admin || rec.is_admin;
                }
            }
        });
        self.load_trust_from_store().await;
        self.drop_untrusted_connections().await;
        self.peers.kick();
        // Department channels take their members from what was just stored.
        self.channels_follow_directory().await;
        Ok(())
    }

    /// Close every live connection to a device the trust table no longer accepts
    /// (its employee was deactivated, its authorization left the directory). New
    /// connections are refused by the TLS layer; this ends the ones already open.
    pub(crate) async fn drop_untrusted_connections(&self) {
        use qtonz_net::transport::{TrustDecision, TrustOracle};
        for c in self.peers.connected().await {
            let id = c.device_id();
            if self.trust.check(&id) != TrustDecision::Trusted {
                info!(device = %id.short(), "closing the connection to a device that is no longer authorized");
                self.peers.disconnect(&id, ByeReason::RevokedYou).await;
            }
        }
    }

    async fn apply_revocations(&self, list: &RevocationList, version: u64) -> anyhow::Result<()> {
        let now = qtonz_store::now_ms();
        let rows: Vec<policy_repo::RevocationRow> = list
            .entries
            .iter()
            .filter_map(|e| {
                Some(policy_repo::RevocationRow {
                    auth_serial: e.serial as i64,
                    device_id: DeviceId::from_hex(&e.device_id).ok()?,
                    employee_id: e.employee_id.clone(),
                    reason: Some(e.reason.clone()),
                    revoked_ms: e.revoked_ms as i64,
                })
            })
            .collect();
        let ids: Vec<(DeviceId, String)> = rows
            .iter()
            .map(|r| (r.device_id, r.reason.clone().unwrap_or_default()))
            .collect();
        let v = version as i64;
        self.store
            .run(move |c| {
                policy_repo::replace_revocations(c, v, &rows)?;
                for (id, reason) in &ids {
                    devices_repo::set_device_status(c, id, "revoked", Some(reason), now)?;
                }
                Ok(())
            })
            .await?;
        for e in &list.entries {
            self.trust.revoke_serial(e.serial);
        }
        self.trust.update_local(|l| l.revocation_version = version);
        // Our own authorization revoked? Keep running; peers will refuse us.
        let mine = DeviceAuthorization::decode(&self.trust.local().auth_cert).ok();
        if let Some(c) = mine {
            if list.entries.iter().any(|e| e.serial == c.serial) {
                warn!("this device's authorization has been revoked by an administrator");
            }
        }
        // Drop live connections to revoked devices within the same second.
        for e in &list.entries {
            if let Ok(id) = DeviceId::from_hex(&e.device_id) {
                if self.peers.is_connected(&id).await {
                    info!(device = %id.short(), "disconnecting revoked device");
                    self.peers.disconnect(&id, ByeReason::RevokedYou).await;
                }
            }
        }
        // Nothing will ever be delivered to a revoked device: stop queueing for it.
        for e in &list.entries {
            if let Ok(id) = DeviceId::from_hex(&e.device_id) {
                let engine = self.sync_engine();
                match tokio::task::spawn_blocking(move || engine.drop_device(id)).await {
                    Ok(Ok(n)) if n > 0 => {
                        info!(device = %id.short(), dropped = n, "queue entries for a revoked device removed")
                    }
                    Ok(Err(e)) => warn!("could not clear the queue of a revoked device: {e}"),
                    _ => {}
                }
            }
        }
        self.load_trust_from_store().await;
        Ok(())
    }

    async fn apply_policy(&self, bundle: &PolicyBundle, version: u64) -> anyhow::Result<()> {
        let now = qtonz_store::now_ms();
        let b = bundle.clone();
        self.store
            .run(move |c| settings::set(c, "policy_bundle", &b, "policy", now))
            .await?;
        self.trust.update_local(|l| l.policy_version = version);
        // Networks and peers named by the organization take effect at once, on top
        // of what this device has configured itself.
        self.apply_effective_discovery().await;
        Ok(())
    }

    /// This device's discovery settings plus what the organization policy adds:
    /// broadcast networks (CIDR) and seed peers (`host` or `host:port`). The user's
    /// own entries are never removed or changed by policy. Ports in the policy are
    /// not applied (see `docs/05` §10a).
    pub(crate) async fn effective_discovery(&self) -> qtonz_net::DiscoveryConfig {
        let mut d = self.config.read().await.discovery.clone();
        let policy = self.current_policy().await;
        for (target, peer) in policy_additions(&policy) {
            if let Some(t) = target {
                if !d
                    .broadcast_targets
                    .iter()
                    .any(|x| x.broadcast == t.broadcast)
                {
                    d.broadcast_targets.push(t);
                }
            }
            if let Some(p) = peer {
                if !d.manual_peers.iter().any(|x| x.host == p.host) {
                    d.manual_peers.push(p);
                }
            }
        }
        d
    }

    /// Push the effective discovery settings to the running engine.
    pub(crate) async fn apply_effective_discovery(&self) {
        let d = self.effective_discovery().await;
        self.apply_discovery_config(&d).await;
        self.refresh_unicast_targets().await;
    }

    /// Rebuild the in-memory trust table from the store.
    pub(crate) async fn load_trust_from_store(&self) {
        let data = self
            .store
            .run(|c| {
                let devices = devices_repo::list_devices(c)?;
                let revoked = policy_repo::revoked_serials(c)?;
                let users = dir_repo::list_users(c)?;
                Ok((devices, revoked, users))
            })
            .await;
        let Ok((devices, revoked, users)) = data else {
            return;
        };
        let mut entries = Vec::new();
        for d in devices {
            let Ok(pk) = <[u8; 32]>::try_from(d.pubkey.as_slice()) else {
                continue;
            };
            let cert = DeviceAuthorization::decode(&d.auth_cert).ok();
            let status = match (d.trust.as_str(), d.status.as_str()) {
                ("blocked_local", _) => TrustStatus::Blocked,
                (_, "active") => TrustStatus::Trusted,
                _ => TrustStatus::Revoked,
            };
            entries.push(TrustEntry {
                device_id: d.device_id,
                pubkey: pk,
                employee_id: qtonz_proto::EmployeeId::new(&d.employee_id),
                display_name: cert
                    .as_ref()
                    .map(|c| c.display_name.clone())
                    .unwrap_or_else(|| d.employee_id.clone()),
                device_name: d.device_name,
                is_admin: cert.as_ref().map(|c| c.is_admin()).unwrap_or(false),
                serial: d.auth_serial as u64,
                status,
            });
        }
        let revoked: HashSet<u64> = revoked.into_iter().map(|s| s as u64).collect();
        let deactivated: HashSet<String> = users
            .into_iter()
            .filter(|u| u.status != "active")
            .map(|u| u.employee_id)
            .collect();
        self.trust.replace(entries, revoked, deactivated);
    }

    async fn forward_document(&self, doc: &SignedDocument, bytes: &[u8], from: Option<DeviceId>) {
        let frame = match Frame::new(
            FrameType::Policy,
            &Policy {
                kind: doc.kind,
                version: doc.version,
                payload: bytes.to_vec(),
            },
        ) {
            Ok(f) => f,
            Err(_) => return,
        };
        let peers = self.peers.connected().await;
        let versions = self.peer_versions.read().await.clone();
        for p in peers {
            let id = p.device_id();
            if Some(id) == from {
                continue;
            }
            let theirs = versions.get(&id).map(|v| match doc.kind {
                PolicyKind::DirectorySnapshot => v.directory,
                PolicyKind::RevocationList => v.revocation,
                PolicyKind::PolicyBundle => v.policy,
            });
            if theirs.unwrap_or(0) < doc.version {
                let _ = p.send(frame.clone()).await;
            }
        }
    }

    /// After a peer connects: remember its versions and push anything it lacks.
    pub(crate) async fn push_documents_to(&self, device_id: DeviceId) {
        let theirs = self.peer_versions.read().await.get(&device_id).cloned();
        let ours = self.our_versions();
        for (kind, theirs_v, ours_v) in [
            (
                PolicyKind::DirectorySnapshot,
                theirs.as_ref().map(|t| t.directory).unwrap_or(0),
                ours.directory,
            ),
            (
                PolicyKind::RevocationList,
                theirs.as_ref().map(|t| t.revocation).unwrap_or(0),
                ours.revocation,
            ),
            (
                PolicyKind::PolicyBundle,
                theirs.as_ref().map(|t| t.policy).unwrap_or(0),
                ours.policy,
            ),
        ] {
            if ours_v > theirs_v {
                if let Some((v, bytes)) = self.latest_document(kind).await {
                    if let Ok(f) = Frame::new(
                        FrameType::Policy,
                        &Policy {
                            kind,
                            version: v,
                            payload: bytes,
                        },
                    ) {
                        self.peers.send(&device_id, f).await;
                    }
                }
            }
        }
    }

    pub(crate) async fn on_policy_frame(&self, from: DeviceId, policy: Policy) {
        match self.apply_document(&policy.payload, Some(from)).await {
            Ok(_) => {
                if let Ok(f) = Frame::new(
                    FrameType::PolicyAck,
                    &PolicyAck {
                        kind: policy.kind,
                        version: policy.version,
                    },
                ) {
                    self.peers.send(&from, f).await;
                }
                self.note_peer_version(from, policy.kind, policy.version)
                    .await;
            }
            Err(e) => {
                warn!(from = %from.short(), "rejected {} v{}: {e}", policy.kind.as_str(), policy.version);
                let now = qtonz_store::now_ms();
                let detail = e.to_string();
                let kind = policy.kind.as_str().to_string();
                let _ = self
                    .store
                    .run(move |c| {
                        audit::log(
                            c,
                            now,
                            "security",
                            "bad_document",
                            Some(&from),
                            None,
                            Some(&kind),
                            Some(&detail),
                            "warn",
                        )
                    })
                    .await;
            }
        }
    }

    pub(crate) async fn on_policy_ack(&self, from: DeviceId, ack: PolicyAck) {
        let now = qtonz_store::now_ms();
        let kind = ack.kind.as_str().to_string();
        let v = ack.version as i64;
        let _ = self
            .store
            .run(move |c| policy_repo::record_ack(c, &from, &kind, v, now))
            .await;
        self.note_peer_version(from, ack.kind, ack.version).await;
    }

    pub(crate) async fn note_peer_version(&self, device: DeviceId, kind: PolicyKind, version: u64) {
        let mut m = self.peer_versions.write().await;
        let e = m.entry(device).or_insert(DocumentVersions {
            directory: 0,
            revocation: 0,
            policy: 0,
        });
        match kind {
            PolicyKind::DirectorySnapshot => e.directory = e.directory.max(version),
            PolicyKind::RevocationList => e.revocation = e.revocation.max(version),
            PolicyKind::PolicyBundle => e.policy = e.policy.max(version),
        }
    }
}
