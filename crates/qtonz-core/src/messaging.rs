//! Messaging on top of the sync engine: the frames that move events between
//! authenticated peers, the operations the UI calls, and local backups.
//!
//! Delivery contract (`docs/02` §6): an event is queued per target device and stays
//! queued until that device acknowledges durable storage. Nothing is dropped because
//! a peer is offline; the queue survives restarts.

use crate::api::messaging::{BackupInfo, ConversationView, EventDump, MessageRow, SyncStatus};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail};
use qtonz_proto::cbor;
use qtonz_proto::events::{
    EventKind, MessageCreated, MessageDeleted, MessageEdited, Reaction, ReadMarker,
};
use qtonz_proto::sync::{Ack, EventsBatch, SyncOffer};
use qtonz_proto::{ConversationId, DeviceId, EmployeeId, EventId, Frame, FrameType};
use qtonz_store::repo::{conversations, directory, events as events_repo, messages};
use qtonz_sync::{SyncEngine, SyncError};
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, info, warn};

/// Longest message text accepted from the UI (characters).
pub const MAX_MESSAGE_CHARS: usize = 8000;
/// Rolling backups kept on disk.
pub const BACKUPS_KEPT: usize = 7;
const BACKUP_INTERVAL_MS: u64 = 24 * 60 * 60 * 1000;
/// How often the queue is re-examined for connected peers (covers a lost ACK).
const QUEUE_TICK: Duration = Duration::from_secs(10);

impl AppCore {
    /// The engine, with the current employee id (it changes on enrollment/reset).
    pub(crate) fn sync_engine(&self) -> Arc<SyncEngine> {
        self.sync.set_me(self.employee_id());
        self.sync.clone()
    }

    async fn sync_run<T, F>(&self, f: F) -> Result<T, SyncError>
    where
        T: Send + 'static,
        F: FnOnce(&SyncEngine) -> Result<T, SyncError> + Send + 'static,
    {
        let engine = self.sync_engine();
        tokio::task::spawn_blocking(move || f(&engine))
            .await
            .map_err(|e| SyncError::Invalid(e.to_string()))?
    }

    /* ------------------------------------------------------------ frames */

    /// A peer connected: tell it what we hold, then send what is queued for it.
    pub(crate) async fn sync_on_connected(&self, device: DeviceId) {
        let offer = self
            .sync_run(move |s| {
                s.peer_connected(device)?;
                s.offer(device)
            })
            .await;
        match offer {
            Ok(Some(o)) => {
                if let Ok(f) = Frame::new(FrameType::SyncOffer, &o) {
                    self.peers.send(&device, f).await;
                }
            }
            Ok(None) => {}
            Err(e) => warn!(peer = %device.short(), "could not build sync offer: {e}"),
        }
        self.drain_queue(device).await;
    }

    pub(crate) async fn on_sync_offer(&self, from: DeviceId, offer: SyncOffer) {
        match self.sync_run(move |s| s.on_offer(from, &offer)).await {
            Ok(batches) => {
                let n: usize = batches.iter().map(|b| b.events.len()).sum();
                if n > 0 {
                    info!(peer = %from.short(), events = n, "sync: sending events the peer lacks");
                }
                self.send_batches(from, batches).await;
                self.emit_pending().await;
            }
            Err(e) => warn!(peer = %from.short(), "sync offer failed: {e}"),
        }
    }

    pub(crate) async fn on_events(&self, from: DeviceId, batch: EventsBatch) {
        let res = self
            .sync_run(move |s| s.receive_batch(from, &batch.events))
            .await;
        let out = match res {
            Ok(out) => out,
            Err(e) => {
                // Nothing was committed, so nothing is acknowledged; the peer re-sends.
                warn!(peer = %from.short(), "could not store received events: {e}");
                return;
            }
        };
        // The transaction has committed: only now acknowledge.
        if !out.ack.is_empty() {
            if let Ok(f) = Frame::new(
                FrameType::Ack,
                &Ack {
                    event_ids: out.ack.clone(),
                },
            ) {
                self.peers.send(&from, f).await;
            }
        }
        if !out.rejected.is_empty() {
            let now = qtonz_store::now_ms();
            let detail = out
                .rejected
                .iter()
                .take(5)
                .map(|(id, why)| format!("{id}: {why}"))
                .collect::<Vec<_>>()
                .join("; ");
            let n = out.rejected.len();
            warn!(peer = %from.short(), rejected = n, "events not accepted: {detail}");
            let _ = self
                .store
                .run(move |c| {
                    qtonz_store::repo::audit::log(
                        c,
                        now,
                        "security",
                        "events_rejected",
                        Some(&from),
                        None,
                        Some(&format!("{n} event(s)")),
                        Some(&detail),
                        "warn",
                    )
                })
                .await;
        }
        for conv in &out.conversations {
            self.bus.emit(CoreEvent::MessagesChanged {
                conversation_id: conv.to_string(),
                new_messages: out.new_messages as u32,
            });
        }
        for d in out.relay_targets {
            self.drain_queue(d).await;
        }
    }

