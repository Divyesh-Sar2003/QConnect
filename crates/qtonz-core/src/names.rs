//! Display names chosen by employees themselves (`docs/09` §2.8).
//!
//! An employee changes their own name on one of their devices. That device signs a
//! [`NameChange`] record with its own key; the record travels over the
//! authenticated connections like the signed documents do, and is handed on, so a
//! device that was off receives it when it next connects to anyone who has it.
//!
//! A device accepts a record only if the signing device is one it trusts *for that
//! same employee*. Nothing but the name can be changed this way. The highest
//! revision is the name in force. The registration authority writes an accepted
//! name into the next signed directory, so devices that join later get it from
//! there.

use crate::app::AppCore;
use crate::bus::CoreEvent;
use crate::trust::TrustStatus;
use anyhow::{anyhow, bail};
use qtonz_identity::name_change::{clean_name, name_problem, same_name, NameChange};
use qtonz_proto::policy::NameChanges;
use qtonz_proto::{DeviceId, Frame, FrameType};
use qtonz_store::repo::{audit, directory as dir_repo};
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use std::collections::HashMap;
use tracing::{debug, info, warn};
use ts_rs::TS;

/// An employee may change their name once in this time.
pub const NAME_CHANGE_INTERVAL_MS: u64 = 10 * 60 * 1000;
/// Records sent in one frame when a connection opens.
const RECORDS_PER_FRAME: usize = 200;

/// One name change as Administration lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NameChangeView {
    pub employee_id: String,
    pub old_name: String,
    pub new_name: String,
    #[ts(type = "number")]
    pub revision: u64,
    /// When the employee made the change, by the clock of their device.
    #[ts(type = "number")]
    pub changed_ms: i64,
    /// The device the change was made on.
    pub device_id: String,
    pub device_name: String,
    /// When this device received it.
    #[ts(type = "number")]
    pub received_ms: i64,
}

