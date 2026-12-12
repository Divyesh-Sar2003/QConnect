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
use qtonz_store::repo::{channels, conversations, directory, events as events_repo, messages};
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
/// Frontiers are re-sent to connected peers every this many ticks (60 s).
const REOFFER_EVERY_TICKS: u32 = 6;
/// How long after receiving group events the relay offer goes out.
const GROUP_RELAY_DELAY: Duration = Duration::from_millis(1000);

impl AppCore {
    /// The engine, with the current employee id (it changes on enrollment/reset).
    pub(crate) fn sync_engine(&self) -> Arc<SyncEngine> {
        self.sync.set_me(self.employee_id());
        self.sync.clone()
    }

    pub(crate) async fn sync_run<T, F>(&self, f: F) -> Result<T, SyncError>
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
        let is_reply = offer.reply;
        let scope: Option<Vec<ConversationId>> = offer.partial.then(|| {
            offer
                .conversations
                .iter()
                .map(|c| c.conversation_id)
                .collect()
        });
        match self.sync_run(move |s| s.on_offer_full(from, &offer)).await {
            Ok(reply) => {
                let n: usize = reply.batches.iter().map(|b| b.events.len()).sum();
                if n > 0 {
                    info!(peer = %from.short(), events = n, "sync: sending events the peer lacks");
                }
                self.send_batches(from, reply.batches).await;
                // The offer showed that the peer holds a broadcast: its status changed.
                for conv in &reply.changed {
                    self.bus.emit(CoreEvent::MessagesChanged {
                        conversation_id: conv.to_string(),
                        new_messages: 0,
                    });
                }
                // The peer holds something we do not: show it our side, once.
                if reply.peer_ahead && !is_reply {
                    let back = self
                        .sync_run(move |s| s.offer_for(from, scope.as_deref(), true))
                        .await;
                    if let Ok(Some(o)) = back {
                        if let Ok(f) = Frame::new(FrameType::SyncOffer, &o) {
                            self.peers.send(&from, f).await;
                        }
                    }
                }
                self.emit_pending().await;
            }
            Err(e) => warn!(peer = %from.short(), "sync offer failed: {e}"),
        }
    }

    pub(crate) async fn on_events(&self, from: DeviceId, batch: EventsBatch) {
        let had_deletion = batch
            .events
            .iter()
            .any(|e| e.kind == EventKind::MessageDeleted);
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
        // A message was deleted for everyone: its files go with it.
        if had_deletion && self.purge_deleted_files().await > 0 {
            for conv in &out.conversations {
                self.bus.emit(CoreEvent::MessagesChanged {
                    conversation_id: conv.to_string(),
                    new_messages: 0,
                });
            }
        }
        // Somebody reacted to a message of ours.
        if out.notifications > 0 {
            self.emit_notifications(out.notifications).await;
        }
        // Somebody answered for a file of ours.
        if !out.file_responses.is_empty() {
            self.announce_file_responses(out.file_responses).await;
        }
        for d in out.relay_targets {
            self.drain_queue(d).await;
        }
        // New messages may carry files that are fetched without asking (small images).
        if out.new_messages > 0 {
            for conv in &out.conversations {
                let _ = self.auto_tx.send(*conv);
            }
        }
        // Other members of these groups may not be connected to whoever sent this.
        for g in out.groups {
            let _ = self.relay_tx.send(g);
        }
    }

    /// Group relay: shortly after new group events were stored, tell the other
    /// connected members what this device now holds for those groups. A member that
    /// is missing something answers with its own frontier and is sent the events.
    /// In a fully connected office this costs one small frame per member and finds
    /// nothing to send; where two members cannot reach each other it is what
    /// carries their messages across.
    pub(crate) fn spawn_group_relay(
        self: &Arc<Self>,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<ConversationId>,
    ) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(first) = rx.recv().await {
                // Let the burst finish, and give the author the first chance.
                tokio::time::sleep(GROUP_RELAY_DELAY).await;
                let mut convs = vec![first];
                while let Ok(c) = rx.try_recv() {
                    if !convs.contains(&c) {
                        convs.push(c);
                    }
                }
                let Some(core) = weak.upgrade() else { break };
                for peer in core.peers.connected().await {
                    let device = peer.device_id();
                    let scope = convs.clone();
                    let offer = core
                        .sync_run(move |s| s.offer_for(device, Some(&scope), false))
                        .await;
                    if let Ok(Some(o)) = offer {
                        if let Ok(f) = Frame::new(FrameType::SyncOffer, &o) {
                            core.peers.send(&device, f).await;
                        }
                    }
                }
            }
        });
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

    async fn holds_groups(&self) -> bool {
        self.store
            .run(|c| {
                Ok(c.query_row(
                    // Groups and broadcasts: everything that more than two people share.
                    // Notes to Self are shared with nobody: they are not a reason either.
                    "SELECT EXISTS (SELECT 1 FROM conversations WHERE kind NOT IN ('dm', 'notes'))",
                    [],
                    |r| r.get::<_, bool>(0),
                )?)
            })
            .await
            .unwrap_or(false)
    }

    /// Tell `device` what we hold; it answers with whatever we lack.
    pub(crate) async fn send_offer(&self, device: DeviceId) {
        if let Ok(Some(o)) = self.sync_run(move |s| s.offer(device)).await {
            if let Ok(f) = Frame::new(FrameType::SyncOffer, &o) {
                self.peers.send(&device, f).await;
            }
        }
    }

    pub(crate) async fn emit_pending(&self) {
        let status = self.network_status().await;
        self.bus.emit(CoreEvent::NetworkStatus(status));
    }

    pub(crate) fn spawn_queue_ticker(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(QUEUE_TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut n: u32 = 0;
            loop {
                tick.tick().await;
                n = n.wrapping_add(1);
                let Some(core) = weak.upgrade() else { break };
                // Groups: an event reaches a member through whoever has it, not only
                // from its author. Devices that stay connected for hours exchange
                // frontiers once a minute so that this also happens without a
                // reconnect. Only frontiers travel unless something is missing.
                if n.is_multiple_of(REOFFER_EVERY_TICKS) && core.holds_groups().await {
                    for c in core.peers.connected().await {
                        core.send_offer(c.device_id()).await;
                    }
                }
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

    pub(crate) fn parse_conv(id: &str) -> anyhow::Result<ConversationId> {
        ConversationId::parse(id).map_err(|_| anyhow!("invalid conversation id"))
    }
    pub(crate) fn parse_msg(id: &str) -> anyhow::Result<EventId> {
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
    pub(crate) async fn author(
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
        // A chat deleted on this device and opened again is back in the list, empty.
        if self
            .store
            .run(move |c| conversations::restore_chat(c, &conv))
            .await?
        {
            self.bus.emit(CoreEvent::MessagesChanged {
                conversation_id: conv.to_string(),
                new_messages: 0,
            });
        }
        Ok(conv.to_string())
    }

    /// Open (or create) this employee's Notes to Self: a conversation of its own
    /// kind whose only member is this employee (`docs/11` §5). Returns its id, the
    /// same on every device of the employee. Nothing is sent by opening it.
    pub async fn notes_open(&self) -> anyhow::Result<String> {
        if self.employee_id().is_none() {
            bail!("this device is not enrolled");
        }
        let existed = self.notes_id().await.is_some();
        let conv = self.sync_run(|s| s.ensure_notes()).await?;
        if !existed {
            self.bus.emit(CoreEvent::MessagesChanged {
                conversation_id: conv.to_string(),
                new_messages: 0,
            });
        }
        Ok(conv.to_string())
    }

    /// The id of this employee's Notes to Self, if they exist on this device.
    pub(crate) async fn notes_id(&self) -> Option<ConversationId> {
        let conv = ConversationId::for_notes(&self.employee_id()?);
        self.store
            .run(move |c| conversations::is_notes(c, &conv))
            .await
            .unwrap_or(false)
            .then_some(conv)
    }

    /// Whether `conv` is a Notes to Self conversation on this device.
    pub(crate) async fn is_notes(&self, conv: ConversationId) -> bool {
        self.store
            .run(move |c| conversations::is_notes(c, &conv))
            .await
            .unwrap_or(false)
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
        self.send_message_with(conversation_id, text, reply_to, &[])
            .await
    }

    /// Like [`Self::send_message`], naming the members the text mentions. Mentions of
    /// people who are not members of the conversation are dropped.
    pub async fn send_message_with(
        &self,
        conversation_id: &str,
        text: &str,
        reply_to: Option<&str>,
        mentions: &[String],
    ) -> anyhow::Result<String> {
        let conv = Self::parse_conv(conversation_id)?;
        let mentions: Vec<EmployeeId> = if mentions.is_empty() {
            vec![]
        } else {
            let members = self
                .store
                .run(move |c| conversations::members(c, &conv))
                .await?;
            let mut out: Vec<EmployeeId> = Vec::new();
            for m in mentions {
                if members.contains(m) && !out.iter().any(|x| x.as_str() == m) {
                    out.push(EmployeeId::new(m.as_str()));
                }
            }
            out
        };
        let body = MessageCreated {
            text: Self::check_text(text)?,
            mentions,
            reply_to: reply_to.map(Self::parse_msg).transpose()?,
            attachments: vec![],
            forwarded_from: None,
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
        let id = Self::parse_msg(message_id)?;
        let text = Self::check_text(text)?;
        let (existing, users) = self
            .store
            .run(move |c| {
                Ok((
                    messages::get(c, &id)?,
                    qtonz_store::repo::directory::list_users(c)?,
                ))
            })
            .await?;
        let mut mentions = vec![];
        if let Some(m) = &existing {
            if window_min > 0 && crate::now_ms().saturating_sub(m.created_ms) > window_min * 60_000
            {
                bail!("this message can no longer be edited (the limit is {window_min} minutes)");
            }
            if m.deleted_ms.is_some() {
                bail!("this message was deleted");
            }
            if m.text.as_deref() == Some(text.as_str()) {
                bail!("the text is unchanged");
            }
            // People mentioned before stay mentioned while their name is still
            // written in the text; an edit does not mention anyone new.
            for who in &m.mentions {
                let still = users
                    .iter()
                    .find(|u| &u.employee_id == who)
                    .is_some_and(|u| text.contains(&format!("@{}", u.display_name)));
                if still {
                    mentions.push(EmployeeId::new(who));
                }
            }
        }
        let body = MessageEdited {
            message_id: id,
            text,
            mentions,
        };
        self.author(
            Self::parse_conv(conversation_id)?,
            EventKind::MessageEdited,
            cbor::encode(&body)?,
        )
        .await?;
        Ok(())
    }

    /// Every text a message has had, oldest first (module F4). Empty for a message
    /// that was never edited or that has been deleted. Anyone who holds the message
    /// may read it: the history only exists on devices of the conversation.
    pub async fn message_history(
        &self,
        message_id: &str,
    ) -> anyhow::Result<Vec<crate::api::messaging::MessageRevision>> {
        let id = Self::parse_msg(message_id)?;
        let (rows, current) = self
            .store
            .run(move |c| {
                Ok((
                    messages::revisions(c, &id)?,
                    messages::get(c, &id)?.and_then(|m| m.text),
                ))
            })
            .await?;
        let has_original = rows.first().is_some_and(|r| r.event_id == id);
        let last = rows.len().saturating_sub(1);
        Ok(rows
            .into_iter()
            .enumerate()
            .map(|(i, r)| crate::api::messaging::MessageRevision {
                // The original text is revision 0; edits count from 1.
                revision: if has_original { i as u32 } else { i as u32 + 1 },
                original: r.event_id == id,
                current: i == last && current.as_deref() == Some(r.text.as_str()),
                text: r.text,
                edited_ms: r.edited_ms,
            })
            .collect())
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
        // On this device the files of the message go at once.
        self.purge_deleted_files().await;
        Ok(())
    }

    /// React to a message with `emoji`, or take that reaction back (`remove`).
    /// A person has one reaction on a message: a new one takes the place of the
    /// one before.
    pub async fn react(
        &self,
        conversation_id: &str,
        message_id: &str,
        emoji: &str,
        remove: bool,
    ) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let id = Self::parse_msg(message_id)?;
        let emoji = emoji.trim().to_string();
        // One reaction per person and message (`docs/11` §10). Every device works
        // that out by itself from the events it holds, so the rule does not depend
        // on what is written here. All the same, what this employee had on the
        // message before is taken back explicitly: a build from before the rule
        // shows every emoji that was added and not removed, and with these
        // removals it shows the same single reaction as everybody else. Taking
        // one's reaction back removes the others too, so that an older one hidden
        // behind it does not come forward. The removals are written first and the
        // new reaction last, with the highest Lamport value: in whatever order
        // they arrive, the outcome is the new emoji alone.
        let mut earlier: Vec<String> = match self.employee_id() {
            Some(me) => {
                self.store
                    .run(move |c| messages::reactions_given(c, &id, me.as_str()))
                    .await?
            }
            None => vec![],
        };
        earlier.retain(|e| *e != emoji);
        for old in earlier {
            let body = cbor::encode(&Reaction {
                message_id: id,
                emoji: old,
            })?;
            // Sent on like any event, but the interface is told once, at the end:
            // it would otherwise show the message for a moment with no reaction.
            let authored = self
                .sync_run(move |s| s.author(conv, EventKind::ReactionRemoved, body))
                .await?;
            for d in &authored.targets {
                self.drain_queue(*d).await;
            }
        }
        let kind = if remove {
            EventKind::ReactionRemoved
        } else {
            EventKind::ReactionAdded
        };
        self.author(
            conv,
            kind,
            cbor::encode(&Reaction {
                message_id: id,
                emoji,
            })?,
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
        // One's own notes are never unread, and there is nobody to tell.
        if self.is_notes(conv).await {
            return Ok(());
        }
        let (lamport, marker, was_marked, news) = self
            .store
            .run_tx(move |c| {
                // Reading ends a "Mark as unread" made on this device.
                let was_marked = conversations::set_marked_unread(c, &conv, None)?;
                if was_marked {
                    messages::recompute_unread(c, &conv, me.as_str())?;
                }
                Ok((
                    conversations::lamport(c, &conv)?,
                    messages::read_marker(c, &conv, me.as_str())?,
                    was_marked,
                    messages::anything_to_read(c, &conv, me.as_str())?,
                ))
            })
            .await?;
        if was_marked {
            self.bus.emit(CoreEvent::MessagesChanged {
                conversation_id: conv.to_string(),
                new_messages: 0,
            });
            // What was marked had been read before, and everybody was told so
            // then: taking the mark away is not news for anyone else.
            if !news {
                return Ok(());
            }
        }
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
        let (rows, users, read, channel_departments, members_only) = self
            .store
            .run(move |c| {
                // A group shows up once its creating event has been applied.
                // Broadcasts are not conversations to write in: they have their own
                // list (`AppCore::broadcasts`).
                let rows: Vec<_> = conversations::list(c)?
                    .into_iter()
                    .filter(|r| !qtonz_store::repo::broadcasts::is_kind(&r.kind))
                    // A group or a channel shows up once its creating event is applied.
                    .filter(|r| {
                        (r.kind != "group" && r.kind != channels::KIND) || r.title.is_some()
                    })
                    .collect();
                let mut read = std::collections::HashMap::new();
                // Groups in which members may not post, and this employee is one.
                let mut members_only = std::collections::HashSet::new();
                for r in &rows {
                    if r.kind == "group"
                        && !qtonz_sync::group::PermissionHistory::parse(
                            &qtonz_store::repo::groups::permissions_json(c, &r.conversation_id)?,
                        )
                        .current()
                        .allow_member_post
                        && !qtonz_store::repo::groups::current_members(c, &r.conversation_id)?
                            .iter()
                            .any(|m| {
                                m.employee_id == me_q && m.role == qtonz_sync::group::ROLE_ADMIN
                            })
                    {
                        members_only.insert(r.conversation_id);
                    }
                    // "Read" in a group means read by every other member.
                    let v = if r.kind == "group" || r.kind == channels::KIND {
                        messages::read_by_all_others(c, &r.conversation_id, &me_q)?
                    } else {
                        messages::read_by_others(c, &r.conversation_id, &me_q)?
                    };
                    read.insert(r.conversation_id, v);
                }
                // Channel -> the name of its department.
                let departments = directory::list_departments(c)?;
                let channel_departments: std::collections::HashMap<_, _> = channels::all(c)?
                    .into_iter()
                    .map(|(conv, d)| {
                        let name = departments
                            .iter()
                            .find(|x| x.department_id == d)
                            .map(|x| x.name.clone())
                            .unwrap_or(d);
                        (conv, name)
                    })
                    .collect();
                Ok((
                    rows,
                    directory::list_users(c)?,
                    read,
                    channel_departments,
                    members_only,
                ))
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
        let mut views: Vec<ConversationView> = rows
            .into_iter()
            .map(|mut row| {
                let is_notes = row.kind == conversations::KIND_NOTES;
                if is_notes {
                    // One's own notes: never unread, never muted, and always first
                    // rather than pinned.
                    row.unread_count = 0;
                    row.marked_unread = false;
                    row.is_muted = false;
                    row.is_pinned = false;
                    row.title = Some(conversations::NOTES_TITLE.to_string());
                }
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
                    // Never a person's name: only a `dm` is titled after an employee.
                    (None, None) => "Conversation".into(),
                };
                let peer_connected = match &peer {
                    // Nobody is on the other side of one's own notes.
                    _ if is_notes => false,
                    Some(p) => connected.contains(p),
                    // Group: at least one other member is connected.
                    None => row
                        .members
                        .iter()
                        .any(|m| Some(m.as_str()) != me.as_deref() && connected.contains(m)),
                };
                let read_by_others = if is_notes {
                    0
                } else {
                    read.get(&row.conversation_id).copied().unwrap_or(0)
                };
                let i_am_member = me
                    .as_deref()
                    .map(|m| row.members.iter().any(|x| x == m))
                    .unwrap_or(false);
                ConversationView {
                    can_post: i_am_member && !members_only.contains(&row.conversation_id),
                    department_name: channel_departments.get(&row.conversation_id).cloned(),
                    source: crate::source::of_kind(&row.kind).to_string(),
                    row,
                    peer_employee: peer,
                    display_title,
                    peer_connected,
                    read_by_others,
                    i_am_member,
                    is_notes,
                }
            })
            .collect();
        // Notes to Self are the first entry, above every pinned and every newer
        // conversation. The store already lists them first; this holds whatever
        // order the rows came in.
        views.sort_by_key(|v| !v.is_notes);
        views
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
            .run(move |c| {
                let mut rows = messages::list(c, &conv, before_lamport, limit)?;
                // "Forwarded from …": the name a forward carries is what the
                // forwarder's computer said. Where this device's directory knows
                // that employee, its current name is shown instead; the carried
                // name is only for somebody the directory does not list.
                if rows.iter().any(|m| m.forwarded_from_employee.is_some()) {
                    let users = directory::list_users(c)?;
                    for m in &mut rows {
                        let Some(origin) = m.forwarded_from_employee.as_deref() else {
                            continue;
                        };
                        m.forwarded_from_name = match users.iter().find(|u| u.employee_id == origin)
                        {
                            Some(u) => Some(u.display_name.clone()),
                            None => m
                                .forwarded_from_name
                                .as_deref()
                                .map(qtonz_sync::apply::visible_name),
                        };
                    }
                }
                Ok(rows)
            })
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