    pub(crate) async fn on_ack(&self, from: DeviceId, ack: Ack) {
        match self.sync_run(move |s| s.on_ack(from, &ack.event_ids)).await {
            Ok(convs) => {
                for conv in convs {
                    self.bus.emit(CoreEvent::MessagesChanged {
                        conversation_id: conv.to_string(),
                        new_messages: 0,
                    });
                }
                self.emit_pending().await;
            }
            Err(e) => warn!(peer = %from.short(), "ack handling failed: {e}"),
        }
    }

    /// Send everything due for `device`, if it is connected.
    pub(crate) async fn drain_queue(&self, device: DeviceId) {
        if !self.peers.is_connected(&device).await {
            return;
        }
        match self.sync_run(move |s| s.take_queue(device)).await {
            Ok(batches) => self.send_batches(device, batches).await,
            Err(e) => warn!(peer = %device.short(), "could not read the queue: {e}"),
        }
    }

    async fn send_batches(&self, device: DeviceId, batches: Vec<EventsBatch>) {
        for b in batches {
            match Frame::new(FrameType::Events, &b) {
                Ok(f) => {
                    if !self.peers.send(&device, f).await {
                        debug!(peer = %device.short(), "peer went away while sending; events stay queued");
                        return;
                    }
                }
                Err(e) => warn!("could not encode events frame: {e}"),
            }
        }
    }

    async fn emit_pending(&self) {
        let status = self.network_status().await;
        self.bus.emit(CoreEvent::NetworkStatus(status));
    }