impl AppCore {
    /// Employee → (name, revision) of every name change this device holds.
    pub(crate) async fn name_overrides(&self) -> HashMap<String, (String, u64)> {
        self.store
            .run(dir_repo::name_changes)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.employee_id, (r.display_name, r.revision)))
            .collect()
    }

    /// Change this employee's own display name. Takes effect at once here and on
    /// every device as it receives the record.
    pub async fn change_display_name(&self, name: &str) -> anyhow::Result<()> {
        let local = self.trust.local();
        let (Some(me), Some(_)) = (local.employee_id.clone(), local.org_pubkey) else {
            bail!("this computer is not enrolled");
        };
        if let Some(p) = name_problem(name) {
            bail!("{p}");
        }
        let name = clean_name(name);
        let dir = self.current_directory().await;
        let Some(mine) = dir.employees.iter().find(|e| e.employee_id == me.as_str()) else {
            bail!("you are not listed in the directory this computer holds");
        };
        if mine.status != "active" {
            bail!("your account is not active");
        }
        if mine.display_name == name {
            bail!("that is already your name");
        }
        if dir.employees.iter().any(|e| {
            e.status == "active"
                && e.employee_id != me.as_str()
                && same_name(&e.display_name, &name)
        }) {
            bail!("another employee already uses this name");
        }
        let id = me.to_string();
        let last = self
            .store
            .run(move |c| dir_repo::name_change(c, &id))
            .await?;
        let now = crate::now_ms();
        if let Some(l) = &last {
            let since = now.saturating_sub(l.changed_ms as u64);
            if since < NAME_CHANGE_INTERVAL_MS {
                let wait = (NAME_CHANGE_INTERVAL_MS - since).div_ceil(60_000);
                bail!(
                    "you changed your name a moment ago; you can change it again in {wait} minute{}",
                    if wait == 1 { "" } else { "s" }
                );
            }
        }
        let revision = mine
            .name_revision
            .max(last.map(|l| l.revision).unwrap_or(0))
            + 1;
        let rec = NameChange::sign(&self.key, local.org_id, me.as_str(), &name, revision, now)?;
        if !self.accept_name_change(rec, None).await? {
            bail!("the change was not accepted; refresh and try again");
        }
        Ok(())
    }

    /// Check a name change and, if it is the newest for its employee, put it in
    /// force. `Ok(false)`: valid, but this device already has it or a newer one.
    pub(crate) async fn accept_name_change(
        &self,
        rec: NameChange,
        from: Option<DeviceId>,
    ) -> anyhow::Result<bool> {
        let local = self.trust.local();
        if local.org_pubkey.is_none() || rec.org_id != local.org_id {
            bail!("the record belongs to another organization");
        }
        if name_problem(&rec.display_name).is_some()
            || clean_name(&rec.display_name) != rec.display_name
        {
            bail!("the record carries a name that is not allowed");
        }
        // The signer must be a device this one trusts for that very employee.
        let pubkey = if rec.device_id == self.key.device_id() {
            if local.employee_id.as_ref().map(|e| e.as_str()) != Some(rec.employee_id.as_str()) {
                bail!(
                    "this device is not authorized for employee {}",
                    rec.employee_id
                );
            }
            self.key.public_key_bytes()
        } else {
            let entry = self
                .trust
                .get(&rec.device_id)
                .ok_or_else(|| anyhow!("signed by a device this computer does not know"))?;
            if entry.status != TrustStatus::Trusted {
                bail!("signed by a device that is no longer authorized");
            }
            if entry.employee_id.as_str() != rec.employee_id {
                bail!(
                    "signed by a device of {}, not of {}",
                    entry.employee_id,
                    rec.employee_id
                );
            }
            entry.pubkey
        };
        if !rec.verify(&pubkey) {
            bail!("the signature does not verify");
        }
        // A name an administrator wrote into the directory with the same or a
        // higher revision stands.
        let in_directory = self
            .raw_directory()
            .await
            .employees
            .iter()
            .find(|e| e.employee_id == rec.employee_id)
            .map(|e| e.name_revision);
        let Some(dir_revision) = in_directory else {
            bail!("employee {} is not in the directory", rec.employee_id);
        };
        if rec.revision <= dir_revision {
            return Ok(false);
        }
        let now = qtonz_store::now_ms();
        let bytes = rec.encode()?;
        let r = rec.clone();
        let stored: Option<String> = self
            .store
            .run(move |c| {
                if let Some(cur) = dir_repo::name_change(c, &r.employee_id)? {
                    if !r.beats(cur.revision, cur.changed_ms as u64, &cur.device_id) {
                        return Ok(None);
                    }
                }
                let old = dir_repo::user_name(c, &r.employee_id)?.unwrap_or_default();
                dir_repo::store_name_change(
                    c,
                    &dir_repo::NameRow {
                        employee_id: r.employee_id.clone(),
                        display_name: r.display_name.clone(),
                        revision: r.revision,
                        changed_ms: r.changed_ms as i64,
                        device_id: r.device_id,
                        record: bytes,
                    },
                    &old,
                    now,
                )?;
                audit::log(
                    c,
                    now,
                    "directory",
                    "display_name_changed",
                    Some(&r.device_id),
                    Some(&r.employee_id),
                    Some(&r.employee_id),
                    Some(&format!(
                        "\"{old}\" to \"{}\" (revision {})",
                        r.display_name, r.revision
                    )),
                    "info",
                )?;
                Ok(Some(old))
            })
            .await?;
        let Some(old) = stored else {
            return Ok(false);
        };
        info!(employee = %rec.employee_id, revision = rec.revision, from = ?from.map(|d| d.short()), "display name changed: \"{old}\" to \"{}\"", rec.display_name);

        // Names are read from the trust table and, for this employee, from the
        // local state: bring both up to date.
        self.load_trust_from_store().await;
        if local.employee_id.as_ref().map(|e| e.as_str()) == Some(rec.employee_id.as_str()) {
            self.after_identity_change().await;
        }
        self.bus.emit(CoreEvent::DirectoryChanged);
        // Conversation titles and sender names are drawn from the directory.
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: String::new(),
            new_messages: 0,
        });
        self.forward_name_change(&rec, from).await;
        self.fold_names_into_directory().await;
        Ok(true)
    }

    async fn forward_name_change(&self, rec: &NameChange, from: Option<DeviceId>) {
        let Ok(bytes) = rec.encode() else { return };
        let Ok(frame) = Frame::new(
            FrameType::NameChanges,
            &NameChanges {
                records: vec![ByteBuf::from(bytes)],
            },
        ) else {
            return;
        };
        for p in self.peers.connected().await {
            if Some(p.device_id()) != from {
                let _ = p.send(frame.clone()).await;
            }
        }
    }

    /// On the registration authority: sign a directory that carries the names now in
    /// force, so that a device joining later does not depend on having met a device
    /// that holds the change.
    async fn fold_names_into_directory(&self) {
        if !self.has_org_key() {
            return;
        }
        let _one_at_a_time = self.registration.lock().await;
        let raw = self.raw_directory().await;
        if raw.registration_authority.as_deref() != Some(self.key.device_id().to_hex().as_str()) {
            return;
        }
        let effective = self.current_directory().await;
        if effective == raw {
            return;
        }
        match self.load_org_key() {
            Ok(org) => {
                if let Err(e) = self.publish_directory(&org, effective).await {
                    warn!("could not write the changed name into the directory: {e}");
                }
            }
            Err(e) => warn!("could not write the changed name into the directory: {e}"),
        }
    }

    /// After a peer connects: send it every name change this device holds.
    pub(crate) async fn push_names_to(&self, device_id: DeviceId) {
        let rows = self
            .store
            .run(dir_repo::name_changes)
            .await
            .unwrap_or_default();
        for chunk in rows.chunks(RECORDS_PER_FRAME) {
            let records = chunk
                .iter()
                .map(|r| ByteBuf::from(r.record.clone()))
                .collect();
            if let Ok(f) = Frame::new(FrameType::NameChanges, &NameChanges { records }) {
                self.peers.send(&device_id, f).await;
            }
        }
    }

    pub(crate) async fn on_name_changes(&self, from: DeviceId, frame: NameChanges) {
        for raw in frame.records.iter().take(RECORDS_PER_FRAME) {
            let rec = match NameChange::decode(raw) {
                Ok(r) => r,
                Err(e) => {
                    debug!(from = %from.short(), "undecodable name change: {e}");
                    continue;
                }
            };
            let employee = rec.employee_id.clone();
            if let Err(e) = self.accept_name_change(rec, Some(from)).await {
                warn!(from = %from.short(), %employee, "name change refused: {e}");
                let now = qtonz_store::now_ms();
                let detail = e.to_string();
                let _ = self
                    .store
                    .run(move |c| {
                        audit::log(
                            c,
                            now,
                            "security",
                            "name_change_refused",
                            Some(&from),
                            None,
                            Some(&employee),
                            Some(&detail),
                            "warn",
                        )
                    })
                    .await;
            }
        }
    }

    /// Administration: the name changes this device has received, newest first.
    pub async fn name_change_history(&self, limit: u32) -> Vec<NameChangeView> {
        let rows = self
            .store
            .run(move |c| dir_repo::name_history(c, limit.clamp(1, 1000)))
            .await
            .unwrap_or_default();
        rows.into_iter()
            .map(|r| NameChangeView {
                employee_id: r.employee_id,
                old_name: r.old_name,
                new_name: r.new_name,
                revision: r.revision,
                changed_ms: r.changed_ms,
                device_name: if r.device_id == self.key.device_id() {
                    self.trust.local().device_name
                } else {
                    self.trust
                        .get(&r.device_id)
                        .map(|e| e.device_name)
                        .unwrap_or_default()
                },
                device_id: r.device_id.to_hex(),
                received_ms: r.received_ms,
            })
            .collect()
    }
}