    pub(crate) fn spawn_queue_ticker(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(QUEUE_TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                let Some(core) = weak.upgrade() else { break };
                if core.sync.pending_count() == 0 {
                    continue;
                }
                for c in core.peers.connected().await {
                    core.drain_queue(c.device_id()).await;
                }
            }
        });
    }

    /* --------------------------------------------------------- operations */

    fn parse_conv(id: &str) -> anyhow::Result<ConversationId> {
        ConversationId::parse(id).map_err(|_| anyhow!("invalid conversation id"))
    }
    fn parse_msg(id: &str) -> anyhow::Result<EventId> {
        EventId::parse(id).map_err(|_| anyhow!("invalid message id"))
    }
    fn check_text(text: &str) -> anyhow::Result<String> {
        let t = text.trim();
        if t.is_empty() {
            bail!("message is empty");
        }
        if t.chars().count() > MAX_MESSAGE_CHARS {
            bail!("message is longer than {MAX_MESSAGE_CHARS} characters");
        }
        Ok(t.to_string())
    }

    /// Author an event and push it to the connected member devices. Offline devices
    /// receive it from the queue when they connect.
    async fn author(
        &self,
        conv: ConversationId,
        kind: EventKind,
        body: Vec<u8>,
    ) -> anyhow::Result<EventId> {
        let authored = self.sync_run(move |s| s.author(conv, kind, body)).await?;
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
        for d in &authored.targets {
            self.drain_queue(*d).await;
        }
        self.emit_pending().await;
        Ok(authored.event.id)
    }

    /// Open (or create) the direct conversation with an employee of the directory.
    pub async fn open_dm(&self, employee_id: &str) -> anyhow::Result<String> {
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let emp = employee_id.trim().to_string();
        if emp == me.as_str() {
            bail!("you cannot start a conversation with yourself");
        }
        let lookup = emp.clone();
        let user = self
            .store
            .run(move |c| {
                Ok(directory::list_users(c)?
                    .into_iter()
                    .find(|u| u.employee_id == lookup))
            })
            .await?;
        match user {
            None => bail!("{emp} is not in the organization directory"),
            Some(u) if u.status != "active" => bail!("{emp} has been deactivated"),
            Some(_) => {}
        }
        let peer = EmployeeId::new(emp);
        let conv = self.sync_run(move |s| s.ensure_dm(&peer)).await?;
        Ok(conv.to_string())
    }

    pub async fn send_dm(&self, employee_id: &str, text: &str) -> anyhow::Result<String> {
        let conv = self.open_dm(employee_id).await?;
        self.send_message(&conv, text, None).await
    }

    /// Returns the new message id.
    pub async fn send_message(
        &self,
        conversation_id: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> anyhow::Result<String> {
        let conv = Self::parse_conv(conversation_id)?;
        let body = MessageCreated {
            text: Self::check_text(text)?,
            mentions: vec![],
            reply_to: reply_to.map(Self::parse_msg).transpose()?,
            attachments: vec![],
        };
        let id = self
            .author(conv, EventKind::MessageCreated, cbor::encode(&body)?)
            .await?;
        Ok(id.to_string())
    }

    pub async fn edit_message(
        &self,
        conversation_id: &str,
        message_id: &str,
        text: &str,
    ) -> anyhow::Result<()> {
        // The organization policy limits how long a message stays editable. The
        // limit is checked where the edit is authored, against this device's clock.
        let window_min = self.current_policy().await.message_edit_window_min as u64;
        if window_min > 0 {
            let id = Self::parse_msg(message_id)?;
            let created = self
                .store
                .run(move |c| Ok(messages::get(c, &id)?.map(|m| m.created_ms)))
                .await?;
            if let Some(created) = created {
                if crate::now_ms().saturating_sub(created) > window_min * 60_000 {
                    bail!(
                        "this message can no longer be edited (the limit is {window_min} minutes)"
                    );
                }
            }
        }
        let body = MessageEdited {
            message_id: Self::parse_msg(message_id)?,
            text: Self::check_text(text)?,
            mentions: vec![],
        };
        self.author(
            Self::parse_conv(conversation_id)?,
            EventKind::MessageEdited,
            cbor::encode(&body)?,
        )
        .await?;
        Ok(())
    }

    pub async fn delete_message(
        &self,
        conversation_id: &str,
        message_id: &str,
    ) -> anyhow::Result<()> {
        let body = MessageDeleted {
            message_id: Self::parse_msg(message_id)?,
        };
        self.author(
            Self::parse_conv(conversation_id)?,
            EventKind::MessageDeleted,
            cbor::encode(&body)?,
        )
        .await?;
        Ok(())
    }

    pub async fn react(
        &self,
        conversation_id: &str,
        message_id: &str,
        emoji: &str,
        remove: bool,
    ) -> anyhow::Result<()> {
        let body = Reaction {
            message_id: Self::parse_msg(message_id)?,
            emoji: emoji.trim().to_string(),
        };
        let kind = if remove {
            EventKind::ReactionRemoved
        } else {
            EventKind::ReactionAdded
        };
        self.author(
            Self::parse_conv(conversation_id)?,
            kind,
            cbor::encode(&body)?,
        )
        .await?;
        Ok(())
    }

    /// Mark everything currently in the conversation as read (syncs to our other
    /// devices and to the other members). No event is written if nothing is unread.
    pub async fn mark_read(&self, conversation_id: &str) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let (lamport, marker) = self
            .store
            .run(move |c| {
                Ok((
                    conversations::lamport(c, &conv)?,
                    messages::read_marker(c, &conv, me.as_str())?,
                ))
            })
            .await?;
        if lamport <= marker {
            return Ok(());
        }
        let body = ReadMarker {
            up_to_lamport: lamport,
        };
        self.author(conv, EventKind::ReadMarker, cbor::encode(&body)?)
            .await?;
        Ok(())
    }

    pub async fn conversations(&self) -> Vec<ConversationView> {
        let me = self.employee_id().map(|e| e.to_string());
        let me_q = me.clone().unwrap_or_default();
        let (rows, users, read) = self
            .store
            .run(move |c| {
                let rows = conversations::list(c)?;
                let mut read = std::collections::HashMap::new();
                for r in &rows {
                    read.insert(
                        r.conversation_id,
                        messages::read_by_others(c, &r.conversation_id, &me_q)?,
                    );
                }
                Ok((rows, directory::list_users(c)?, read))
            })
            .await
            .unwrap_or_default();
        let connected: Vec<String> = self
            .peers
            .connected()
            .await
            .iter()
            .map(|c| c.info.employee_id.to_string())
            .collect();
        rows.into_iter()
            .map(|row| {
                let peer = if row.kind == "dm" {
                    row.members
                        .iter()
                        .find(|m| Some(m.as_str()) != me.as_deref())
                        .cloned()
                } else {
                    None
                };
                let display_title = match (&peer, &row.title) {
                    (Some(p), _) => users
                        .iter()
                        .find(|u| &u.employee_id == p)
                        .map(|u| u.display_name.clone())
                        .unwrap_or_else(|| p.clone()),
                    (None, Some(t)) => t.clone(),
                    (None, None) => "Conversation".into(),
                };
                let peer_connected = peer
                    .as_ref()
                    .map(|p| connected.contains(p))
                    .unwrap_or(false);
                let read_by_others = read.get(&row.conversation_id).copied().unwrap_or(0);
                ConversationView {
                    row,
                    peer_employee: peer,
                    display_title,
                    peer_connected,
                    read_by_others,
                }
            })
            .collect()
    }

    /// Messages in display order; `before_lamport` pages backwards.
    pub async fn messages(
        &self,
        conversation_id: &str,
        before_lamport: Option<u64>,
        limit: u32,
    ) -> anyhow::Result<Vec<MessageRow>> {
        let conv = Self::parse_conv(conversation_id)?;
        let limit = limit.clamp(1, 500);
        Ok(self
            .store
            .run(move |c| messages::list(c, &conv, before_lamport, limit))
            .await?)
    }

    pub async fn sync_status(&self) -> SyncStatus {
        let pending = self.sync.pending_count();
        let (events_total, conversations) = self
            .store
            .run(|c| {
                Ok((
                    events_repo::count(c)?,
                    conversations::all_ids(c)?.len() as u32,
                ))
            })
            .await
            .unwrap_or((0, 0));
        SyncStatus {
            pending_events: pending,
            events_total,
            conversations,
        }
    }

    /// The raw event log of a conversation in canonical order (diagnostics).
    pub async fn dump_events(&self, conversation_id: &str) -> anyhow::Result<Vec<EventDump>> {
        let conv = Self::parse_conv(conversation_id)?;
        let events = self.store.run(move |c| events_repo::all(c, &conv)).await?;
        Ok(events
            .into_iter()
            .map(|e| EventDump {
                id: e.id.to_string(),
                author_device: e.author_device.short(),
                author_employee: e.author_employee.to_string(),
                seq: e.seq,
                lamport: e.lamport,
                created_ms: e.created_ms,
                kind: format!("{:?}", e.kind),
                body_len: e.body.len(),
            })
            .collect())
    }

    /* ------------------------------------------------------------ backups */

    pub fn backups(&self) -> Vec<BackupInfo> {
        qtonz_store::backup::list(&self.paths.backups_dir)
    }

    pub async fn backup_now(&self) -> anyhow::Result<BackupInfo> {
        let store = self.store.clone();
        let dir = self.paths.backups_dir.clone();
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let path = tokio::task::spawn_blocking(move || {
            qtonz_store::backup::create(&store, &dir, &stamp, BACKUPS_KEPT)
        })
        .await??;
        info!(file = %path.display(), "database backup written");
        self.backups()
            .into_iter()
            .find(|b| std::path::Path::new(&b.path) == path)
            .ok_or_else(|| anyhow!("backup file missing after it was written"))
    }

    pub(crate) fn spawn_auto_backup(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60 * 60));
            loop {
                tick.tick().await;
                let Some(core) = weak.upgrade() else { break };
                let due = qtonz_store::backup::is_due(
                    &core.paths.backups_dir,
                    crate::now_ms(),
                    BACKUP_INTERVAL_MS,
                );
                if due {
                    if let Err(e) = core.backup_now().await {
                        warn!("automatic backup failed: {e}");
                    }
                }
            }
        });
    }

    /// Replace the database with a backup of **this** device. A safety copy of the
    /// current database is written first. Events authored after the backup was taken
    /// come back from the peers that hold them, and the sequence counters are moved
    /// past them, so no sequence number is ever reused.
    pub async fn backup_restore(&self, path: &str) -> anyhow::Result<()> {
        let src = std::path::PathBuf::from(path);
        if !src.is_file() {
            bail!("backup file not found: {path}");
        }
        let ours = self.key.device_id();
        let store = self.store.clone();
        let dir = self.paths.backups_dir.clone();
        let stamp = chrono::Local::now()
            .format("%Y%m%d-%H%M%S-before-restore")
            .to_string();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            match qtonz_store::backup::device_of(&src)? {
                Some(d) if d == ours => {}
                Some(d) => bail!(
                    "this backup belongs to another device ({}); a database cannot be moved between devices",
                    d.fingerprint()
                ),
                None => bail!("this file is not a QTONZ CONNECT database backup"),
            }
            qtonz_store::backup::create(&store, &dir, &stamp, BACKUPS_KEPT + 1)?;
            store.restore_from(&src)?;
            Ok(())
        })
        .await??;
        let now = qtonz_store::now_ms();
        let p = path.to_string();
        let _ = self
            .store
            .run(move |c| {
                qtonz_store::repo::audit::log(
                    c,
                    now,
                    "storage",
                    "backup_restored",
                    None,
                    None,
                    Some(&p),
                    None,
                    "info",
                )
            })
            .await;
        info!(file = path, "database restored from backup");
        self.load_trust_from_store().await;
        self.bus.emit(CoreEvent::DirectoryChanged);
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: String::new(),
            new_messages: 0,
        });
        // Ask every connected peer for what the backup does not contain.
        for c in self.peers.connected().await {
            self.sync_on_connected(c.device_id()).await;
        }
        self.emit_pending().await;
        Ok(())
    }
}
