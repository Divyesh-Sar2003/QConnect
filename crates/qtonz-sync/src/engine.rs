//! The synchronization engine. See the crate documentation for the overall flow.

use crate::apply::{apply_pending, note_lamport};
use crate::error::SyncError;
use crate::group::PermissionHistory;
use qtonz_identity::device_key::verify_signature;
use qtonz_identity::DeviceKey;
use qtonz_proto::consts::MAX_EVENTS_PER_FRAME;
use qtonz_proto::events::{
    AttachmentMeta, BroadcastAudience, BroadcastCreated, ChannelCreated, GroupCreated,
    GroupPermissions, MemberChange,
};
use qtonz_proto::events::{Event, EventKind};
use qtonz_proto::sync::{
    ConversationFrontier, EventsBatch, FrontierEntry, MissingRange, SyncOffer,
};
use qtonz_proto::{ConversationId, DeviceId, EmployeeId, EventId};
use qtonz_store::repo::events::InsertOutcome;
use qtonz_store::repo::{broadcasts, channels, deletions, groups};
use qtonz_store::repo::{conversations, events as ev, messages, sync_queue};
use qtonz_store::Store;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, RwLock};
use tracing::{debug, warn};

/// Soft cap on the encoded size of one `EVENTS` frame.
const MAX_BATCH_BYTES: usize = 700 * 1024;
/// A queued event sent to a connected device is not re-sent for this long unless the
/// device reconnects (its ACK normally removes the row within milliseconds).
pub const RETRY_AFTER_MS: i64 = 30_000;
/// How many events may wait unapplied in one department channel for authors whom
/// this device's directory does not put in the department. Beyond it such events are
/// not accepted (and not acknowledged, so they are offered again later).
pub const MAX_WAITING_PER_CHANNEL: usize = 2000;

pub struct SyncEngine {
    store: Arc<Store>,
    key: DeviceKey,
    me: RwLock<Option<EmployeeId>>,
}

/// Result of authoring an event.
#[derive(Debug)]
pub struct Authored {
    pub event: Event,
    /// Devices the event is queued for.
    pub targets: Vec<DeviceId>,
}

/// Result of receiving a batch. `ack` must be sent only after this returns `Ok`
/// (the transaction has committed).
#[derive(Debug, Default)]
pub struct ReceiveOutcome {
    pub ack: Vec<EventId>,
    pub inserted: usize,
    pub duplicates: usize,
    pub new_messages: usize,
    pub rejected: Vec<(EventId, String)>,
    pub conversations: Vec<ConversationId>,
    /// Our own other devices that now have these events queued.
    pub relay_targets: Vec<DeviceId>,
    /// Groups that received new events: other members may be missing them too.
    pub groups: Vec<ConversationId>,
    /// Notifications created for this employee by these events.
    pub notifications: usize,
    /// Answers about files (`FileResponse`) that this batch brought and that were
    /// applied: news for the sender of the file.
    pub file_responses: Vec<EventId>,
}

/// What a new directory changed for the department channels held here.
#[derive(Debug, Default)]
pub struct DirectoryOutcome {
    /// Channels whose member list changed or in which waiting events were applied.
    pub changed: Vec<ConversationId>,
    /// Someone joined a channel: they have to be told what this device holds.
    pub members_added: bool,
    pub new_messages: usize,
    /// Notifications created by events that had been waiting.
    pub notifications: usize,
}

/// Answer to a `SYNC_OFFER`.
#[derive(Debug, Default)]
pub struct OfferReply {
    pub batches: Vec<EventsBatch>,
    /// The peer holds events we lack.
    pub peer_ahead: bool,
    /// Conversations whose delivery picture this offer changed: a broadcast the
    /// peer turned out to hold, a deletion it turned out to have.
    pub changed: Vec<ConversationId>,
}

fn now_ms() -> i64 {
    qtonz_store::now_ms()
}

impl SyncEngine {
    pub fn new(store: Arc<Store>, key: DeviceKey, me: Option<EmployeeId>) -> Self {
        Self {
            store,
            key,
            me: RwLock::new(me),
        }
    }

    pub fn set_me(&self, me: Option<EmployeeId>) {
        *self.me.write().unwrap() = me;
    }
    pub fn me(&self) -> Option<EmployeeId> {
        self.me.read().unwrap().clone()
    }
    pub fn device_id(&self) -> DeviceId {
        self.key.device_id()
    }
    fn require_me(&self) -> Result<EmployeeId, SyncError> {
        self.me().ok_or(SyncError::NotEnrolled)
    }

    /* ------------------------------------------------------------ authoring */

    /// Make sure the DM conversation with `peer` exists and return its id.
    pub fn ensure_dm(&self, peer: &EmployeeId) -> Result<ConversationId, SyncError> {
        let me = self.require_me()?;
        let conv = ConversationId::for_dm(&me, peer);
        self.store.with_tx(|tx| {
            conversations::ensure_dm(tx, &conv, me.as_str(), peer.as_str(), now_ms())
        })?;
        Ok(conv)
    }

    /// Make sure this employee's Notes to Self conversation exists and return its
    /// id: a conversation whose only member is this employee. Its id is derived
    /// from the employee id, so every device of the employee names the same one,
    /// and its events go to those devices and to nobody else (the targets of
    /// [`Self::author`] are the devices of the members).
    pub fn ensure_notes(&self) -> Result<ConversationId, SyncError> {
        let me = self.require_me()?;
        let conv = ConversationId::for_notes(&me);
        self.store
            .with_tx(|tx| conversations::ensure_notes(tx, &conv, me.as_str(), now_ms()))?;
        Ok(conv)
    }

    /// Create, sign, store and apply an event, and queue it for every other device of
    /// every member. Fails (and stores nothing) if the event would not apply, e.g. an
    /// edit of somebody else's message.
    pub fn author(
        &self,
        conv: ConversationId,
        kind: EventKind,
        body: Vec<u8>,
    ) -> Result<Authored, SyncError> {
        let me = self.require_me()?;
        let ours = self.key.device_id();
        let key = self.key.clone();
        let out = self.store.with_tx(move |tx| {
            let r: Result<Authored, SyncError> = (|| {
                if !conversations::exists(tx, &conv)? {
                    return Err(SyncError::UnknownConversation);
                }
                // A row of another kind on the id of a direct conversation or of
                // notes is not that conversation: nothing is written into it.
                if squatted(tx, &conv)? {
                    return Err(SyncError::Invalid(SQUATTED.into()));
                }
                // Whoever may manage a channel (its creator, a holder of a channel
                // grant) changes its name and picture without being in its
                // department.
                if !conversations::is_member(tx, &conv, me.as_str())?
                    && !(kind == EventKind::GroupUpdated
                        && crate::channel::may_manage(tx, &conv, me.as_str())?)
                {
                    return Err(SyncError::NotMember);
                }
                let now = now_ms();
                let before = conversations::member_devices(tx, &conv)?;
                let mut e = Event {
                    id: EventId::new(),
                    conversation_id: conv,
                    author_device: ours,
                    author_employee: me.clone(),
                    seq: ev::take_next_seq(tx, &conv)?,
                    lamport: conversations::lamport(tx, &conv)? + 1,
                    created_ms: now as u64,
                    kind,
                    body,
                    signature: vec![],
                };
                e.signature = key.sign(&e.signing_bytes()?).to_vec();
                match ev::insert(tx, &e, now, None)? {
                    InsertOutcome::Inserted => {}
                    other => {
                        return Err(SyncError::Invalid(format!(
                            "could not store own event: {other:?}"
                        )))
                    }
                }
                note_lamport(tx, &e, now)?;
                apply_pending(tx, &conv, Some(me.as_str()), now)?;
                let state: i64 = tx.query_row(
                    "SELECT applied FROM events WHERE id = ?1",
                    params![e.id],
                    |r| r.get(0),
                )?;
                if state != ev::APPLIED {
                    return Err(SyncError::Invalid(if state == ev::REJECTED {
                        "not allowed".into()
                    } else {
                        "refers to something that does not exist here".into()
                    }));
                }
                // A membership change must also reach those it removes, so the
                // recipients are the members before and after it.
                let mut targets: Vec<DeviceId> = before;
                for d in conversations::member_devices(tx, &conv)? {
                    if !targets.contains(&d) {
                        targets.push(d);
                    }
                }
                targets.retain(|d| *d != ours);
                // Notes to Self go to this employee's own devices and nowhere else,
                // whatever the member table says.
                if conversations::is_notes(tx, &conv)? {
                    if conv != ConversationId::for_notes(&me) {
                        return Err(SyncError::NotMember);
                    }
                    let mine = devices_of(tx, me.as_str())?;
                    targets.retain(|d| mine.contains(d));
                }
                for t in &targets {
                    sync_queue::enqueue(tx, &e.id, t, now)?;
                }
                // Someone who joins needs the group itself, not only the event that
                // added them: queue everything they are allowed to see.
                if kind == EventKind::MemberAdded {
                    if let Ok(b) = qtonz_proto::cbor::decode::<MemberChange>(&e.body) {
                        let view = Visibility::load(tx, &conv, b.employee_id.as_str())?;
                        let devices = devices_of(tx, b.employee_id.as_str())?;
                        for old in ev::all_control_first(tx, &conv)? {
                            if view.allows(tx, &old)? {
                                for d in devices.iter().filter(|d| **d != ours) {
                                    sync_queue::enqueue(tx, &old.id, d, now)?;
                                }
                            }
                        }
                    }
                }
                // A deletion for everyone: remember every device it has to reach, so
                // that this device can say how far it has got and never more.
                if kind == EventKind::MessageDeleted {
                    for t in &targets {
                        let employee = employee_of(tx, t)?.unwrap_or_default();
                        deletions::add_target(tx, &e.id, t, &employee)?;
                    }
                }
                if kind == EventKind::MessageCreated {
                    messages::set_send_state(
                        tx,
                        &e.id,
                        if targets.is_empty() {
                            "stored"
                        } else {
                            "pending"
                        },
                    )?;
                }
                Ok(Authored { event: e, targets })
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /// Create a group with this employee as its first administrator. The group's id
    /// is the id of its creating event, so nobody else can create "the same" group.
    pub fn create_group(
        &self,
        name: &str,
        description: &str,
        members: &[EmployeeId],
        permissions: GroupPermissions,
    ) -> Result<Authored, SyncError> {
        let me = self.require_me()?;
        let ours = self.key.device_id();
        let key = self.key.clone();
        let mut all: Vec<EmployeeId> = vec![me.clone()];
        for m in members {
            if !all.contains(m) {
                all.push(m.clone());
            }
        }
        let body = qtonz_proto::cbor::encode(&GroupCreated {
            name: name.trim().to_string(),
            description: description.trim().to_string(),
            image: None,
            members: all,
            admins: vec![me.clone()],
            permissions,
        })?;
        let out = self.store.with_tx(move |tx| {
            let r: Result<Authored, SyncError> = (|| {
                let now = now_ms();
                let conv = ConversationId::new();
                groups::create_shell(tx, &conv, now)?;
                let mut e = Event {
                    id: EventId(conv.0),
                    conversation_id: conv,
                    author_device: ours,
                    author_employee: me.clone(),
                    seq: ev::take_next_seq(tx, &conv)?,
                    lamport: 1,
                    created_ms: now as u64,
                    kind: EventKind::GroupCreated,
                    body,
                    signature: vec![],
                };
                e.signature = key.sign(&e.signing_bytes()?).to_vec();
                if ev::insert(tx, &e, now, None)? != InsertOutcome::Inserted {
                    return Err(SyncError::Invalid("could not store the group".into()));
                }
                note_lamport(tx, &e, now)?;
                apply_pending(tx, &conv, Some(me.as_str()), now)?;
                if !conversations::is_member(tx, &conv, me.as_str())? {
                    return Err(SyncError::Invalid(
                        "the group name, description or member list is not valid".into(),
                    ));
                }
                let targets: Vec<DeviceId> = conversations::member_devices(tx, &conv)?
                    .into_iter()
                    .filter(|d| *d != ours)
                    .collect();
                for t in &targets {
                    sync_queue::enqueue(tx, &e.id, t, now)?;
                }
                Ok(Authored { event: e, targets })
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /// Send a broadcast: one event that creates its conversation, names the recipients
    /// and carries the message. `recipients` is the audience as resolved by the
    /// caller; the sender is never part of it.
    pub fn create_broadcast(
        &self,
        audience: BroadcastAudience,
        departments: &[String],
        recipients: &[EmployeeId],
        text: &str,
        attachments: Vec<AttachmentMeta>,
        directory_version: u64,
    ) -> Result<Authored, SyncError> {
        let me = self.require_me()?;
        let ours = self.key.device_id();
        let key = self.key.clone();
        let mut list: Vec<EmployeeId> = Vec::new();
        for r in recipients {
            if *r != me && !list.contains(r) {
                list.push(r.clone());
            }
        }
        let body = qtonz_proto::cbor::encode(&BroadcastCreated {
            audience,
            departments: departments.to_vec(),
            recipients: list,
            text: text.trim().to_string(),
            attachments,
            directory_version,
        })?;
        let out = self.store.with_tx(move |tx| {
            let r: Result<Authored, SyncError> = (|| {
                let now = now_ms();
                let conv = ConversationId::new();
                broadcasts::create_shell(tx, &conv, crate::broadcast::kind_of(audience), now)?;
                let mut e = Event {
                    id: EventId(conv.0),
                    conversation_id: conv,
                    author_device: ours,
                    author_employee: me.clone(),
                    seq: ev::take_next_seq(tx, &conv)?,
                    lamport: 1,
                    created_ms: now as u64,
                    kind: EventKind::BroadcastCreated,
                    body,
                    signature: vec![],
                };
                e.signature = key.sign(&e.signing_bytes()?).to_vec();
                if let Err(why) = crate::broadcast::valid_creation(&conv, &e) {
                    return Err(SyncError::Invalid(why.into()));
                }
                if ev::insert(tx, &e, now, None)? != InsertOutcome::Inserted {
                    return Err(SyncError::Invalid("could not store the broadcast".into()));
                }
                note_lamport(tx, &e, now)?;
                apply_pending(tx, &conv, Some(me.as_str()), now)?;
                if !broadcasts::exists(tx, &conv)? {
                    return Err(SyncError::Invalid(
                        "the broadcast was not accepted by this device".into(),
                    ));
                }
                let targets: Vec<DeviceId> = conversations::member_devices(tx, &conv)?
                    .into_iter()
                    .filter(|d| *d != ours)
                    .collect();
                for t in &targets {
                    sync_queue::enqueue(tx, &e.id, t, now)?;
                }
                messages::set_send_state(
                    tx,
                    &e.id,
                    if targets.is_empty() {
                        "stored"
                    } else {
                        "pending"
                    },
                )?;
                Ok(Authored { event: e, targets })
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /// Create a department channel. This employee must hold a channel grant in the
    /// signed directory; they do not have to be in the department, in which case
    /// they create it for others and are not a member of it themselves.
    pub fn create_channel(
        &self,
        department_id: &str,
        name: &str,
        description: &str,
    ) -> Result<Authored, SyncError> {
        let me = self.require_me()?;
        let ours = self.key.device_id();
        let key = self.key.clone();
        let body = qtonz_proto::cbor::encode(&ChannelCreated {
            department_id: department_id.trim().to_string(),
            name: name.trim().to_string(),
            description: description.trim().to_string(),
        })?;
        let out = self.store.with_tx(move |tx| {
            let r: Result<Authored, SyncError> = (|| {
                let now = now_ms();
                let conv = ConversationId::new();
                channels::create_shell(tx, &conv, now)?;
                let mut e = Event {
                    id: EventId(conv.0),
                    conversation_id: conv,
                    author_device: ours,
                    author_employee: me.clone(),
                    seq: ev::take_next_seq(tx, &conv)?,
                    lamport: 1,
                    created_ms: now as u64,
                    kind: EventKind::ChannelCreated,
                    body,
                    signature: vec![],
                };
                e.signature = key.sign(&e.signing_bytes()?).to_vec();
                if let Err(why) = crate::channel::authorized_creation(tx, &conv, &e) {
                    return Err(SyncError::Invalid(why.into()));
                }
                if ev::insert(tx, &e, now, None)? != InsertOutcome::Inserted {
                    return Err(SyncError::Invalid("could not store the channel".into()));
                }
                note_lamport(tx, &e, now)?;
                apply_pending(tx, &conv, Some(me.as_str()), now)?;
                if !channels::exists(tx, &conv)? {
                    return Err(SyncError::Invalid(
                        "the channel was not accepted by this device".into(),
                    ));
                }
                let targets: Vec<DeviceId> = conversations::member_devices(tx, &conv)?
                    .into_iter()
                    .filter(|d| *d != ours)
                    .collect();
                for t in &targets {
                    sync_queue::enqueue(tx, &e.id, t, now)?;
                }
                Ok(Authored { event: e, targets })
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /// The directory changed: bring every channel's member list in line with it, drop
    /// what was queued for people who left, and apply events that were waiting for
    /// their author to be in the department.
    pub fn directory_changed(&self) -> Result<DirectoryOutcome, SyncError> {
        let me = self.me();
        let out = self.store.with_tx(|tx| {
            let r: Result<DirectoryOutcome, SyncError> = (|| {
                let now = now_ms();
                let mut out = DirectoryOutcome::default();
                for (conv, _) in channels::all(tx)? {
                    let change = crate::channel::follow_directory(tx, &conv, now)?;
                    let stats = apply_pending(tx, &conv, me.as_ref().map(|m| m.as_str()), now)?;
                    // The grants may have changed too: a change of name or picture
                    // that this device accepted before it knew of a revocation no
                    // longer counts, here as on every other device.
                    let dropped = crate::channel::recompute(tx, &conv, None)? == Some(true);
                    out.members_added |= !change.added.is_empty();
                    out.new_messages += stats.new_messages;
                    out.notifications += stats.new_notifications;
                    if !change.is_empty() || stats.applied > 0 || dropped {
                        out.changed.push(conv);
                    }
                }
                Ok(out)
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /* ------------------------------------------------------------ receiving */

    /// Verify, store and apply a batch received from `from`. One transaction: either
    /// everything returned in `ack` is durable, or nothing is.
    pub fn receive_batch(
        &self,
        from: DeviceId,
        events: &[Event],
    ) -> Result<ReceiveOutcome, SyncError> {
        let me = self.me();
        let ours = self.key.device_id();
        let out = self.store.with_tx(|tx| {
            let r: Result<ReceiveOutcome, SyncError> = (|| {
                let now = now_ms();
                let mut out = ReceiveOutcome::default();
                let Some(from_emp) = employee_of(tx, &from)? else {
                    for e in events {
                        out.rejected.push((e.id, "sender device is not in the directory".into()));
                    }
                    return Ok(out);
                };
                let mut touched: BTreeSet<ConversationId> = BTreeSet::new();
                let mut inserted: Vec<EventId> = Vec::new();
                let mut bootstrapped = bootstrap_groups(tx, events, &from_emp, me.as_ref(), now)?;
                bootstrapped.extend(bootstrap_broadcasts(tx, events, me.as_ref(), now)?);
                bootstrapped.extend(bootstrap_channels(tx, events, me.as_ref(), now)?);
                let mut new_broadcasts: Vec<ConversationId> = Vec::new();
                // Channels that received something worth passing on at once.
                let mut channel_news: Vec<ConversationId> = Vec::new();
                for e in events {
                    if let Err(why) = validate(tx, e, &from_emp, me.as_ref()) {
                        debug!(event = %e.id, from = %from.short(), "event not accepted: {why}");
                        out.rejected.push((e.id, why));
                        continue;
                    }
                    match ev::insert(tx, e, now, Some(&from))? {
                        InsertOutcome::Inserted => {
                            note_lamport(tx, e, now)?;
                            if e.author_device == ours {
                                // Our own history coming back (e.g. after a restore).
                                ev::fast_forward_seq(tx, &e.conversation_id, e.seq + 1)?;
                            }
                            out.inserted += 1;
                            out.ack.push(e.id);
                            inserted.push(e.id);
                            touched.insert(e.conversation_id);
                            if e.kind == EventKind::BroadcastCreated {
                                new_broadcasts.push(e.conversation_id);
                            }
                            if !matches!(
                                e.kind,
                                EventKind::ReadMarker
                                    | EventKind::ReactionAdded
                                    | EventKind::ReactionRemoved
                                    | EventKind::FileResponse
                            ) {
                                channel_news.push(e.conversation_id);
                            }
                        }
                        InsertOutcome::Duplicate => {
                            out.duplicates += 1;
                            out.ack.push(e.id);
                        }
                        InsertOutcome::SeqConflict => {
                            warn!(event = %e.id, author = %e.author_device.short(), seq = e.seq, "sequence conflict: forked history from this author");
                            out.rejected.push((e.id, "sequence number already used by a different event".into()));
                        }
                    }
                }
                // A group whose creating event did not pass validation leaves nothing behind.
                for conv in &bootstrapped {
                    if !touched.contains(conv) {
                        tx.execute("DELETE FROM conversations WHERE conversation_id = ?1", params![conv])?;
                    }
                }
                for conv in &touched {
                    let stats = apply_pending(tx, conv, me.as_ref().map(|m| m.as_str()), now)?;
                    out.new_messages += stats.new_messages;
                    out.notifications += stats.new_notifications;
                    // Not the ones a rebuild applied again: only what just arrived.
                    out.file_responses.extend(
                        stats
                            .file_responses
                            .into_iter()
                            .filter(|id| inserted.contains(id)),
                    );
                }
                // Forward to our own other devices (they are members of everything we are).
                if let Some(me) = &me {
                    let mine = devices_of(tx, me.as_str())?;
                    for id in &inserted {
                        let author: DeviceId = tx.query_row("SELECT author_device FROM events WHERE id = ?1", params![id], |r| r.get(0))?;
                        for d in mine.iter().filter(|d| **d != ours && **d != from && **d != author) {
                            sync_queue::enqueue(tx, id, d, now)?;
                            if !out.relay_targets.contains(d) {
                                out.relay_targets.push(*d);
                            }
                        }
                    }
                }
                for conv in &touched {
                    // A broadcast is passed on when it arrives, not for every read
                    // marker or reaction after it: with a large audience those are
                    // many, and they reach everyone from their authors anyway.
                    // A channel likewise: messages are passed on, read markers and
                    // reactions travel from their authors.
                    let kind = groups::kind(tx, conv)?;
                    if kind.as_deref() == Some("group")
                        || new_broadcasts.contains(conv)
                        || (kind.as_deref() == Some(channels::KIND) && channel_news.contains(conv))
                    {
                        out.groups.push(*conv);
                    }
                }
                out.conversations = touched.into_iter().collect();
                Ok(out)
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /* --------------------------------------------------------------- offers */

    /// Our frontiers for every conversation we share with `peer`'s employee.
    /// `None` if the device is not in the directory.
    pub fn offer(&self, peer: DeviceId) -> Result<Option<SyncOffer>, SyncError> {
        self.offer_for(peer, None, false)
    }

    /// Like [`Self::offer`], limited to `only` (a partial offer) when given. `None`
    /// also when nothing in `only` is shared with the peer.
    pub fn offer_for(
        &self,
        peer: DeviceId,
        only: Option<&[ConversationId]>,
        reply: bool,
    ) -> Result<Option<SyncOffer>, SyncError> {
        let me = self.me();
        let out = self.store.with_conn(|c| {
            let Some(peer_emp) = employee_of(c, &peer)? else {
                return Ok(None);
            };
            let mut conversations_out = Vec::new();
            for conv in shared_conversations(c, &peer_emp, me.as_ref())? {
                if only.is_some_and(|o| !o.contains(&conv)) {
                    continue;
                }
                let fr = ev::frontier(c, &conv)?;
                conversations_out.push(ConversationFrontier {
                    conversation_id: conv,
                    frontier: fr
                        .iter()
                        .map(|f| FrontierEntry {
                            author_device: f.author_device,
                            max_seq: f.max_contiguous,
                        })
                        .collect(),
                    missing: fr
                        .iter()
                        .flat_map(|f| {
                            f.missing.iter().map(|(a, b)| MissingRange {
                                author_device: f.author_device,
                                from: *a,
                                to: *b,
                            })
                        })
                        .collect(),
                });
            }
            // A conversation named in `only` that this device has never heard of is
            // offered with an empty frontier: "I hold nothing of it". If the peer
            // counts this employee as a member, it answers with the whole of it.
            for conv in only.unwrap_or_default() {
                if !conversations::exists(c, conv)? {
                    conversations_out.push(ConversationFrontier {
                        conversation_id: *conv,
                        frontier: vec![],
                        missing: vec![],
                    });
                }
            }
            if only.is_some() && conversations_out.is_empty() {
                return Ok(None);
            }
            Ok(Some(SyncOffer {
                conversations: conversations_out,
                partial: only.is_some(),
                reply,
            }))
        })?;
        Ok(out)
    }

    /// See [`Self::on_offer_full`]; returns only the events to send.
    pub fn on_offer(
        &self,
        from: DeviceId,
        offer: &SyncOffer,
    ) -> Result<Vec<EventsBatch>, SyncError> {
        Ok(self.on_offer_full(from, offer)?.batches)
    }

    /// The peer told us what it holds: compute what it lacks, drop queue rows it no
    /// longer needs, and fast-forward our own sequence counters if the peer has seen
    /// more of our events than we remember (restore from an old backup).
    ///
    /// `peer_ahead` reports that the offer shows events we do not hold; the caller
    /// then sends its own offer back (unless this one was already a reply) so that the
    /// peer fills us in.
    pub fn on_offer_full(
        &self,
        from: DeviceId,
        offer: &SyncOffer,
    ) -> Result<OfferReply, SyncError> {
        let me = self.me();
        let ours = self.key.device_id();
        let out = self.store.with_tx(|tx| {
            let r: Result<OfferReply, SyncError> = (|| {
                let Some(from_emp) = employee_of(tx, &from)? else {
                    return Ok(OfferReply::default());
                };
                let mut peer_ahead = false;
                let mut changed: Vec<ConversationId> = Vec::new();
                for t in &offer.conversations {
                    if !conversations::exists(tx, &t.conversation_id)? {
                        peer_ahead = true;
                        continue;
                    }
                    for f in &t.frontier {
                        if f.max_seq > ev::max_contiguous(tx, &t.conversation_id, &f.author_device)?
                        {
                            peer_ahead = true;
                        }
                    }
                }
                let theirs: HashMap<ConversationId, &ConversationFrontier> = offer
                    .conversations
                    .iter()
                    .map(|c| (c.conversation_id, c))
                    .collect();
                let mut to_send: Vec<Event> = Vec::new();
                for conv in shared_conversations(tx, &from_emp, me.as_ref())? {
                    let their = theirs.get(&conv);
                    // A partial offer says nothing about conversations it leaves out.
                    if offer.partial && their.is_none() {
                        continue;
                    }
                    let their_max = |dev: &DeviceId| {
                        their
                            .and_then(|t| t.frontier.iter().find(|f| f.author_device == *dev))
                            .map(|f| f.max_seq)
                            .unwrap_or(0)
                    };
                    let their_missing = |dev: &DeviceId| -> Vec<(u64, u64)> {
                        their
                            .map(|t| {
                                t.missing
                                    .iter()
                                    .filter(|m| m.author_device == *dev)
                                    .map(|m| (m.from, m.to))
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    if let Some(t) = their {
                        // The peer holds the first event of the device that sent the
                        // broadcast: the broadcast itself. That is delivery, however
                        // it got there.
                        if let Some(sender) = broadcasts::sender_device(tx, &conv)? {
                            if t.frontier
                                .iter()
                                .any(|f| f.author_device == sender && f.max_seq >= 1)
                                && broadcasts::mark_delivered(tx, &conv, &from_emp, now_ms())?
                            {
                                changed.push(conv);
                            }
                        }
                        for f in &t.frontier {
                            // The peer holds our events up to here, deletions included.
                            if f.author_device == ours
                                && deletions::confirm_held(
                                    tx,
                                    &conv,
                                    &ours,
                                    &from,
                                    f.max_seq,
                                    now_ms(),
                                )? > 0
                                && !changed.contains(&conv)
                            {
                                changed.push(conv);
                            }
                            sync_queue::remove_held(tx, &from, &conv, &f.author_device, f.max_seq)?;
                            if f.author_device == ours {
                                let highest = t
                                    .missing
                                    .iter()
                                    .filter(|m| m.author_device == ours)
                                    .map(|m| m.to + 1)
                                    .max()
                                    .unwrap_or(0)
                                    .max(f.max_seq);
                                ev::fast_forward_seq(tx, &conv, highest + 1)?;
                            }
                        }
                    }
                    // In a group the peer gets only what its employee may see.
                    let view = Visibility::load(tx, &conv, &from_emp)?;
                    for f in ev::frontier(tx, &conv)? {
                        let max = their_max(&f.author_device);
                        let missing = their_missing(&f.author_device);
                        let beyond = missing.iter().map(|m| m.1).max().unwrap_or(0).max(max);
                        for e in ev::after(tx, &conv, &f.author_device, max)? {
                            // Above their contiguous prefix they hold everything that
                            // is not inside one of their reported gaps, up to `beyond`.
                            if (e.seq > beyond
                                || missing.iter().any(|(a, b)| e.seq >= *a && e.seq <= *b))
                                && view.allows(tx, &e)?
                            {
                                to_send.push(e);
                            }
                        }
                    }
                }
                // Group control events first, so the receiver knows the group and its
                // members before it sees what was said in it.
                to_send.sort_by_key(|e| {
                    (
                        e.conversation_id,
                        !is_control(e.kind),
                        e.lamport,
                        e.created_ms,
                        e.id,
                    )
                });
                Ok(OfferReply {
                    batches: batches(to_send),
                    peer_ahead,
                    changed,
                })
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /* ---------------------------------------------------------------- queue */

    /// Events queued for `device` that are due now, in batches.
    pub fn take_queue(&self, device: DeviceId) -> Result<Vec<EventsBatch>, SyncError> {
        let events = self
            .store
            .with_tx(|tx| sync_queue::take_due(tx, &device, now_ms(), RETRY_AFTER_MS, 2000))?;
        Ok(batches(events))
    }

    /// `device` (re)connected: everything queued for it may be sent again.
    pub fn peer_connected(&self, device: DeviceId) -> Result<(), SyncError> {
        self.store
            .with_conn(|c| sync_queue::reset_attempts(c, &device))?;
        Ok(())
    }

    /// The device confirmed durable storage. Returns the conversations whose delivery
    /// state changed.
    pub fn on_ack(
        &self,
        from: DeviceId,
        ids: &[EventId],
    ) -> Result<Vec<ConversationId>, SyncError> {
        let ours = self.key.device_id();
        let out = self.store.with_tx(|tx| {
            let r: Result<Vec<ConversationId>, SyncError> = (|| {
                let now = now_ms();
                let from_emp = employee_of(tx, &from)?.unwrap_or_default();
                let mut changed = BTreeSet::new();
                for id in ids {
                    sync_queue::remove(tx, id, &from)?;
                    let row: Option<(ConversationId, DeviceId, i64)> = tx
                        .query_row(
                            "SELECT conversation_id, author_device, kind FROM events WHERE id = ?1",
                            params![id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    let Some((conv, author, kind)) = row else {
                        continue;
                    };
                    if kind == EventKind::MessageDeleted as u16 as i64
                        && deletions::confirm(tx, id, &from, now)?
                    {
                        changed.insert(conv);
                    }
                    let is_broadcast = kind == EventKind::BroadcastCreated as u16 as i64;
                    if is_broadcast && broadcasts::mark_delivered(tx, &conv, &from_emp, now)? {
                        changed.insert(conv);
                    }
                    if author == ours
                        && (kind == EventKind::MessageCreated as u16 as i64 || is_broadcast)
                    {
                        messages::record_receipt(tx, id, &from, &from_emp, now)?;
                        let left = sync_queue::targets_left(tx, id)?;
                        messages::set_send_state(
                            tx,
                            id,
                            if left == 0 {
                                "delivered_all"
                            } else {
                                "delivered_some"
                            },
                        )?;
                        changed.insert(conv);
                    }
                }
                Ok(changed.into_iter().collect())
            })();
            r.map_err(Into::into)
        })?;
        Ok(out)
    }

    /// Distinct events still waiting for at least one device.
    pub fn pending_count(&self) -> u32 {
        self.store
            .with_conn(sync_queue::pending_events)
            .unwrap_or(0)
    }

    /// A device was revoked: nothing will ever be delivered to it.
    /// Messages that were waiting only for that device stop showing as pending.
    /// Returns the number of queue rows removed.
    pub fn drop_device(&self, device: DeviceId) -> Result<usize, SyncError> {
        let n = self.store.with_tx(|tx| {
            let ids: Vec<EventId> = {
                let mut st = tx.prepare("SELECT event_id FROM sync_queue WHERE target_device = ?1")?;
                let rows = st.query_map(params![device], |r| r.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            let n = sync_queue::drop_target(tx, &device)?;
            deletions::drop_device(tx, &device)?;
            for id in &ids {
                if sync_queue::targets_left(tx, id)? == 0 {
                    tx.execute(
                        "UPDATE messages SET send_state = CASE
                             WHEN (SELECT COUNT(*) FROM message_receipts r WHERE r.message_id = ?1) > 0 THEN 'delivered_all'
                             ELSE 'stored' END
                         WHERE message_id = ?1 AND send_state IN ('pending', 'delivered_some')",
                        params![id],
                    )?;
                }
            }
            Ok(n)
        })?;
        Ok(n)
    }
}

/* ------------------------------------------------------------------ helpers */

fn employee_of(conn: &Connection, device: &DeviceId) -> Result<Option<String>, SyncError> {
    Ok(conn
        .query_row(
            "SELECT employee_id FROM devices WHERE device_id = ?1",
            params![device],
            |r| r.get(0),
        )
        .optional()?)
}

/// Why nothing is taken into, written into or offered from a squatted row.
const SQUATTED: &str =
    "this conversation id belongs to a direct conversation or to somebody's notes, and what is stored under it is neither";

/// A conversation of another kind stored under an id that is computed from names
/// (a direct conversation's, or somebody's Notes to Self). No rule of this build
/// creates such a row; one written by an earlier build, or by anything else, is
/// inert: nothing is accepted into it, authored in it or offered from it.
fn squatted(conn: &Connection, conv: &ConversationId) -> Result<bool, SyncError> {
    if !conv.is_derived() {
        return Ok(false);
    }
    Ok(conversations::kind_of(conn, conv)?
        .is_some_and(|k| k != conversations::KIND_DM && k != conversations::KIND_NOTES))
}

fn devices_of(conn: &Connection, employee: &str) -> Result<Vec<DeviceId>, SyncError> {
    let mut st =
        conn.prepare("SELECT device_id FROM devices WHERE employee_id = ?1 AND status = 'active'")?;
    let rows = st.query_map(params![employee], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Conversations both we and `peer_emp` hold. Our own other devices share everything.
fn shared_conversations(
    conn: &Connection,
    peer_emp: &str,
    me: Option<&EmployeeId>,
) -> Result<Vec<ConversationId>, SyncError> {
    let mut shared = Vec::new();
    if me.map(|m| m.as_str() == peer_emp).unwrap_or(false) {
        for conv in conversations::all_ids(conn)? {
            if !squatted(conn, &conv)? {
                shared.push(conv);
            }
        }
    } else {
        // "Ever", not "currently": someone removed from a group must still learn
        // that they were removed. What they receive is limited by `Visibility`.
        // Never somebody's Notes to Self: those are shared with nobody.
        for conv in groups::with_member_ever(conn, peer_emp)? {
            if !conversations::is_notes(conn, &conv)? && !squatted(conn, &conv)? {
                shared.push(conv);
            }
        }
    }
    Ok(shared)
}

pub fn is_control(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::GroupCreated
            | EventKind::GroupUpdated
            | EventKind::MemberAdded
            | EventKind::MemberRemoved
            | EventKind::AdminGranted
            | EventKind::AdminRevoked
            | EventKind::BroadcastCreated
            | EventKind::ChannelCreated
    )
}

/// Which events of a conversation an employee's devices may receive.
///
/// * Direct conversation: everything.
/// * Notes to Self: everything, to the owner; the owner is the only member, so no
///   other employee ever gets as far as this check ([`shared_conversations`]).
/// * Broadcast: everything (only members share it, and its member list never changes).
/// * Department channel: everything while the directory lists them in the department,
///   nothing otherwise.
/// * Group, control events: all of them while a member; up to and including their own
///   removal afterwards (a replay needs the full control history).
/// * Group, content events: those from the periods in which they were a member. If the
///   group shares history with people who join, also everything before they joined.
///   Never anything after they left.
struct Visibility {
    /// `Some(member now)` for a department channel.
    channel: Option<bool>,
    group: bool,
    /// (first joined, left for good); `None`: never a member.
    bounds: Option<(u64, Option<u64>)>,
    share_history: bool,
    employee: String,
}

impl Visibility {
    fn load(conn: &Connection, conv: &ConversationId, employee: &str) -> Result<Self, SyncError> {
        let kind = groups::kind(conn, conv)?;
        let group = kind.as_deref() == Some("group");
        Ok(Self {
            channel: if kind.as_deref() == Some(channels::KIND) {
                Some(conversations::is_member(conn, conv, employee)?)
            } else {
                None
            },
            group,
            bounds: if group {
                groups::member_bounds(conn, conv, employee)?
            } else {
                None
            },
            share_history: group
                && PermissionHistory::parse(&groups::permissions_json(conn, conv)?)
                    .current()
                    .share_history_on_join,
            employee: employee.to_string(),
        })
    }

    fn allows(&self, conn: &Connection, e: &Event) -> Result<bool, SyncError> {
        if let Some(member) = self.channel {
            return Ok(member);
        }
        if !self.group {
            return Ok(true);
        }
        let Some((_, left)) = self.bounds else {
            return Ok(false);
        };
        if is_control(e.kind) {
            return Ok(left.is_none_or(|l| e.lamport <= l));
        }
        if left.is_some_and(|l| e.lamport >= l) {
            return Ok(false);
        }
        if self.share_history {
            return Ok(true);
        }
        Ok(groups::role_at(conn, &e.conversation_id, &self.employee, e.lamport)?.is_some())
    }
}

/// A batch may introduce a group this device has never heard of. It is accepted when
/// the batch carries the group's creating event and there is a reason to believe this
/// employee belongs in it: they are named as a member, the batch adds them, or the
/// sender is one of the founding members (or another device of this employee).
/// Returns the conversations created here.
fn bootstrap_groups(
    conn: &Connection,
    events: &[Event],
    from_emp: &str,
    me: Option<&EmployeeId>,
    now: i64,
) -> Result<Vec<ConversationId>, SyncError> {
    let mut created = Vec::new();
    let Some(me) = me else {
        return Ok(created);
    };
    for e in events.iter().filter(|e| e.kind == EventKind::GroupCreated) {
        let conv = e.conversation_id;
        // A group's id is the id of its creating event, drawn when it was created:
        // never one that is computed from names (a direct conversation's, or
        // somebody's Notes to Self), whoever the event names as members.
        if e.id.as_uuid() != conv.as_uuid()
            || conv.is_derived()
            || groups::kind(conn, &conv)?.is_some()
        {
            continue;
        }
        let Ok(body) = qtonz_proto::cbor::decode::<GroupCreated>(&e.body) else {
            continue;
        };
        let named = body.members.contains(me) || body.admins.contains(me);
        let vouched = from_emp == me.as_str()
            || body.members.iter().any(|m| m.as_str() == from_emp)
            || body.admins.iter().any(|m| m.as_str() == from_emp);
        let added = events.iter().any(|x| {
            x.conversation_id == conv
                && x.kind == EventKind::MemberAdded
                && qtonz_proto::cbor::decode::<MemberChange>(&x.body)
                    .map(|b| &b.employee_id == me)
                    .unwrap_or(false)
        });
        if named || vouched || added {
            groups::create_shell(conn, &conv, now)?;
            created.push(conv);
        }
    }
    Ok(created)
}

/// A batch may bring a broadcast this device has never heard of. It is accepted when
/// the batch carries a well-formed creating event that names this employee as a
/// recipient, or that this employee authored on another device. Being vouched for by
/// the sender is not enough here: nobody can be added to a broadcast later.
/// Returns the conversations created here.
fn bootstrap_broadcasts(
    conn: &Connection,
    events: &[Event],
    me: Option<&EmployeeId>,
    now: i64,
) -> Result<Vec<ConversationId>, SyncError> {
    let mut created = Vec::new();
    let Some(me) = me else {
        return Ok(created);
    };
    for e in events
        .iter()
        .filter(|e| e.kind == EventKind::BroadcastCreated)
    {
        let conv = e.conversation_id;
        if groups::kind(conn, &conv)?.is_some() {
            continue;
        }
        let Ok(body) = crate::broadcast::valid_creation(&conv, e) else {
            continue;
        };
        if e.author_employee == *me || body.recipients.contains(me) {
            broadcasts::create_shell(conn, &conv, crate::broadcast::kind_of(body.audience), now)?;
            created.push(conv);
        }
    }
    Ok(created)
}

/// A batch may bring a department channel this device has never heard of. It is
/// accepted when the batch carries a creating event that is fully valid here (well
/// formed, and its author held a channel grant then) and this employee is in that
/// department by this device's directory, or created the channel on another device.
/// If the directory that says so has not arrived yet, the events are not accepted
/// and not acknowledged, so the sender offers them again.
/// Returns the conversations created here.
fn bootstrap_channels(
    conn: &Connection,
    events: &[Event],
    me: Option<&EmployeeId>,
    now: i64,
) -> Result<Vec<ConversationId>, SyncError> {
    let mut created = Vec::new();
    let Some(me) = me else {
        return Ok(created);
    };
    for e in events
        .iter()
        .filter(|e| e.kind == EventKind::ChannelCreated)
    {
        let conv = e.conversation_id;
        if groups::kind(conn, &conv)?.is_some() {
            continue;
        }
        let Ok(body) = crate::channel::authorized_creation(conn, &conv, e) else {
            continue;
        };
        if e.author_employee == *me
            || channels::in_department(conn, me.as_str(), &body.department_id)?
        {
            channels::create_shell(conn, &conv, now)?;
            created.push(conv);
        }
    }
    Ok(created)
}

/// The acceptance rules of `docs/02` §4.1. `Err` carries the reason; such events are
/// neither stored nor acknowledged, so the sender offers them again later (useful when
/// the directory entry for a new device simply has not arrived yet).
fn validate(
    conn: &Connection,
    e: &Event,
    from_emp: &str,
    me: Option<&EmployeeId>,
) -> Result<(), String> {
    if e.kind.is_local_only() {
        return Err("local-only event kind".into());
    }
    if e.seq == 0 {
        return Err("sequence numbers start at 1".into());
    }
    let dev: Option<(Vec<u8>, String)> = conn
        .query_row(
            "SELECT pubkey, employee_id FROM devices WHERE device_id = ?1",
            params![e.author_device],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|x| x.to_string())?;
    let Some((pubkey, dev_emp)) = dev else {
        return Err("author device is not in the directory".into());
    };
    if dev_emp != e.author_employee.as_str() {
        return Err("author device does not belong to the stated employee".into());
    }
    let bytes = e.signing_bytes().map_err(|x| x.to_string())?;
    if !verify_signature(&pubkey, &bytes, &e.signature) {
        return Err("bad signature".into());
    }
    let author = e.author_employee.as_str();
    // In a group, whether the author was a member at that point is decided when the
    // event is applied, against the replayed membership history: the events that
    // make someone a member may still be on their way.
    // A broadcast likewise: its members are named by its creating event, which may be
    // in this very batch and is applied after all of it has been stored.
    let kind = groups::kind(conn, &e.conversation_id).map_err(|x| x.to_string())?;
    // The id of a direct conversation, or of somebody's Notes to Self, can be
    // computed by anyone. Whatever else is stored under such an id is not a
    // conversation anything is taken into; and an event that would create a group,
    // a broadcast or a channel never belongs under one.
    if e.conversation_id.is_derived()
        && (squatted(conn, &e.conversation_id).map_err(|x| x.to_string())?
            || matches!(
                e.kind,
                EventKind::GroupCreated | EventKind::BroadcastCreated | EventKind::ChannelCreated
            ))
    {
        return Err(SQUATTED.into());
    }
    if kind.as_deref() == Some(channels::KIND) {
        // A device takes channel events only while its own employee is in the
        // department (or for what that employee wrote elsewhere). A sender whose
        // directory is older than ours may still try; this is where it stops.
        let department =
            channels::department_of(conn, &e.conversation_id).map_err(|x| x.to_string())?;
        if let (Some(d), Some(me)) = (department, me) {
            let member =
                channels::in_department(conn, me.as_str(), &d).map_err(|x| x.to_string())?;
            if !member && author != me.as_str() {
                return Err("this employee is not in the channel's department".into());
            }
        }
        if e.kind == EventKind::GroupUpdated {
            // A change of name or picture: only from who might manage the channel
            // at the time it states, a question every device answers alike from
            // the signed directory. Refused here, it is neither stored nor looked
            // at again; a device whose directory is only late is offered it again.
            if !crate::channel::may_manage_at(conn, &e.conversation_id, author, e.created_ms)
                .map_err(|x| x.to_string())?
            {
                return Err(
                    "its author neither created the channel nor held a channel grant at that time"
                        .into(),
                );
            }
        } else if e.kind != EventKind::ChannelCreated
            && !conversations::is_member(conn, &e.conversation_id, author)
                .map_err(|x| x.to_string())?
        {
            // Somebody the directory does not put in the department: the event
            // will wait (the directory may only be late). Not without limit.
            let waiting: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM events WHERE applied = 0 AND conversation_id = ?1",
                    params![e.conversation_id],
                    |r| r.get(0),
                )
                .map_err(|x| x.to_string())?;
            if waiting >= MAX_WAITING_PER_CHANNEL as i64 {
                return Err("too many events are already waiting in this channel".into());
            }
        }
        return Ok(());
    }
    if kind
        .as_deref()
        .is_some_and(|k| k == "group" || broadcasts::is_kind(k))
    {
        return Ok(());
    }
    // Notes to Self: written by one employee, on their own devices, for their own
    // devices. Nothing in such a conversation is taken from, or on behalf of,
    // anybody else, whatever the member list of this device says; and a device
    // holds no notes but those of its own employee.
    let own_notes = me.map(ConversationId::for_notes);
    if kind.as_deref() == Some(conversations::KIND_NOTES) || own_notes == Some(e.conversation_id) {
        let Some(me) = me else {
            return Err("not enrolled".into());
        };
        if own_notes != Some(e.conversation_id) {
            return Err("these are the notes of another employee".into());
        }
        if author != me.as_str() {
            return Err("only its owner writes in a notes conversation".into());
        }
        if from_emp != me.as_str() {
            return Err("notes are accepted only from the owner's own devices".into());
        }
        // The first note written on another device of this employee.
        conversations::ensure_notes(conn, &e.conversation_id, me.as_str(), now_ms())
            .map_err(|x| x.to_string())?;
        return Ok(());
    }
    if !conversations::exists(conn, &e.conversation_id).map_err(|x| x.to_string())? {
        // An unknown conversation is acceptable only if it is a DM we are a party to.
        let Some(me) = me else {
            return Err("not enrolled".into());
        };
        let other = if ConversationId::for_dm(&e.author_employee, me) == e.conversation_id {
            Some(me.as_str().to_string())
        } else if author == me.as_str() {
            // Authored by another device of ours: find the counterpart.
            let mut st = conn
                .prepare("SELECT employee_id FROM users")
                .map_err(|x| x.to_string())?;
            let users: Vec<String> = st
                .query_map([], |r| r.get(0))
                .map_err(|x| x.to_string())?
                .filter_map(|r| r.ok())
                .collect();
            users.into_iter().find(|u| {
                ConversationId::for_dm(me, &EmployeeId::new(u.as_str())) == e.conversation_id
            })
        } else {
            None
        };
        let Some(other) = other else {
            return Err("unknown conversation".into());
        };
        conversations::ensure_dm(conn, &e.conversation_id, author, &other, now_ms())
            .map_err(|x| x.to_string())?;
    }
    if !conversations::is_member(conn, &e.conversation_id, author).map_err(|x| x.to_string())? {
        return Err("author is not a member of the conversation".into());
    }
    if !conversations::is_member(conn, &e.conversation_id, from_emp).map_err(|x| x.to_string())? {
        return Err("sender is not a member of the conversation".into());
    }
    Ok(())
}

fn batches(events: Vec<Event>) -> Vec<EventsBatch> {
    let mut out = Vec::new();
    let mut cur: Vec<Event> = Vec::new();
    let mut size = 0usize;
    for e in events {
        let s = e.body.len() + 256;
        if !cur.is_empty() && (cur.len() >= MAX_EVENTS_PER_FRAME || size + s > MAX_BATCH_BYTES) {
            out.push(EventsBatch {
                events: std::mem::take(&mut cur),
            });
            size = 0;
        }
        size += s;
        cur.push(e);
    }
    if !cur.is_empty() {
        out.push(EventsBatch { events: cur });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use qtonz_proto::cbor;
    use qtonz_proto::events::{
        MessageCreated, MessageDeleted, MessageEdited, Reaction, ReadMarker,
    };
    use qtonz_store::repo::{devices as devices_repo, directory};
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};

    struct Node {
        engine: SyncEngine,
        store: Arc<Store>,
        emp: EmployeeId,
    }

    impl Node {
        fn dev(&self) -> DeviceId {
            self.engine.device_id()
        }
    }

    /// Build nodes `(employee id)` sharing one directory.
    fn network(emps: &[&str]) -> Vec<Node> {
        let keys: Vec<DeviceKey> = emps.iter().map(|_| DeviceKey::generate()).collect();
        emps.iter()
            .zip(keys.iter())
            .map(|(emp, key)| {
                let store = Arc::new(Store::open_in_memory().unwrap());
                seed_directory(&store, emps, &keys);
                Node {
                    engine: SyncEngine::new(
                        store.clone(),
                        key.clone(),
                        Some(EmployeeId::new(*emp)),
                    ),
                    store,
                    emp: EmployeeId::new(*emp),
                }
            })
            .collect()
    }

    fn seed_directory(store: &Store, emps: &[&str], keys: &[DeviceKey]) {
        store
            .with_conn(|c| {
                for (i, (emp, key)) in emps.iter().zip(keys.iter()).enumerate() {
                    directory::upsert_user(
                        c,
                        &directory::UserRow {
                            employee_id: emp.to_string(),
                            display_name: emp.to_string(),
                            department_id: None,
                            designation: None,
                            email: None,
                            is_admin: false,
                            status: "active".into(),
                            directory_version: 1,
                        },
                        1,
                    )?;
                    devices_repo::upsert_device(
                        c,
                        &devices_repo::DeviceRow {
                            device_id: key.device_id(),
                            pubkey: key.public_key_bytes().to_vec(),
                            employee_id: emp.to_string(),
                            device_name: format!("dev{i}"),
                            platform: None,
                            auth_cert: vec![],
                            auth_serial: i as i64 + 1,
                            auth_issued_ms: 1,
                            auth_expires_ms: None,
                            status: "active".into(),
                            revoked_reason: None,
                            last_seen_ms: None,
                            trust: "active".into(),
                        },
                        1,
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }

    fn msg(text: &str) -> Vec<u8> {
        cbor::encode(&MessageCreated {
            text: text.into(),
            mentions: vec![],
            reply_to: None,
            attachments: vec![],
            forwarded_from: None,
        })
        .unwrap()
    }

    /// Deliver batches from `a` to `b`; `ack` controls whether the ACK makes it back.
    fn deliver(a: &Node, b: &Node, batches: Vec<EventsBatch>, ack: bool) {
        for batch in batches {
            let out = b.engine.receive_batch(a.dev(), &batch.events).unwrap();
            if ack {
                a.engine.on_ack(b.dev(), &out.ack).unwrap();
            }
        }
    }

    fn flush(a: &Node, b: &Node, ack: bool) {
        deliver(a, b, a.engine.take_queue(b.dev()).unwrap(), ack);
    }

    /// What happens when two devices connect: both sides offer, both sides fill in.
    fn connect(a: &Node, b: &Node) {
        a.engine.peer_connected(b.dev()).unwrap();
        b.engine.peer_connected(a.dev()).unwrap();
        let oa = a.engine.offer(b.dev()).unwrap().unwrap();
        let ob = b.engine.offer(a.dev()).unwrap().unwrap();
        deliver(b, a, b.engine.on_offer(a.dev(), &oa).unwrap(), true);
        deliver(a, b, a.engine.on_offer(b.dev(), &ob).unwrap(), true);
        flush(a, b, true);
        flush(b, a, true);
    }

    fn log(n: &Node, conv: &ConversationId) -> Vec<EventId> {
        n.store
            .with_conn(|c| ev::all(c, conv))
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect()
    }

    type View = Vec<(EventId, Option<String>, bool, Vec<(String, String)>)>;
    fn view(n: &Node, conv: &ConversationId) -> View {
        n.store
            .with_conn(|c| messages::list(c, conv, None, 100_000))
            .unwrap()
            .into_iter()
            .map(|m| {
                (
                    m.message_id,
                    m.text,
                    m.deleted_ms.is_some(),
                    m.reactions
                        .into_iter()
                        .map(|r| (r.employee_id, r.emoji))
                        .collect(),
                )
            })
            .collect()
    }

    #[test]
    fn dm_delivery_ack_receipts_and_unread() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let au = a
            .engine
            .author(conv, EventKind::MessageCreated, msg("hello"))
            .unwrap();
        assert_eq!(au.targets, vec![b.dev()]);
        assert_eq!(au.event.seq, 1);
        assert_eq!(a.engine.pending_count(), 1);
        let row = &a
            .store
            .with_conn(|c| messages::list(c, &conv, None, 10))
            .unwrap()[0];
        assert_eq!(row.send_state, "pending");

        flush(a, b, true);
        assert_eq!(a.engine.pending_count(), 0);
        let row = &a
            .store
            .with_conn(|c| messages::list(c, &conv, None, 10))
            .unwrap()[0];
        assert_eq!(row.send_state, "delivered_all");
        assert_eq!(row.delivered_devices, 1);

        // B created the DM on first contact, has the message and one unread.
        let convs = b.store.with_conn(conversations::list).unwrap();
        assert_eq!(convs.len(), 1);
        assert_eq!(convs[0].unread_count, 1);
        assert_eq!(convs[0].last_text.as_deref(), Some("hello"));
        // B reads; the marker syncs back and clears nothing on A (A has no unread).
        let up_to = b
            .store
            .with_conn(|c| conversations::lamport(c, &conv))
            .unwrap();
        b.engine
            .author(
                conv,
                EventKind::ReadMarker,
                cbor::encode(&ReadMarker {
                    up_to_lamport: up_to,
                })
                .unwrap(),
            )
            .unwrap();
        assert_eq!(
            b.store.with_conn(conversations::list).unwrap()[0].unread_count,
            0
        );
        flush(b, a, true);
        assert_eq!(
            a.store
                .with_conn(|c| messages::read_marker(c, &conv, "QT-B"))
                .unwrap(),
            up_to
        );
    }

    #[test]
    fn lost_ack_causes_resend_but_never_a_duplicate() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        a.engine
            .author(conv, EventKind::MessageCreated, msg("once"))
            .unwrap();
        flush(a, b, false); // B stored it, the ACK was lost
        assert_eq!(a.engine.pending_count(), 1);
        // Not due again until the retry window passes or the peer reconnects.
        assert!(a.engine.take_queue(b.dev()).unwrap().is_empty());
        a.engine.peer_connected(b.dev()).unwrap();
        let again = a.engine.take_queue(b.dev()).unwrap();
        assert_eq!(again.len(), 1);
        let out = b.engine.receive_batch(a.dev(), &again[0].events).unwrap();
        assert_eq!((out.inserted, out.duplicates), (0, 1));
        a.engine.on_ack(b.dev(), &out.ack).unwrap();
        assert_eq!(a.engine.pending_count(), 0);
        assert_eq!(view(b, &conv).len(), 1);
    }

    #[test]
    fn offline_messages_recovered_on_connect_in_both_directions() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        b.engine.ensure_dm(&a.emp).unwrap();
        for i in 0..5 {
            a.engine
                .author(conv, EventKind::MessageCreated, msg(&format!("a{i}")))
                .unwrap();
            b.engine
                .author(conv, EventKind::MessageCreated, msg(&format!("b{i}")))
                .unwrap();
        }
        assert_eq!(view(a, &conv).len(), 5);
        connect(a, b);
        assert_eq!(log(a, &conv), log(b, &conv));
        assert_eq!(log(a, &conv).len(), 10);
        assert_eq!(view(a, &conv), view(b, &conv));
        assert_eq!(a.engine.pending_count() + b.engine.pending_count(), 0);
        // Connecting again transfers nothing.
        let oa = a.engine.offer(b.dev()).unwrap().unwrap();
        assert!(b.engine.on_offer(a.dev(), &oa).unwrap().is_empty());
    }

    #[test]
    fn tampering_foreign_authors_and_seq_conflicts_are_refused() {
        let n = network(&["QT-A", "QT-B", "QT-C"]);
        let (a, b, c) = (&n[0], &n[1], &n[2]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let good = a
            .engine
            .author(conv, EventKind::MessageCreated, msg("real"))
            .unwrap()
            .event;

        // Tampered body: signature no longer matches.
        let mut bad = good.clone();
        bad.body = msg("forged");
        let out = b.engine.receive_batch(a.dev(), &[bad]).unwrap();
        assert!(out.ack.is_empty());
        assert!(out.rejected[0].1.contains("signature"));

        // C is not a member of the A–B conversation, even with a valid signature.
        let mut intruder = Event {
            id: EventId::new(),
            conversation_id: conv,
            author_device: c.dev(),
            author_employee: c.emp.clone(),
            seq: 1,
            lamport: 9,
            created_ms: 1,
            kind: EventKind::MessageCreated,
            body: msg("let me in"),
            signature: vec![],
        };
        let ckey = &c.engine.key;
        intruder.signature = ckey.sign(&intruder.signing_bytes().unwrap()).to_vec();
        b.engine
            .receive_batch(a.dev(), std::slice::from_ref(&good))
            .unwrap();
        let out = b.engine.receive_batch(c.dev(), &[intruder]).unwrap();
        assert!(out.ack.is_empty(), "{out:?}");

        // Claiming another employee's identity with one's own device.
        let mut imp = good.clone();
        imp.id = EventId::new();
        imp.author_device = c.dev();
        imp.signature = ckey.sign(&imp.signing_bytes().unwrap()).to_vec();
        let out = b.engine.receive_batch(a.dev(), &[imp]).unwrap();
        assert!(out.rejected[0].1.contains("does not belong"));

        // Same author + seq with a different id: forked history is refused.
        let mut fork = good.clone();
        fork.id = EventId::new();
        fork.body = msg("other");
        fork.signature = a.engine.key.sign(&fork.signing_bytes().unwrap()).to_vec();
        let out = b.engine.receive_batch(a.dev(), &[fork]).unwrap();
        assert!(out.rejected[0].1.contains("sequence"));
        assert_eq!(view(b, &conv).len(), 1);
    }

    #[test]
    fn edit_delete_reaction_rules_and_out_of_order_arrival() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let m = a
            .engine
            .author(conv, EventKind::MessageCreated, msg("v1"))
            .unwrap()
            .event;
        let edit = a
            .engine
            .author(
                conv,
                EventKind::MessageEdited,
                cbor::encode(&MessageEdited {
                    message_id: m.id,
                    text: "v2".into(),
                    mentions: vec![],
                })
                .unwrap(),
            )
            .unwrap()
            .event;

        // The edit arrives before the message: stored, applied once the message comes.
        let out = b
            .engine
            .receive_batch(a.dev(), std::slice::from_ref(&edit))
            .unwrap();
        assert_eq!(out.ack.len(), 1);
        assert!(view(b, &conv).is_empty());
        b.engine
            .receive_batch(a.dev(), std::slice::from_ref(&m))
            .unwrap();
        assert_eq!(view(b, &conv)[0].1.as_deref(), Some("v2"));

        // B may react but not edit or delete A's message.
        b.engine
            .author(
                conv,
                EventKind::ReactionAdded,
                cbor::encode(&Reaction {
                    message_id: m.id,
                    emoji: "👍".into(),
                })
                .unwrap(),
            )
            .unwrap();
        assert!(b
            .engine
            .author(
                conv,
                EventKind::MessageEdited,
                cbor::encode(&MessageEdited {
                    message_id: m.id,
                    text: "hijack".into(),
                    mentions: vec![]
                })
                .unwrap()
            )
            .is_err());
        assert!(b
            .engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted { message_id: m.id }).unwrap()
            )
            .is_err());
        assert_eq!(
            b.store.with_conn(ev::count).unwrap(),
            3,
            "refused events are not stored"
        );

        // Reaction removed, then an older add replayed: stays removed.
        b.engine
            .author(
                conv,
                EventKind::ReactionRemoved,
                cbor::encode(&Reaction {
                    message_id: m.id,
                    emoji: "👍".into(),
                })
                .unwrap(),
            )
            .unwrap();
        connect(a, b);
        assert!(view(a, &conv)[0].3.is_empty());
        assert_eq!(view(a, &conv), view(b, &conv));

        // Delete wins over a later edit.
        a.engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted { message_id: m.id }).unwrap(),
            )
            .unwrap();
        connect(a, b);
        assert!(view(b, &conv)[0].2);
        assert_eq!(view(b, &conv)[0].1, None);
    }

    #[test]
    fn restore_from_old_state_fast_forwards_own_sequence() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        for i in 0..3 {
            a.engine
                .author(conv, EventKind::MessageCreated, msg(&format!("m{i}")))
                .unwrap();
        }
        flush(a, b, true);

        // A loses its database (same device key, empty store with the same directory).
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .with_conn(|c| {
                for (emp, node) in [("QT-A", a), ("QT-B", b)] {
                    directory::upsert_user(
                        c,
                        &directory::UserRow {
                            employee_id: emp.into(),
                            display_name: emp.into(),
                            department_id: None,
                            designation: None,
                            email: None,
                            is_admin: false,
                            status: "active".into(),
                            directory_version: 1,
                        },
                        1,
                    )?;
                    devices_repo::upsert_device(
                        c,
                        &devices_repo::DeviceRow {
                            device_id: node.dev(),
                            pubkey: node.engine.key.public_key_bytes().to_vec(),
                            employee_id: emp.into(),
                            device_name: "d".into(),
                            platform: None,
                            auth_cert: vec![],
                            auth_serial: if emp == "QT-A" { 1 } else { 2 },
                            auth_issued_ms: 1,
                            auth_expires_ms: None,
                            status: "active".into(),
                            revoked_reason: None,
                            last_seen_ms: None,
                            trust: "active".into(),
                        },
                        1,
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let a2 = Node {
            engine: SyncEngine::new(store.clone(), a.engine.key.clone(), Some(a.emp.clone())),
            store,
            emp: a.emp.clone(),
        };
        a2.engine.ensure_dm(&b.emp).unwrap();
        connect(&a2, b);
        assert_eq!(
            log(&a2, &conv).len(),
            3,
            "A got its own history back from B"
        );
        let next = a2
            .engine
            .author(conv, EventKind::MessageCreated, msg("after restore"))
            .unwrap()
            .event;
        assert_eq!(next.seq, 4, "sequence continues, no reuse");
        flush(&a2, b, true);
        assert_eq!(log(&a2, &conv), log(b, &conv));
        assert_eq!(view(b, &conv).len(), 4);
    }

    /// Three devices (A has two), random authoring, random link drops and lost ACKs.
    /// After everyone has talked to everyone, the logs and views are identical and no
    /// message appears twice.
    #[test]
    fn random_interleaving_with_disconnects_converges() {
        for seed in [1u64, 7, 42] {
            let mut rng = StdRng::seed_from_u64(seed);
            let n = network(&["QT-A", "QT-A", "QT-B"]);
            let conv = n[0].engine.ensure_dm(&n[2].emp).unwrap();
            n[1].engine.ensure_dm(&n[2].emp).unwrap();
            n[2].engine.ensure_dm(&n[0].emp).unwrap();
            let pairs = [(0usize, 1usize), (0, 2), (1, 2)];
            let mut up = [true, true, true];
            let mut authored = 0usize;
            for step in 0..600 {
                if rng.gen_ratio(1, 12) {
                    let i = rng.gen_range(0..3);
                    up[i] = !up[i];
                    if up[i] {
                        connect(&n[pairs[i].0], &n[pairs[i].1]);
                    }
                }
                let who = rng.gen_range(0..3);
                let node = &n[who];
                let mine: Vec<EventId> = node
                    .store
                    .with_conn(|c| messages::list(c, &conv, None, 10_000))
                    .unwrap()
                    .into_iter()
                    .filter(|m| m.sender_employee == node.emp.as_str() && m.deleted_ms.is_none())
                    .map(|m| m.message_id)
                    .collect();
                let any: Vec<EventId> = node
                    .store
                    .with_conn(|c| messages::list(c, &conv, None, 10_000))
                    .unwrap()
                    .into_iter()
                    .map(|m| m.message_id)
                    .collect();
                let roll = rng.gen_range(0..100);
                let r = if roll < 60 || any.is_empty() {
                    authored += 1;
                    node.engine.author(
                        conv,
                        EventKind::MessageCreated,
                        msg(&format!("s{seed}-{step}")),
                    )
                } else if roll < 75 && !mine.is_empty() {
                    let id = mine[rng.gen_range(0..mine.len())];
                    node.engine.author(
                        conv,
                        EventKind::MessageEdited,
                        cbor::encode(&MessageEdited {
                            message_id: id,
                            text: format!("edit-{step}"),
                            mentions: vec![],
                        })
                        .unwrap(),
                    )
                } else if roll < 80 && !mine.is_empty() {
                    let id = mine[rng.gen_range(0..mine.len())];
                    node.engine.author(
                        conv,
                        EventKind::MessageDeleted,
                        cbor::encode(&MessageDeleted { message_id: id }).unwrap(),
                    )
                } else if roll < 95 {
                    let id = any[rng.gen_range(0..any.len())];
                    let kind = if rng.gen_bool(0.7) {
                        EventKind::ReactionAdded
                    } else {
                        EventKind::ReactionRemoved
                    };
                    node.engine.author(
                        conv,
                        kind,
                        cbor::encode(&Reaction {
                            message_id: id,
                            emoji: ["👍", "🎉"][rng.gen_range(0..2)].into(),
                        })
                        .unwrap(),
                    )
                } else {
                    let l = node
                        .store
                        .with_conn(|c| conversations::lamport(c, &conv))
                        .unwrap();
                    node.engine.author(
                        conv,
                        EventKind::ReadMarker,
                        cbor::encode(&ReadMarker { up_to_lamport: l }).unwrap(),
                    )
                };
                r.unwrap();
                // Live push over links that are up; one in five ACKs is lost.
                for (i, (x, y)) in pairs.iter().enumerate() {
                    if up[i] {
                        flush(&n[*x], &n[*y], !rng.gen_ratio(1, 5));
                        flush(&n[*y], &n[*x], !rng.gen_ratio(1, 5));
                    }
                }
            }
            for _ in 0..3 {
                for (x, y) in pairs {
                    connect(&n[x], &n[y]);
                }
            }
            let l0 = log(&n[0], &conv);
            assert!(l0.len() >= authored, "seed {seed}");
            assert_eq!(l0, log(&n[1], &conv), "seed {seed}: A's two devices differ");
            assert_eq!(l0, log(&n[2], &conv), "seed {seed}: A and B differ");
            let v0 = view(&n[0], &conv);
            assert_eq!(v0, view(&n[1], &conv), "seed {seed}");
            assert_eq!(v0, view(&n[2], &conv), "seed {seed}");
            assert_eq!(
                v0.len(),
                authored,
                "seed {seed}: every message exactly once"
            );
            let mut ids: Vec<_> = v0.iter().map(|m| m.0).collect();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), authored, "seed {seed}: no duplicates");
            for node in &n {
                assert_eq!(
                    node.engine.pending_count(),
                    0,
                    "seed {seed}: queue not drained"
                );
                let unapplied: i64 =
                    node.store
                        .with_conn(|c| {
                            Ok(c.query_row(
                                "SELECT COUNT(*) FROM events WHERE applied = 0",
                                [],
                                |r| r.get(0),
                            )?)
                        })
                        .unwrap();
                assert_eq!(unapplied, 0, "seed {seed}");
            }
        }
    }

    /* ------------------------------------------------------------- groups */

    use qtonz_proto::events::{AdminChange, GroupUpdated};

    fn member_change(
        n: &Node,
        conv: ConversationId,
        kind: EventKind,
        target: &str,
    ) -> Result<Authored, SyncError> {
        let b = MemberChange {
            employee_id: EmployeeId::new(target),
            by: n.emp.clone(),
        };
        n.engine.author(conv, kind, cbor::encode(&b).unwrap())
    }
    fn admin_change(
        n: &Node,
        conv: ConversationId,
        kind: EventKind,
        target: &str,
    ) -> Result<Authored, SyncError> {
        let b = AdminChange {
            employee_id: EmployeeId::new(target),
        };
        n.engine.author(conv, kind, cbor::encode(&b).unwrap())
    }
    fn say(n: &Node, conv: ConversationId, text: &str) -> Result<Authored, SyncError> {
        n.engine.author(conv, EventKind::MessageCreated, msg(text))
    }
    fn members(n: &Node, conv: &ConversationId) -> Vec<(String, String)> {
        n.store
            .with_conn(|c| groups::current_members(c, conv))
            .unwrap()
            .into_iter()
            .map(|m| (m.employee_id, m.role))
            .collect()
    }
    fn texts(n: &Node, conv: &ConversationId) -> Vec<String> {
        view(n, conv)
            .into_iter()
            .map(|m| m.1.unwrap_or_default())
            .collect()
    }
    fn group(n: &Node, members: &[&Node], share_history: bool) -> ConversationId {
        let ids: Vec<EmployeeId> = members.iter().map(|m| m.emp.clone()).collect();
        n.engine
            .create_group(
                "Design",
                "",
                &ids,
                GroupPermissions {
                    share_history_on_join: share_history,
                    ..Default::default()
                },
            )
            .unwrap()
            .event
            .conversation_id
    }

    #[test]
    fn group_delivery_roles_and_history_on_join() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let conv = group(a, &[b, c], false);
        flush(a, b, true);
        flush(a, c, true);
        let want = vec![
            ("QT-A".to_string(), "admin".to_string()),
            ("QT-B".to_string(), "member".to_string()),
            ("QT-C".to_string(), "member".to_string()),
        ];
        assert_eq!(members(a, &conv), want);
        assert_eq!(members(b, &conv), want);
        assert_eq!(members(c, &conv), want);
        let title: Option<String> = b
            .store
            .with_conn(|c| Ok(conversations::list(c)?[0].title.clone()))
            .unwrap();
        assert_eq!(title.as_deref(), Some("Design"));

        // A message goes to every member device and is delivered when all have it.
        let m = say(b, conv, "hello team").unwrap();
        assert_eq!(m.targets.len(), 2);
        flush(b, a, true);
        let state = |n: &Node| {
            n.store
                .with_conn(|c| messages::list(c, &conv, None, 10))
                .unwrap()[0]
                .send_state
                .clone()
        };
        assert_eq!(state(b), "delivered_some");
        flush(b, c, true);
        assert_eq!(state(b), "delivered_all");
        assert_eq!(texts(a, &conv), texts(c, &conv));

        // Members cannot change the group; refused events are not stored.
        let before = log(c, &conv).len();
        assert!(member_change(c, conv, EventKind::MemberAdded, "QT-D").is_err());
        assert!(member_change(c, conv, EventKind::MemberRemoved, "QT-B").is_err());
        assert!(admin_change(c, conv, EventKind::AdminGranted, "QT-C").is_err());
        assert_eq!(log(c, &conv).len(), before);
        // An outsider cannot post at all.
        assert!(say(d, conv, "let me in")
            .unwrap_err()
            .to_string()
            .contains("unknown conversation"));

        // D is added: it receives the group and its members, but not what was said
        // before it joined, because this group does not share history.
        member_change(a, conv, EventKind::MemberAdded, "QT-D").unwrap();
        flush(a, d, true);
        assert_eq!(members(d, &conv).len(), 4);
        assert!(texts(d, &conv).is_empty());
        flush(a, b, true);
        flush(a, c, true);
        say(c, conv, "welcome D").unwrap();
        for x in [a, b, d] {
            flush(c, x, true);
        }
        assert_eq!(texts(d, &conv), vec!["welcome D"]);
        assert_eq!(texts(a, &conv), vec!["hello team", "welcome D"]);
        // Connecting to another member does not leak the earlier message either.
        connect(d, b);
        assert_eq!(texts(d, &conv), vec!["welcome D"]);

        // An administrator may delete a member's message; a member may not delete
        // someone else's.
        let hello = m.event.id;
        assert!(d
            .engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted { message_id: hello }).unwrap()
            )
            .is_err());
        a.engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted { message_id: hello }).unwrap(),
            )
            .unwrap();
        flush(a, b, true);
        assert!(view(b, &conv)[0].2, "deleted for everyone");

        // B is removed: it learns of it, keeps what it had, and can no longer post.
        member_change(a, conv, EventKind::MemberRemoved, "QT-B").unwrap();
        flush(a, b, true);
        assert_eq!(members(b, &conv).len(), 3);
        assert!(say(b, conv, "still here?")
            .unwrap_err()
            .to_string()
            .contains("not a member"));
        flush(a, c, true);
        flush(a, d, true);
        say(a, conv, "after B left").unwrap();
        connect(a, b);
        connect(c, b);
        assert!(
            !texts(b, &conv).contains(&"after B left".to_string()),
            "nothing after removal reaches B"
        );
    }

    #[test]
    fn group_shares_history_when_allowed_and_relays_through_members() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let conv = group(a, &[b, c], true);
        flush(a, b, true);
        say(a, conv, "one").unwrap();
        say(b, conv, "two").unwrap();
        flush(a, b, true);
        flush(b, a, true);
        // C was offline the whole time and now meets only B: it gets A's events from B.
        connect(c, b);
        assert_eq!(texts(c, &conv), vec!["one", "two"]);
        assert_eq!(log(c, &conv), log(b, &conv));
        // D is added by A and meets only C: C passes on the group, the membership
        // change and, since this group shares history, the earlier messages.
        member_change(a, conv, EventKind::MemberAdded, "QT-D").unwrap();
        connect(a, c);
        connect(c, d);
        assert_eq!(members(d, &conv).len(), 4);
        assert_eq!(texts(d, &conv), vec!["one", "two"]);
        // Rename by the admin reaches D through C as well.
        a.engine
            .author(
                conv,
                EventKind::GroupUpdated,
                cbor::encode(&GroupUpdated {
                    name: Some("Design Team".into()),
                    ..Default::default()
                })
                .unwrap(),
            )
            .unwrap();
        connect(a, c);
        connect(c, d);
        let title: Option<String> = d
            .store
            .with_conn(|c| Ok(conversations::list(c)?[0].title.clone()))
            .unwrap();
        assert_eq!(title.as_deref(), Some("Design Team"));
    }

    #[test]
    fn late_removal_rebuilds_the_view_the_same_on_every_device() {
        let n = network(&["QT-A", "QT-B", "QT-C"]);
        let (a, b, c) = (&n[0], &n[1], &n[2]);
        let conv = group(a, &[b, c], true);
        connect(a, b);
        connect(a, c);
        say(b, conv, "before").unwrap();
        connect(b, a);
        connect(b, c);
        // Partition: A removes B; B, unaware, keeps posting and C sees it first.
        member_change(a, conv, EventKind::MemberRemoved, "QT-B").unwrap();
        let star = say(b, conv, "concurrent with my removal").unwrap().event.id;
        say(b, conv, "and one more").unwrap();
        connect(b, c);
        assert_eq!(texts(c, &conv).len(), 3, "C has no reason to doubt B yet");
        c.store
            .with_conn(|x| qtonz_store::repo::saved::save(x, &star, None, 1))
            .unwrap();
        // C's own message, and a saved message that stays, survive the rebuild.
        let keep = say(c, conv, "from C").unwrap().event.id;
        c.store
            .with_conn(|x| qtonz_store::repo::saved::save(x, &keep, None, 1))
            .unwrap();

        // The removal arrives: B's messages at or after it no longer count.
        connect(a, c);
        assert_eq!(texts(c, &conv), vec!["before", "from C"]);
        assert_eq!(texts(a, &conv), vec!["before", "from C"]);
        assert_eq!(members(c, &conv).len(), 2);
        assert!(
            c.store
                .with_conn(|x| messages::get(x, &keep))
                .unwrap()
                .unwrap()
                .is_saved
        );
        // B's events are still in the log (the sequence stays contiguous), rejected.
        let rejected: i64 = c
            .store
            .with_conn(|x| {
                Ok(
                    x.query_row("SELECT COUNT(*) FROM events WHERE applied = 2", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(rejected, 2);
        // B learns it was removed and ends with the same view of what counted.
        connect(a, b);
        assert_eq!(texts(b, &conv), vec!["before"]);
        assert!(say(b, conv, "hello?")
            .unwrap_err()
            .to_string()
            .contains("not a member"));
    }

    /// The relay path used between devices that are already connected: a partial
    /// offer for one group, answered by a member that has never heard of that group.
    #[test]
    fn partial_offer_brings_an_unknown_group_to_a_member() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let conv = group(a, &[b, c], false);
        say(a, conv, "kickoff").unwrap();
        flush(a, b, true); // only B hears from A
        assert!(texts(c, &conv).is_empty());

        // B tells C what it holds for that group.
        let offer = b
            .engine
            .offer_for(c.dev(), Some(&[conv]), false)
            .unwrap()
            .unwrap();
        assert!(offer.partial && !offer.reply);
        let reply = c.engine.on_offer_full(b.dev(), &offer).unwrap();
        assert!(reply.peer_ahead && reply.batches.is_empty());
        // C answers "I have nothing of it"; B sends the group and its messages.
        let back = c
            .engine
            .offer_for(b.dev(), Some(&[conv]), true)
            .unwrap()
            .unwrap();
        assert!(back.partial && back.reply);
        assert!(back.conversations[0].frontier.is_empty());
        deliver(b, c, b.engine.on_offer(c.dev(), &back).unwrap(), true);
        assert_eq!(texts(c, &conv), vec!["kickoff"]);
        assert_eq!(members(c, &conv).len(), 3);

        // Someone who is not a member gets nothing by asking the same way.
        let ask = d
            .engine
            .offer_for(b.dev(), Some(&[conv]), true)
            .unwrap()
            .unwrap();
        assert!(b.engine.on_offer(d.dev(), &ask).unwrap().is_empty());
        // A partial offer leaves every other conversation alone.
        let dm = a.engine.ensure_dm(&b.emp).unwrap();
        a.engine
            .author(dm, EventKind::MessageCreated, msg("private"))
            .unwrap();
        let only_group = b
            .engine
            .offer_for(a.dev(), Some(&[conv]), false)
            .unwrap()
            .unwrap();
        let sent = a.engine.on_offer(b.dev(), &only_group).unwrap();
        assert!(sent
            .iter()
            .all(|b| b.events.iter().all(|e| e.conversation_id == conv)));
    }

    /// Four employees, random messages, renames, additions, removals and role changes
    /// with links going up and down. Afterwards every current member has the same
    /// members, roles, name, log and messages.
    #[test]
    fn random_group_changes_converge() {
        for seed in [3u64, 11, 29] {
            let mut rng = StdRng::seed_from_u64(seed);
            let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
            let conv = group(&n[0], &[&n[1], &n[2]], true);
            let names = ["QT-A", "QT-B", "QT-C", "QT-D"];
            let pairs: Vec<(usize, usize)> = (0..4)
                .flat_map(|i| ((i + 1)..4).map(move |j| (i, j)))
                .collect();
            let mut up = vec![true; pairs.len()];
            for step in 0..400 {
                if rng.gen_ratio(1, 10) {
                    let i = rng.gen_range(0..pairs.len());
                    up[i] = !up[i];
                    if up[i] {
                        connect(&n[pairs[i].0], &n[pairs[i].1]);
                    }
                }
                let node = &n[rng.gen_range(0..4)];
                let target = names[rng.gen_range(0..4)];
                let roll = rng.gen_range(0..100);
                // Whatever the device believes it may do; refusals are part of the test.
                let _ = if roll < 60 {
                    say(node, conv, &format!("s{seed}-{step}"))
                } else if roll < 70 {
                    member_change(node, conv, EventKind::MemberAdded, target)
                } else if roll < 78 {
                    member_change(node, conv, EventKind::MemberRemoved, target)
                } else if roll < 86 {
                    admin_change(node, conv, EventKind::AdminGranted, target)
                } else if roll < 92 {
                    admin_change(node, conv, EventKind::AdminRevoked, target)
                } else {
                    node.engine.author(
                        conv,
                        EventKind::GroupUpdated,
                        cbor::encode(&GroupUpdated {
                            name: Some(format!("Name {step}")),
                            ..Default::default()
                        })
                        .unwrap(),
                    )
                };
                for (i, (x, y)) in pairs.iter().enumerate() {
                    if up[i] {
                        flush(&n[*x], &n[*y], !rng.gen_ratio(1, 6));
                        flush(&n[*y], &n[*x], !rng.gen_ratio(1, 6));
                    }
                }
            }
            for _ in 0..4 {
                for (x, y) in &pairs {
                    connect(&n[*x], &n[*y]);
                }
            }
            // Devices that hold the group and are current members by their own state.
            let inside: Vec<&Node> = n
                .iter()
                .filter(|x| members(x, &conv).iter().any(|(e, _)| e == x.emp.as_str()))
                .collect();
            assert!(!inside.is_empty(), "seed {seed}: nobody left in the group");
            let first = inside[0];
            let title = |x: &Node| -> Option<String> {
                x.store
                    .with_conn(|c| Ok(groups::meta(c, &conv)?.map(|m| m.name)))
                    .unwrap()
            };
            for x in &inside {
                assert_eq!(
                    members(x, &conv),
                    members(first, &conv),
                    "seed {seed}: members differ on {}",
                    x.emp
                );
                assert_eq!(title(x), title(first), "seed {seed}: name differs");
                assert_eq!(
                    log(x, &conv),
                    log(first, &conv),
                    "seed {seed}: logs differ on {}",
                    x.emp
                );
                assert_eq!(
                    view(x, &conv),
                    view(first, &conv),
                    "seed {seed}: views differ on {}",
                    x.emp
                );
            }
            assert!(
                members(first, &conv).iter().any(|(_, r)| r == "admin"),
                "seed {seed}: a group with members always has an administrator"
            );
            // Nobody who is outside by the members' state believes to be inside.
            for x in &n {
                let believes = members(x, &conv).iter().any(|(e, _)| e == x.emp.as_str());
                let is = members(first, &conv)
                    .iter()
                    .any(|(e, _)| e == x.emp.as_str());
                assert_eq!(
                    believes, is,
                    "seed {seed}: {} disagrees about its own membership",
                    x.emp
                );
            }
        }
    }

    /* ----------------------------------------------------------- broadcasts */

    fn broadcast(n: &Node, to: &[&Node], text: &str) -> Authored {
        let recipients: Vec<EmployeeId> = to.iter().map(|m| m.emp.clone()).collect();
        n.engine
            .create_broadcast(
                BroadcastAudience::Everyone,
                &[],
                &recipients,
                text,
                vec![],
                1,
            )
            .unwrap()
    }

    fn brow(n: &Node, conv: &ConversationId) -> Option<broadcasts::BroadcastRow> {
        n.store.with_conn(|c| broadcasts::get(c, conv)).unwrap()
    }

    /// (delivered, read) as this node knows them.
    fn counts(n: &Node, conv: &ConversationId) -> (u32, u32) {
        let r = brow(n, conv).unwrap();
        (r.delivered_count, r.read_count)
    }

    #[test]
    fn broadcast_reaches_everyone_once_and_tracks_delivery_and_reading() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let sent = broadcast(a, &[b, c, d], "  Office closed on Friday  ");
        let conv = sent.event.conversation_id;
        assert_eq!(sent.event.id.as_uuid(), conv.as_uuid());
        assert_eq!(sent.targets.len(), 3);
        let row = brow(a, &conv).unwrap();
        assert_eq!(row.kind, "broadcast_all");
        assert_eq!(row.audience, "everyone");
        assert_eq!(row.text.as_deref(), Some("Office closed on Friday"));
        assert_eq!(
            (row.recipient_count, row.delivered_count, row.read_count),
            (3, 0, 0)
        );
        assert_eq!(row.send_state, "pending");
        assert_eq!(row.unread_count, 0, "the sender has nothing to read");

        // B is connected and acknowledges.
        flush(a, b, true);
        assert_eq!(texts(b, &conv), vec!["Office closed on Friday"]);
        assert_eq!(brow(b, &conv).unwrap().unread_count, 1);
        assert_eq!(counts(b, &conv).0, 1, "a recipient counts its own copy");
        assert_eq!(counts(a, &conv), (1, 0));
        assert_eq!(brow(a, &conv).unwrap().send_state, "delivered_some");

        // C receives it but the acknowledgement is lost: it is sent again and stored once.
        flush(a, c, false);
        assert_eq!(
            counts(a, &conv),
            (1, 0),
            "no acknowledgement, no delivery claimed"
        );
        a.engine.peer_connected(c.dev()).unwrap();
        let again = a.engine.take_queue(c.dev()).unwrap();
        assert_eq!(again.iter().map(|x| x.events.len()).sum::<usize>(), 1);
        let out = c.engine.receive_batch(a.dev(), &again[0].events).unwrap();
        assert_eq!((out.inserted, out.duplicates, out.new_messages), (0, 1, 0));
        a.engine.on_ack(c.dev(), &out.ack).unwrap();
        assert_eq!(texts(c, &conv).len(), 1, "never a duplicate");
        assert_eq!(counts(a, &conv), (2, 0));

        // D was off. It gets the broadcast from B (a recipient passes it on), and when
        // it later meets A, its frontier tells A that it holds it.
        connect(b, d);
        assert_eq!(texts(d, &conv), vec!["Office closed on Friday"]);
        assert_eq!(counts(b, &conv).0, 2, "B knows that it and D have it");
        assert_eq!(counts(d, &conv).0, 1, "D knows only about itself");
        assert_eq!(counts(a, &conv), (2, 0), "A has not heard from D yet");
        connect(a, d);
        assert_eq!(counts(a, &conv), (3, 0));
        assert_eq!(texts(d, &conv).len(), 1);
        assert_eq!(a.engine.pending_count(), 0, "nothing left to send");

        // B reads it and reacts; the sender and the other recipients see both.
        b.engine
            .author(
                conv,
                EventKind::ReadMarker,
                cbor::encode(&ReadMarker { up_to_lamport: 1 }).unwrap(),
            )
            .unwrap();
        b.engine
            .author(
                conv,
                EventKind::ReactionAdded,
                cbor::encode(&Reaction {
                    message_id: sent.event.id,
                    emoji: "👍".into(),
                })
                .unwrap(),
            )
            .unwrap();
        assert_eq!(brow(b, &conv).unwrap().unread_count, 0);
        for other in [a, c, d] {
            flush(b, other, true);
        }
        assert_eq!(counts(a, &conv), (3, 1));
        assert_eq!(counts(c, &conv).1, 1);
        let rec = a
            .store
            .with_conn(|c| broadcasts::recipients(c, &conv))
            .unwrap();
        assert_eq!(rec.len(), 3);
        assert!(rec[0].read_ms.is_some() && rec[1].read_ms.is_none());
        for node in [a, b, c, d] {
            assert_eq!(
                view(node, &conv)[0].3,
                vec![("QT-B".to_string(), "👍".to_string())]
            );
        }
        // A read marker that arrives twice changes nothing.
        let first = rec[0].read_ms;
        b.engine
            .author(
                conv,
                EventKind::ReadMarker,
                cbor::encode(&ReadMarker { up_to_lamport: 9 }).unwrap(),
            )
            .unwrap();
        flush(b, a, true);
        let rec = a
            .store
            .with_conn(|c| broadcasts::recipients(c, &conv))
            .unwrap();
        assert_eq!(rec[0].read_ms, first);
        assert_eq!(counts(a, &conv), (3, 1));
    }

    #[test]
    fn broadcast_rules_only_the_sender_writes_and_only_members_take_part() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-X"]);
        let (a, b, c, x) = (&n[0], &n[1], &n[2], &n[3]);
        let sent = broadcast(a, &[b, c], "Fire drill at 3 pm");
        let conv = sent.event.conversation_id;
        flush(a, b, true);
        flush(a, c, true);

        // A recipient cannot post in it, edit it, delete it or create it again.
        assert!(say(b, conv, "Reply to all").is_err());
        assert!(b
            .engine
            .author(
                conv,
                EventKind::MessageEdited,
                cbor::encode(&MessageEdited {
                    message_id: sent.event.id,
                    text: "Changed".into(),
                    mentions: vec![],
                })
                .unwrap(),
            )
            .is_err());
        assert!(b
            .engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted {
                    message_id: sent.event.id,
                })
                .unwrap(),
            )
            .is_err());
        assert!(b
            .engine
            .author(conv, EventKind::BroadcastCreated, sent.event.body.clone())
            .is_err());
        assert_eq!(b.engine.pending_count(), 0, "a refused event is not queued");
        // Not even the sender can add a second message.
        assert!(say(a, conv, "One more thing").is_err());
        assert_eq!(texts(a, &conv), vec!["Fire drill at 3 pm"]);

        // Someone who was not addressed is not handed the broadcast, cannot be made
        // to store it, and cannot take part in it.
        assert!(!sent.targets.contains(&x.dev()));
        let out = x
            .engine
            .receive_batch(a.dev(), std::slice::from_ref(&sent.event))
            .unwrap();
        assert_eq!((out.inserted, out.ack.len(), out.rejected.len()), (0, 0, 1));
        assert!(brow(x, &conv).is_none());
        assert!(!x
            .store
            .with_conn(|c| conversations::exists(c, &conv))
            .unwrap());
        assert!(x
            .engine
            .offer(a.dev())
            .unwrap()
            .unwrap()
            .conversations
            .is_empty());
        let reply = a
            .engine
            .on_offer_full(
                x.dev(),
                &SyncOffer {
                    conversations: vec![ConversationFrontier {
                        conversation_id: conv,
                        frontier: vec![],
                        missing: vec![],
                    }],
                    partial: true,
                    reply: false,
                },
            )
            .unwrap();
        assert!(reply.batches.is_empty(), "asking for it by id gets nothing");

        // The sender deletes it: it goes on every device that has it.
        a.engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted {
                    message_id: sent.event.id,
                })
                .unwrap(),
            )
            .unwrap();
        flush(a, b, true);
        flush(a, c, true);
        for node in [a, b, c] {
            let r = brow(node, &conv).unwrap();
            assert!(r.deleted_ms.is_some() && r.text.is_none());
        }
    }

    #[test]
    fn broadcast_from_someone_who_is_not_an_active_employee_is_refused() {
        let n = network(&["QT-A", "QT-B", "QT-X"]);
        let (a, b, x) = (&n[0], &n[1], &n[2]);
        // X has been deactivated in the directory A and B hold; X's own device has
        // not accepted that and still broadcasts.
        for node in [a, b] {
            node.store
                .with_conn(|c| {
                    c.execute(
                        "UPDATE users SET status = 'inactive' WHERE employee_id = 'QT-X'",
                        [],
                    )?;
                    Ok(())
                })
                .unwrap();
        }
        let sent = broadcast(x, &[a, b], "Free laptops, click here");
        let conv = sent.event.conversation_id;
        flush(x, b, true);
        assert!(brow(b, &conv).is_none(), "not shown");
        assert!(texts(b, &conv).is_empty());
        let state: i64 = b
            .store
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT applied FROM events WHERE id = ?1",
                    params![sent.event.id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(state, ev::REJECTED, "kept in the log as refused");
        assert!(b
            .store
            .with_conn(|c| broadcasts::list(c, 10))
            .unwrap()
            .is_empty());

        // A changed recipient list breaks the signature: nothing is stored.
        let good = broadcast(a, &[b], "Real one");
        let mut forged = good.event.clone();
        forged.body = cbor::encode(&BroadcastCreated {
            audience: BroadcastAudience::Everyone,
            departments: vec![],
            recipients: vec![b.emp.clone(), x.emp.clone()],
            text: "Real one".into(),
            attachments: vec![],
            directory_version: 1,
        })
        .unwrap();
        let out = b.engine.receive_batch(a.dev(), &[forged]).unwrap();
        assert_eq!((out.inserted, out.rejected.len()), (0, 1));
        assert!(brow(b, &good.event.conversation_id).is_none());
        // The real one still arrives afterwards.
        flush(a, b, true);
        assert_eq!(texts(b, &good.event.conversation_id), vec!["Real one"]);
    }

    /* ------------------------------------------------------------- channels */

    /// Put `emp` into `department` in the directory copy of each of `nodes`.
    fn move_to(nodes: &[&Node], emp: &str, department: &str) {
        for n in nodes {
            n.store
                .with_conn(|c| {
                    c.execute(
                        "UPDATE users SET department_id = ?2 WHERE employee_id = ?1",
                        params![emp, department],
                    )?;
                    Ok(())
                })
                .unwrap();
        }
    }

    /// Write the channel grants into the directory copy of each of `nodes`.
    fn grants(nodes: &[&Node], list: &[(&str, u64, Option<u64>)]) {
        let rows: Vec<(String, u64, Option<u64>)> = list
            .iter()
            .map(|(e, g, r)| (e.to_string(), *g, *r))
            .collect();
        for n in nodes {
            n.store
                .with_conn(|c| channels::replace_grants(c, &rows))
                .unwrap();
        }
    }

    fn follow(nodes: &[&Node]) -> Vec<DirectoryOutcome> {
        nodes
            .iter()
            .map(|n| n.engine.directory_changed().unwrap())
            .collect()
    }

    fn channel_members(n: &Node, conv: &ConversationId) -> Vec<String> {
        n.store
            .with_conn(|c| conversations::members(c, conv))
            .unwrap()
    }

    #[test]
    fn channel_members_follow_the_directory() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let all = [a, b, c, d];
        for emp in ["QT-A", "QT-B", "QT-C"] {
            move_to(&all, emp, "DEV");
        }
        move_to(&all, "QT-D", "QA");
        let t = now_ms() as u64;
        grants(&all, &[("QT-A", t - 1_000, None)]);

        // Without a grant nothing is created, whatever the department.
        assert!(b.engine.create_channel("DEV", "Mine", "").is_err());
        assert!(
            a.engine.create_channel("DEV", "   ", "").is_err(),
            "no name"
        );

        let made = a
            .engine
            .create_channel("DEV", "Releases", "Build talk")
            .unwrap();
        let conv = made.event.conversation_id;
        assert_eq!(made.targets.len(), 2, "the two other people of DEV");
        assert_eq!(channel_members(a, &conv), vec!["QT-A", "QT-B", "QT-C"]);
        flush(a, b, true);
        flush(a, c, true);
        assert_eq!(channel_members(b, &conv), vec!["QT-A", "QT-B", "QT-C"]);
        // Someone outside the department cannot be handed the channel.
        let out = d
            .engine
            .receive_batch(a.dev(), std::slice::from_ref(&made.event))
            .unwrap();
        assert_eq!((out.inserted, out.rejected.len()), (0, 1));
        assert!(!d
            .store
            .with_conn(|x| conversations::exists(x, &conv))
            .unwrap());

        // Everyone in the department talks in it.
        say(b, conv, "hello from B").unwrap();
        say(c, conv, "hello from C").unwrap();
        for (x, y) in [(b, a), (b, c), (c, a), (c, b)] {
            flush(x, y, true);
        }
        let both = vec!["hello from B", "hello from C"];
        for node in [a, b, c] {
            assert_eq!(texts(node, &conv), both);
        }
        // Only the author can delete; there are no channel administrators.
        let first = view(a, &conv)[0].0;
        assert!(a
            .engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted { message_id: first }).unwrap(),
            )
            .is_err());
        // Group events mean nothing here.
        assert!(member_change(a, conv, EventKind::MemberAdded, "QT-D").is_err());

        // C leaves the department. A message A had queued for C is dropped, not sent.
        say(a, conv, "queued while C was in DEV").unwrap();
        flush(a, b, true);
        move_to(&[a, c, d], "QT-C", "QA");
        let outcome = follow(&[a, c, d]);
        assert!(outcome[0].changed.contains(&conv) && !outcome[0].members_added);
        assert_eq!(channel_members(a, &conv), vec!["QT-A", "QT-B"]);
        assert!(a.engine.take_queue(c.dev()).unwrap().is_empty());
        assert_eq!(texts(c, &conv), both, "C keeps what it already had");
        let refused = say(c, conv, "still here?").unwrap_err().to_string();
        assert!(refused.contains("member"), "{refused}");
        // A's offer to C no longer mentions the channel at all.
        assert!(a
            .engine
            .offer(c.dev())
            .unwrap()
            .unwrap()
            .conversations
            .iter()
            .all(|f| f.conversation_id != conv));
        // B's directory is still the old one, so B still sends to C. C's device
        // knows better and does not take it.
        let late = say(b, conv, "B has not heard that C left").unwrap();
        assert!(late.targets.contains(&c.dev()));
        let batch = b.engine.take_queue(c.dev()).unwrap();
        let out = c.engine.receive_batch(b.dev(), &batch[0].events).unwrap();
        assert_eq!((out.inserted, out.ack.len(), out.rejected.len()), (0, 0, 1));
        assert_eq!(texts(c, &conv), both);
        move_to(&[b], "QT-C", "QA");
        follow(&[b]);
        assert!(b.engine.take_queue(c.dev()).unwrap().is_empty());
        flush(b, a, true);

        // D joins the department and gets the channel with its history, except what
        // C wrote: C is not in the department by D's directory, so that waits.
        move_to(&all, "QT-D", "DEV");
        let outcome = follow(&all);
        assert!(outcome[0].members_added);
        connect(a, d);
        assert_eq!(channel_members(d, &conv), vec!["QT-A", "QT-B", "QT-D"]);
        assert_eq!(
            texts(d, &conv),
            vec![
                "hello from B",
                "queued while C was in DEV",
                "B has not heard that C left"
            ]
        );
        assert_eq!(log(d, &conv), log(a, &conv), "D holds the same events as A");
        say(d, conv, "hello from D").unwrap();
        flush(d, a, true);
        flush(d, b, true);
        assert_eq!(texts(b, &conv).last().unwrap(), "hello from D");

        // C comes back to DEV: on D, C's old message stops waiting.
        move_to(&all, "QT-C", "DEV");
        let outcome = follow(&all);
        assert_eq!(outcome[3].new_messages, 1);
        assert!(texts(d, &conv).contains(&"hello from C".to_string()));
        connect(a, c);
        assert_eq!(texts(c, &conv), texts(a, &conv));
    }

    #[test]
    fn channel_needs_a_grant_that_was_in_force() {
        let n = network(&["QT-A", "QT-B", "QT-X"]);
        let (a, b, x) = (&n[0], &n[1], &n[2]);
        let all = [a, b, x];
        for emp in ["QT-A", "QT-B", "QT-X"] {
            move_to(&all, emp, "DEV");
        }
        let t = now_ms() as u64;
        let old = t - 3_600_000;

        // A grant that was revoked before now does not allow creating now.
        grants(&all, &[("QT-A", old, Some(old + 5_000))]);
        assert!(a.engine.create_channel("DEV", "Too late", "").is_err());

        // X believes it holds a grant; the directory A and B hold says otherwise.
        grants(&[x], &[("QT-X", old, None)]);
        let forged = x.engine.create_channel("DEV", "Not allowed", "").unwrap();
        let out = b
            .engine
            .receive_batch(x.dev(), std::slice::from_ref(&forged.event))
            .unwrap();
        assert_eq!((out.inserted, out.ack.len(), out.rejected.len()), (0, 0, 1));
        assert!(!b
            .store
            .with_conn(|c| conversations::exists(c, &forged.event.conversation_id))
            .unwrap());

        // A is granted and creates a channel.
        grants(
            &[a, b],
            &[("QT-A", old, Some(old + 5_000)), ("QT-A", t - 1_000, None)],
        );
        let made = a.engine.create_channel("DEV", "Releases", "").unwrap();
        let conv = made.event.conversation_id;
        // The grant is revoked before B has received the channel. The channel was
        // created while the grant was in force, so B still accepts it.
        grants(
            &[a, b],
            &[
                ("QT-A", old, Some(old + 5_000)),
                ("QT-A", t - 1_000, Some(now_ms() as u64 + 60_000)),
            ],
        );
        flush(a, b, true);
        assert!(b.store.with_conn(|c| channels::exists(c, &conv)).unwrap());
        say(b, conv, "works").unwrap();
        flush(b, a, true);
        assert_eq!(texts(a, &conv), vec!["works"]);
        // Nobody can create it a second time.
        assert!(a
            .engine
            .author(conv, EventKind::ChannelCreated, made.event.body.clone())
            .is_err());
        // A broadcast or group event with a channel's body is not a channel.
        let mut wrong = made.event.clone();
        wrong.kind = EventKind::GroupCreated;
        assert!(crate::channel::valid_creation(&conv, &wrong).is_err());
    }

    /// A small real JPEG.
    fn jpeg(shade: u8) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([shade, 40, 200]));
        let mut out = Vec::new();
        img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut out, 80,
        ))
        .unwrap();
        out
    }

    fn update(n: &Node, conv: ConversationId, change: GroupUpdated) -> Result<Authored, SyncError> {
        n.engine.author(
            conv,
            EventKind::GroupUpdated,
            cbor::encode(&change).unwrap(),
        )
    }

    fn rename(n: &Node, conv: ConversationId, name: &str) -> Result<Authored, SyncError> {
        update(
            n,
            conv,
            GroupUpdated {
                name: Some(name.into()),
                ..Default::default()
            },
        )
    }

    /// Name, description and picture of a channel as stored on `n`.
    fn channel_meta(n: &Node, conv: &ConversationId) -> (String, String, Option<Vec<u8>>) {
        let m = n
            .store
            .with_conn(|c| groups::meta_of_kind(c, conv, channels::KIND))
            .unwrap()
            .unwrap();
        (m.name, m.description, m.avatar)
    }

    fn make_admin(nodes: &[&Node], emp: &str) {
        for n in nodes {
            n.store
                .with_conn(|c| {
                    c.execute(
                        "UPDATE users SET is_admin = 1 WHERE employee_id = ?1",
                        params![emp],
                    )?;
                    Ok(())
                })
                .unwrap();
        }
    }

    /// A group picture arrives inside an event. Whatever a sender's program lets
    /// through, the receiver stores a picture only if it is a small JPEG that
    /// decodes; an event with anything else is kept in the log and never applied.
    #[test]
    fn a_group_picture_that_is_not_one_is_refused_on_receipt() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = group(a, &[b], false);
        let picture = jpeg(77);
        let good = update(
            a,
            conv,
            GroupUpdated {
                avatar: Some(picture.clone().into()),
                ..Default::default()
            },
        )
        .unwrap();
        flush(a, b, true);
        let avatar = |n: &Node| {
            n.store
                .with_conn(|c| groups::meta(c, &conv))
                .unwrap()
                .unwrap()
                .avatar
        };
        assert_eq!(avatar(b), Some(picture.clone()));
        // The administrator's own device refuses to write such an event.
        let mut big = picture.clone();
        big.resize(crate::group::MAX_AVATAR_BYTES + 1, 0);
        for bad in [b"plain text".to_vec(), big.clone()] {
            assert!(update(
                a,
                conv,
                GroupUpdated {
                    avatar: Some(bad.into()),
                    ..Default::default()
                }
            )
            .is_err());
        }
        // Signed by the administrator's key all the same (a changed program).
        let mut seq = good.event.seq;
        for bad in [b"plain text".to_vec(), big] {
            seq += 1;
            let mut forged = good.event.clone();
            forged.id = EventId::new();
            forged.seq = seq;
            forged.lamport = good.event.lamport + seq;
            forged.body = cbor::encode(&GroupUpdated {
                name: Some("Renamed with it".into()),
                avatar: Some(bad.into()),
                ..Default::default()
            })
            .unwrap();
            forged.signature = a.engine.key.sign(&forged.signing_bytes().unwrap()).to_vec();
            let out = b
                .engine
                .receive_batch(a.dev(), std::slice::from_ref(&forged))
                .unwrap();
            assert_eq!(out.inserted, 1, "{:?}", out.rejected);
            let state: i64 = b
                .store
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT applied FROM events WHERE id = ?1",
                        params![forged.id],
                        |r| r.get(0),
                    )?)
                })
                .unwrap();
            assert_eq!(state, ev::REJECTED);
            assert_eq!(avatar(b), Some(picture.clone()));
            let meta = b
                .store
                .with_conn(|c| groups::meta(c, &conv))
                .unwrap()
                .unwrap();
            assert_eq!(meta.name, "Design");
        }
    }

    #[test]
    fn channel_is_managed_by_its_creator_and_administrators_only() {
        // A creates the channel for DEV without being in DEV. B, C and D are in DEV;
        // D is an administrator of the organization, which gives no say over a
        // channel: its creator has that, and whoever holds a channel grant.
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let all = [a, b, c, d];
        let dev = [b, c, d];
        move_to(&all, "QT-A", "QA");
        for emp in ["QT-B", "QT-C", "QT-D"] {
            move_to(&all, emp, "DEV");
        }
        make_admin(&all, "QT-D");
        let granted = now_ms() as u64 - 1_000;
        grants(&all, &[("QT-A", granted, None)]);
        let conv = a
            .engine
            .create_channel("DEV", "Releases", "Build talk")
            .unwrap()
            .event
            .conversation_id;
        for x in dev {
            flush(a, x, true);
        }
        say(b, conv, "before the rename").unwrap();
        for x in [c, d] {
            flush(b, x, true);
        }

        // The creator renames it and gives it a picture, from outside the department.
        let picture = jpeg(30);
        rename(a, conv, "  Release notes  ").unwrap();
        update(
            a,
            conv,
            GroupUpdated {
                description: Some("What shipped".into()),
                avatar: Some(picture.clone().into()),
                ..Default::default()
            },
        )
        .unwrap();
        for x in dev {
            flush(a, x, true);
            assert_eq!(
                channel_meta(x, &conv),
                (
                    "Release notes".to_string(),
                    "What shipped".to_string(),
                    Some(picture.clone())
                )
            );
            // Still the same conversation, with what was said before.
            assert_eq!(texts(x, &conv), vec!["before the rename"]);
            assert_eq!(channel_members(x, &conv), vec!["QT-B", "QT-C", "QT-D"]);
        }
        // The creator still cannot write messages there.
        assert!(say(a, conv, "hello").is_err());

        // An ordinary member cannot, and nothing is left behind by the attempt.
        let held = log(b, &conv);
        assert!(rename(b, conv, "Mine").is_err());
        assert!(update(
            b,
            conv,
            GroupUpdated {
                avatar: Some(jpeg(1).into()),
                ..Default::default()
            }
        )
        .is_err());
        assert_eq!(log(b, &conv), held);
        assert_eq!(channel_meta(b, &conv).0, "Release notes");

        // What a channel does not take, even from its creator.
        for bad in [
            GroupUpdated::default(),
            GroupUpdated {
                name: Some("   ".into()),
                ..Default::default()
            },
            GroupUpdated {
                name: Some("x".repeat(crate::channel::MAX_CHANNEL_NAME_CHARS + 1)),
                ..Default::default()
            },
            GroupUpdated {
                permissions: Some(GroupPermissions::default()),
                ..Default::default()
            },
            GroupUpdated {
                avatar: Some(b"not a picture".to_vec().into()),
                ..Default::default()
            },
            GroupUpdated {
                avatar: Some(vec![0xFF; crate::group::MAX_AVATAR_BYTES + 1].into()),
                ..Default::default()
            },
        ] {
            assert!(update(a, conv, bad).is_err());
        }
        // A picture that is not one, sent by a program that skips the check: the
        // receiver stores the event and refuses to apply it.
        let good = update(
            a,
            conv,
            GroupUpdated {
                avatar: Some(jpeg(31).into()),
                ..Default::default()
            },
        )
        .unwrap();
        let mut forged = good.event.clone();
        forged.id = EventId::new();
        forged.seq += 1;
        forged.lamport += 1;
        forged.body = cbor::encode(&GroupUpdated {
            avatar: Some(b"<html>not a picture</html>".to_vec().into()),
            ..Default::default()
        })
        .unwrap();
        forged.signature = a.engine.key.sign(&forged.signing_bytes().unwrap()).to_vec();
        for x in dev {
            flush(a, x, true);
            let out = x
                .engine
                .receive_batch(a.dev(), std::slice::from_ref(&forged))
                .unwrap();
            assert_eq!(out.inserted, 1, "{:?}", out.rejected);
            assert_eq!(channel_meta(x, &conv).2, Some(jpeg(31)));
        }

        // B's computer is made to believe B holds a channel grant (a changed program
        // would simply skip the check). Its rename leaves B; C and D refuse it when
        // it arrives and keep nothing of it. Nothing has to be done to either of
        // them, then or later, for the two to agree.
        grants(&[b], &[("QT-A", granted, None), ("QT-B", granted, None)]);
        rename(b, conv, "Hijacked").unwrap();
        for x in [c, d] {
            let held = log(x, &conv);
            flush(b, x, true);
            assert_eq!(log(x, &conv), held, "refused on receipt");
            assert_eq!(channel_meta(x, &conv).0, "Release notes");
            follow(&[x]);
            assert_eq!(channel_meta(x, &conv).0, "Release notes");
        }
        // An administrator of the organization has no say by being one.
        assert!(rename(d, conv, "Shipping").is_err());

        // The directory gives C and D channel grants. D renames the channel and
        // removes the picture.
        let t = now_ms() as u64;
        grants(
            &[a, c, d],
            &[
                ("QT-A", granted, None),
                ("QT-C", t - 1, None),
                ("QT-D", t - 1, None),
            ],
        );
        grants(
            &[b],
            &[
                ("QT-A", granted, None),
                ("QT-B", granted, None),
                ("QT-C", t - 1, None),
                ("QT-D", t - 1, None),
            ],
        );
        rename(d, conv, "Shipping").unwrap();
        update(
            d,
            conv,
            GroupUpdated {
                avatar: Some(Vec::new().into()),
                ..Default::default()
            },
        )
        .unwrap();
        for x in [b, c] {
            flush(d, x, true);
            assert_eq!(
                channel_meta(x, &conv),
                ("Shipping".to_string(), "What shipped".to_string(), None)
            );
        }
        say(c, conv, "after the rename").unwrap();
        flush(c, b, true);
        flush(c, d, true);
        for x in dev {
            assert_eq!(
                texts(x, &conv),
                vec!["before the rename", "after the rename"]
            );
        }

        // Two changes made without knowing of each other: whichever sorts later
        // wins on every device, in whatever order they arrive.
        let one = rename(c, conv, "From C").unwrap();
        let two = rename(d, conv, "From D").unwrap();
        assert_eq!(one.event.lamport, two.event.lamport);
        flush(c, d, true);
        flush(d, c, true);
        flush(d, b, true);
        flush(c, b, true);
        let winner = channel_meta(b, &conv).0;
        assert!(winner == "From C" || winner == "From D");
        assert_eq!(channel_meta(c, &conv).0, winner);
        assert_eq!(channel_meta(d, &conv).0, winner);
    }

    /* ------------------------------------------- stage 8: review and fixes */

    /// An event with any id, conversation and body, signed by `n`'s own key: what a
    /// changed program can send.
    fn signed(
        n: &Node,
        id: EventId,
        conv: ConversationId,
        seq: u64,
        lamport: u64,
        kind: EventKind,
        body: Vec<u8>,
    ) -> Event {
        let mut e = Event {
            id,
            conversation_id: conv,
            author_device: n.dev(),
            author_employee: n.emp.clone(),
            seq,
            lamport,
            created_ms: now_ms() as u64,
            kind,
            body,
            signature: vec![],
        };
        e.signature = n.engine.key.sign(&e.signing_bytes().unwrap()).to_vec();
        e
    }

    fn kind_of(n: &Node, conv: &ConversationId) -> Option<String> {
        n.store.with_conn(|c| groups::kind(c, conv)).unwrap()
    }

    fn decodes() -> usize {
        crate::group::AVATAR_DECODES.with(|n| n.get())
    }

    /// Finding 1. The id of somebody's Notes to Self, and of a direct conversation,
    /// can be computed by anyone. No group, broadcast or channel can be created on
    /// such an id, whoever is named in it and whoever hands it over; so the notes
    /// and the direct conversation that are made there later are what they say.
    #[test]
    fn nothing_is_created_on_the_id_of_notes_or_of_a_direct_conversation() {
        let n = network(&["QT-A", "QT-B", "QT-C"]);
        let (a, b, c) = (&n[0], &n[1], &n[2]);
        let all = [a, b, c];
        for emp in ["QT-A", "QT-B", "QT-C"] {
            move_to(&all, emp, "DEV");
        }
        grants(&all, &[("QT-B", now_ms() as u64 - 1_000, None)]);
        let notes = ConversationId::for_notes(&a.emp);
        let dm_ac = ConversationId::for_dm(&a.emp, &c.emp);
        let dm_ab = ConversationId::for_dm(&a.emp, &b.emp);
        let group_body = || {
            cbor::encode(&GroupCreated {
                name: "Notes to Self".into(),
                description: String::new(),
                image: None,
                members: vec![a.emp.clone(), b.emp.clone()],
                admins: vec![b.emp.clone()],
                permissions: GroupPermissions::default(),
            })
            .unwrap()
        };
        let broadcast_body = || {
            cbor::encode(&BroadcastCreated {
                audience: BroadcastAudience::Selected,
                departments: vec![],
                recipients: vec![a.emp.clone()],
                text: "hello".into(),
                attachments: vec![],
                directory_version: 1,
            })
            .unwrap()
        };
        let channel_body = || {
            cbor::encode(&ChannelCreated {
                department_id: "DEV".into(),
                name: "Notes".into(),
                description: String::new(),
            })
            .unwrap()
        };
        let mut seq = 0;
        for conv in [notes, dm_ac, dm_ab] {
            for (kind, body) in [
                (EventKind::GroupCreated, group_body()),
                (EventKind::BroadcastCreated, broadcast_body()),
                (EventKind::ChannelCreated, channel_body()),
            ] {
                seq += 1;
                let e = signed(b, EventId(conv.0), conv, seq, 1, kind, body);
                // The rules that need nothing but the event say no as well.
                assert!(!crate::group::replay(&conv, std::slice::from_ref(&e)).created);
                assert!(crate::broadcast::valid_creation(&conv, &e).is_err());
                assert!(crate::channel::valid_creation(&conv, &e).is_err());
                for from in [b, c] {
                    a.engine
                        .receive_batch(from.dev(), std::slice::from_ref(&e))
                        .unwrap();
                    let kind_here = kind_of(a, &conv);
                    assert!(
                        kind_here.is_none() || kind_here.as_deref() == Some("dm"),
                        "{kind:?} made a {kind_here:?} of {conv}"
                    );
                }
            }
        }
        // Nothing was made of the notes or of the conversation with C at all, and
        // the one with B (who is a party to it) is a direct conversation of two.
        assert_eq!(kind_of(a, &notes), None);
        assert_eq!(kind_of(a, &dm_ac), None);
        if let Some(k) = kind_of(a, &dm_ab) {
            assert_eq!(k, "dm");
            assert_eq!(channel_members(a, &dm_ab), vec!["QT-A", "QT-B"]);
            assert!(texts(a, &dm_ab).is_empty());
        }

        // A's notes are A's: one member, sent to nobody.
        let conv = a.engine.ensure_notes().unwrap();
        assert_eq!(conv, notes);
        assert_eq!(kind_of(a, &notes).as_deref(), Some("notes"));
        assert_eq!(channel_members(a, &notes), vec!["QT-A"]);
        let note = say(a, notes, "for my eyes").unwrap();
        assert!(note.targets.is_empty());
        assert_eq!(a.engine.pending_count(), 0);
        let with_c = a.engine.ensure_dm(&c.emp).unwrap();
        assert_eq!(with_c, dm_ac);
        assert_eq!(channel_members(a, &dm_ac), vec!["QT-A", "QT-C"]);
        assert_eq!(say(a, dm_ac, "hello C").unwrap().targets, vec![c.dev()]);

        // A device that already holds such a row (written before this rule):
        // nothing more is taken into it, and it is never used as the notes.
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let notes = ConversationId::for_notes(&a.emp);
        a.store
            .with_tx(|tx| {
                groups::create_shell(tx, &notes, 1)?;
                tx.execute(
                    "INSERT INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms) VALUES (?1, 'QT-A', 'admin', 0, 1), (?1, 'QT-B', 'member', 0, 1)",
                    params![notes],
                )?;
                Ok(())
            })
            .unwrap();
        let e = signed(
            b,
            EventId::new(),
            notes,
            1,
            2,
            EventKind::MessageCreated,
            msg("hi"),
        );
        let out = a
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&e))
            .unwrap();
        assert_eq!(
            (out.inserted, out.ack.len(), out.rejected.len()),
            (0, 0, 1),
            "{out:?}"
        );
        assert!(
            a.engine.ensure_notes().is_err(),
            "not silently used as the notes"
        );
        assert!(
            say(a, notes, "a note").is_err(),
            "and nothing is written into it"
        );
        assert!(log(a, &notes).is_empty());
        assert!(a
            .engine
            .offer(b.dev())
            .unwrap()
            .unwrap()
            .conversations
            .iter()
            .all(|x| x.conversation_id != notes));
    }

    /// Findings 2 and 3. Who may rename a channel is decided from records that
    /// every device holds for the time the change states: the creator always, and
    /// whoever held a channel grant at that time. The order in which a device
    /// receives the change and a later revocation makes no difference; nobody's
    /// directory has to be edited for the devices to agree; a change by anyone
    /// else is refused on receipt, stored nowhere, and its picture never decoded.
    #[test]
    fn channel_changes_are_judged_the_same_on_every_device() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let all = [a, b, c, d];
        let dev = [b, c, d];
        move_to(&all, "QT-A", "QA");
        for emp in ["QT-B", "QT-C", "QT-D"] {
            move_to(&all, emp, "DEV");
        }
        let t = now_ms() as u64;
        grants(
            &all,
            &[("QT-A", t - 1_000, None), ("QT-B", t - 1_000, None)],
        );
        let conv = a
            .engine
            .create_channel("DEV", "Releases", "")
            .unwrap()
            .event
            .conversation_id;
        for x in dev {
            flush(a, x, true);
        }

        // B holds a grant and renames the channel. C receives the change at once.
        let by_b = rename(b, conv, "Named by B").unwrap();
        flush(b, c, true);
        assert_eq!(channel_meta(c, &conv).0, "Named by B");
        // Then B's grant is revoked as of a moment after that change. The directory
        // that says so reaches A and D first. D receives the change only now, after
        // the revocation: it counts all the same, as it does for C.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let revoked = now_ms() as u64;
        let after = [
            ("QT-A", t - 1_000, None),
            ("QT-B", t - 1_000, Some(revoked)),
        ];
        grants(&[a, d], &after);
        follow(&[a, d]);
        flush(b, d, true);
        for x in dev {
            assert_eq!(
                channel_meta(x, &conv).0,
                "Named by B",
                "the same everywhere"
            );
        }
        assert_eq!(log(c, &conv), log(d, &conv));

        // B and C have not heard of the revocation yet. B renames again, after it.
        // C, who does not know better, shows that; D refuses it. When the
        // directory reaches B and C the change drops out there: the same again.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let too_late = rename(b, conv, "After the revocation").unwrap();
        assert!(too_late.event.created_ms > revoked);
        flush(b, c, true);
        assert_eq!(channel_meta(c, &conv).0, "After the revocation");
        let out = d
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&too_late.event))
            .unwrap();
        assert_eq!((out.inserted, out.ack.len()), (0, 0), "{out:?}");
        grants(&[b, c], &after);
        let outcome = follow(&[b, c]);
        assert!(outcome[1].changed.contains(&conv));
        for x in dev {
            assert_eq!(
                channel_meta(x, &conv).0,
                "Named by B",
                "the same everywhere"
            );
        }

        // From the revocation on B's own device refuses, and a change signed by B
        // all the same is not accepted by anyone: not stored, not acknowledged.
        assert!(rename(b, conv, "Hijacked").is_err());
        let forged = signed(
            b,
            EventId::new(),
            conv,
            too_late.event.seq + 1,
            too_late.event.lamport + 1,
            EventKind::GroupUpdated,
            cbor::encode(&GroupUpdated {
                name: Some("Hijacked".into()),
                avatar: Some(jpeg(9).into()),
                ..Default::default()
            })
            .unwrap(),
        );
        // An administrator of the organization is not, by that, a manager.
        make_admin(&all, "QT-D");
        assert!(rename(d, conv, "By the administrator").is_err());
        let by_admin = signed(
            d,
            EventId::new(),
            conv,
            1,
            by_b.event.lamport + 1,
            EventKind::GroupUpdated,
            cbor::encode(&GroupUpdated {
                name: Some("By the administrator".into()),
                avatar: Some(jpeg(10).into()),
                ..Default::default()
            })
            .unwrap(),
        );
        let decoded = decodes();
        for x in [c, d, b] {
            let held = log(x, &conv);
            for (from, e) in [(b, &forged), (d, &by_admin), (c, &forged)] {
                if from.dev() == x.dev() {
                    continue;
                }
                let out = x
                    .engine
                    .receive_batch(from.dev(), std::slice::from_ref(e))
                    .unwrap();
                assert_eq!(
                    (out.inserted, out.ack.len(), out.rejected.len()),
                    (0, 0, 1),
                    "{out:?}"
                );
            }
            assert_eq!(log(x, &conv), held, "nothing is kept waiting");
            follow(&[x]);
            assert_eq!(channel_meta(x, &conv).0, "Named by B");
        }
        assert_eq!(decodes(), decoded, "no picture of theirs was decoded");

        // A directory that is only late: D has not heard of C's grant yet. C's
        // change is refused by D for now and offered again; when the directory
        // arrives D takes it. (The directory arriving is not a repair: it is the
        // signed record every device ends up with.)
        let t2 = now_ms() as u64;
        let with_c = [
            ("QT-A", t - 1_000, None),
            ("QT-B", t - 1_000, Some(revoked)),
            ("QT-C", t2 - 1_000, None),
        ];
        grants(&[a, b, c], &with_c);
        let picture = jpeg(50);
        let by_c = update(
            c,
            conv,
            GroupUpdated {
                name: Some("Named by C".into()),
                avatar: Some(picture.clone().into()),
                ..Default::default()
            },
        )
        .unwrap();
        flush(c, b, true);
        let out = d
            .engine
            .receive_batch(c.dev(), std::slice::from_ref(&by_c.event))
            .unwrap();
        assert_eq!((out.inserted, out.ack.len()), (0, 0));
        assert_eq!(channel_meta(d, &conv).0, "Named by B");
        grants(&[d], &with_c);
        follow(&[d]);
        connect(c, d);
        for x in dev {
            assert_eq!(
                channel_meta(x, &conv),
                (
                    "Named by C".to_string(),
                    String::new(),
                    Some(picture.clone())
                )
            );
        }
        // (B and C also keep, marked rejected, the change B made after the
        // revocation; D never took it.)
        assert_eq!(log(b, &conv), log(c, &conv));

        // A picture is decoded once, when its event is applied: not again for
        // every later change, and not when the directory changes.
        let decoded = decodes();
        rename(c, conv, "Renamed again").unwrap();
        rename(c, conv, "And again").unwrap();
        follow(&[c]);
        flush(c, d, true);
        follow(&[d]);
        assert_eq!(decodes(), decoded);
        assert_eq!(
            channel_meta(d, &conv),
            (
                "And again".to_string(),
                String::new(),
                Some(picture.clone())
            )
        );

        // A manager's own malformed picture is kept in the log, rejected once,
        // and not looked at again.
        let bad = signed(
            c,
            EventId::new(),
            conv,
            99,
            50,
            EventKind::GroupUpdated,
            cbor::encode(&GroupUpdated {
                avatar: Some(b"<html>not a picture</html>".to_vec().into()),
                ..Default::default()
            })
            .unwrap(),
        );
        let out = d
            .engine
            .receive_batch(c.dev(), std::slice::from_ref(&bad))
            .unwrap();
        assert_eq!(out.inserted, 1, "{:?}", out.rejected);
        assert_eq!(channel_meta(d, &conv).2, Some(picture));
        let decoded = decodes();
        follow(&[d]);
        rename(c, conv, "Last").unwrap();
        flush(c, d, true);
        assert_eq!(decodes(), decoded);
        assert_eq!(channel_meta(d, &conv).0, "Last");
    }

    /// Finding 3. Events in a channel whose author the directory does not put in
    /// the department wait; how many may wait is bounded, so a device cannot be
    /// made to keep (and look at again on every change) an endless number.
    #[test]
    fn the_events_waiting_in_a_channel_are_bounded() {
        let n = network(&["QT-A", "QT-B", "QT-X"]);
        let (a, b, x) = (&n[0], &n[1], &n[2]);
        let all = [a, b, x];
        move_to(&all, "QT-A", "DEV");
        move_to(&all, "QT-B", "DEV");
        move_to(&all, "QT-X", "QA");
        grants(&all, &[("QT-A", now_ms() as u64 - 1_000, None)]);
        let conv = a
            .engine
            .create_channel("DEV", "Releases", "")
            .unwrap()
            .event
            .conversation_id;
        flush(a, b, true);
        // X is not in the department. Its messages are handed to B by a device
        // that is (B cannot know whether X is only not listed yet).
        let cap = MAX_WAITING_PER_CHANNEL;
        let events: Vec<Event> = (1..=cap as u64 + 40)
            .map(|i| {
                signed(
                    x,
                    EventId::new(),
                    conv,
                    i,
                    i + 1,
                    EventKind::MessageCreated,
                    msg("spam"),
                )
            })
            .collect();
        let mut stored = 0;
        for chunk in events.chunks(200) {
            stored += b.engine.receive_batch(a.dev(), chunk).unwrap().inserted;
        }
        assert_eq!(stored, cap);
        assert!(texts(b, &conv).is_empty());
        // What members write is taken as before.
        say(a, conv, "real").unwrap();
        flush(a, b, true);
        assert_eq!(texts(b, &conv), vec!["real"]);
        // When X does join the department, what waited is shown and the rest is
        // accepted when it is offered again.
        move_to(&all, "QT-X", "DEV");
        follow(&[b]);
        assert_eq!(texts(b, &conv).len(), cap + 1);
        let rest = b.engine.receive_batch(a.dev(), &events[cap..]).unwrap();
        assert_eq!(rest.inserted, 40);
        assert_eq!(texts(b, &conv).len(), cap + 41);
    }

    /// Hardening. A forward's display name is shown as soon as the message
    /// arrives: nothing in it may reorder or hide the text around it.
    #[test]
    fn a_forward_origin_with_invisible_or_direction_characters_is_refused() {
        use qtonz_proto::events::ForwardedFrom;
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        b.engine.ensure_dm(&a.emp).unwrap();
        let forward = |name: &str| {
            cbor::encode(&MessageCreated {
                text: "as written".into(),
                mentions: vec![],
                reply_to: None,
                attachments: vec![],
                forwarded_from: Some(ForwardedFrom {
                    employee_id: EmployeeId::new("QT-C"),
                    display_name: name.into(),
                }),
            })
            .unwrap()
        };
        let mut seq = 0;
        for bad in [
            "Carol\u{202E}nimdA",     // right-to-left override
            "Carol\u{2066}x\u{2069}", // isolates
            "Car\u{200B}ol",          // zero width space
            "Carol\u{200F}",          // right-to-left mark
            "\u{FEFF}Carol",          // zero width no-break space
            "Carol\u{2028}Admin",     // line separator
            "Car\u{00AD}ol",          // soft hyphen
            "Carol\u{E0041}",         // tag character
        ] {
            assert!(
                a.engine
                    .author(conv, EventKind::MessageCreated, forward(bad))
                    .is_err(),
                "{bad:?} written"
            );
            // Signed by a program that skips the check: stored, never shown.
            seq += 1;
            let e = signed(
                a,
                EventId::new(),
                conv,
                100 + seq,
                100 + seq,
                EventKind::MessageCreated,
                forward(bad),
            );
            let out = b
                .engine
                .receive_batch(a.dev(), std::slice::from_ref(&e))
                .unwrap();
            assert_eq!(out.new_messages, 0, "{bad:?} shown");
            assert!(b
                .store
                .with_conn(|c| messages::get(c, &e.id))
                .unwrap()
                .is_none());
        }
        // Names in other scripts, with accents, spaces and punctuation, are fine.
        for good in [
            "Carol D'souza-Müller",
            "कैरल डिसूज़ा",
            "محمد علي",
            "王 小明",
            "Zoë O’Neil (QA)",
        ] {
            assert!(
                a.engine
                    .author(conv, EventKind::MessageCreated, forward(good))
                    .is_ok(),
                "{good:?} refused"
            );
        }
    }

    /* -------------------------------------------------------- notifications */

    fn react(
        n: &Node,
        conv: ConversationId,
        message: EventId,
        emoji: &str,
        remove: bool,
    ) -> Authored {
        n.engine
            .author(
                conv,
                if remove {
                    EventKind::ReactionRemoved
                } else {
                    EventKind::ReactionAdded
                },
                cbor::encode(&Reaction {
                    message_id: message,
                    emoji: emoji.into(),
                })
                .unwrap(),
            )
            .unwrap()
    }

    /// (actor, emoji, read) of every notification on the node, oldest first.
    fn notes(n: &Node) -> Vec<(String, String, bool)> {
        let mut rows = n
            .store
            .with_conn(|c| qtonz_store::repo::notifications::list(c, 100))
            .unwrap();
        rows.reverse();
        rows.into_iter()
            .map(|r| (r.actor.unwrap(), r.emoji.unwrap(), r.is_read))
            .collect()
    }

    /// Deliver what `a` has queued for `b` and return how many notifications it made.
    fn flush_counting(a: &Node, b: &Node) -> usize {
        let mut made = 0;
        for batch in a.engine.take_queue(b.dev()).unwrap() {
            let out = b.engine.receive_batch(a.dev(), &batch.events).unwrap();
            made += out.notifications;
            a.engine.on_ack(b.dev(), &out.ack).unwrap();
        }
        made
    }

    #[test]
    fn a_reaction_notifies_the_author_of_the_message_exactly_once() {
        let n = network(&["QT-A", "QT-B", "QT-C"]);
        let (a, b, c) = (&n[0], &n[1], &n[2]);
        let conv = group(a, &[b, c], true);
        flush(a, b, true);
        flush(a, c, true);
        let mine = say(a, conv, "Release is out").unwrap().event.id;
        let theirs = say(b, conv, "Well done").unwrap().event.id;
        for (x, y) in [(a, b), (a, c), (b, a), (b, c)] {
            flush(x, y, true);
        }

        // B reacts to A's message: A is told, C (who did not write it) is not.
        let thumbs = react(b, conv, mine, "👍", false);
        assert!(notes(b).is_empty(), "nothing for the one who reacted");
        assert_eq!(flush_counting(b, a), 1);
        assert_eq!(flush_counting(b, c), 0);
        assert_eq!(
            notes(a),
            vec![("QT-B".to_string(), "👍".to_string(), false)]
        );
        assert!(notes(c).is_empty());

        // The same event again (its acknowledgement was lost): stored once, told once.
        let out = a
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&thumbs.event))
            .unwrap();
        assert_eq!((out.duplicates, out.notifications), (1, 0));
        assert_eq!(notes(a).len(), 1);

        // A reacts to their own message, and to B's: neither is news for A.
        react(a, conv, mine, "🎉", false);
        react(a, conv, theirs, "❤️", false);
        assert_eq!(notes(a).len(), 1);
        assert_eq!(
            flush_counting(a, b),
            1,
            "B is told about the heart on B's message"
        );
        assert_eq!(
            notes(b),
            vec![("QT-A".to_string(), "❤️".to_string(), false)]
        );

        // Another emoji of the same person takes the place of the first: the
        // notification there is shows it and nothing is announced again. Another
        // person is a notification of their own.
        react(b, conv, mine, "🔥", false);
        assert_eq!(flush_counting(b, a), 0);
        assert_eq!(
            notes(a),
            vec![("QT-B".to_string(), "🔥".to_string(), false)]
        );
        react(c, conv, mine, "👍", false);
        assert_eq!(flush_counting(c, a), 1);
        assert_eq!(notes(a).len(), 2);

        // Taken back and given again: not announced a second time, and what A has
        // already read stays read.
        a.store
            .with_conn(|x| qtonz_store::repo::notifications::mark_read(x, None))
            .unwrap();
        react(b, conv, mine, "👍", true);
        react(b, conv, mine, "👍", false);
        assert_eq!(flush_counting(b, a), 0);
        assert_eq!(notes(a).len(), 2);
        assert!(notes(a).iter().all(|n| n.2));
        // The thumbs-up was given last, so it is B's reaction and what A's history shows.
        assert!(notes(a).contains(&("QT-B".to_string(), "👍".to_string(), true)));

        // The conversation's view is rebuilt from the log (as a late group change
        // does): every reaction is applied again and none notifies again.
        let before = view(a, &conv);
        let stats = a
            .store
            .with_tx(|tx| {
                let local = messages::wipe_view(tx, &conv)?;
                ev::reset_content(tx, &conv)?;
                let stats = apply_pending(tx, &conv, Some("QT-A"), now_ms())?;
                messages::restore_local(tx, &local)?;
                Ok(stats)
            })
            .unwrap();
        assert!(stats.applied >= 6);
        assert_eq!(stats.new_notifications, 0);
        assert_eq!(view(a, &conv), before);
        assert_eq!(notes(a).len(), 2);
        assert!(notes(a).contains(&("QT-B".to_string(), "👍".to_string(), true)));

        // A reaction that lost against a later removal before it arrived tells nobody.
        let add = react(c, conv, theirs, "😢", false);
        let remove = react(c, conv, theirs, "😢", true);
        let out = b
            .engine
            .receive_batch(c.dev(), &[remove.event.clone(), add.event.clone()])
            .unwrap();
        assert_eq!((out.inserted, out.notifications), (2, 0));

        // A reaction on a message that has been deleted tells nobody either.
        b.engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted { message_id: theirs }).unwrap(),
            )
            .unwrap();
        let late = react(a, conv, theirs, "👍", false);
        let out = b
            .engine
            .receive_batch(a.dev(), std::slice::from_ref(&late.event))
            .unwrap();
        assert_eq!(out.notifications, 0);
        assert_eq!(notes(b).len(), 1);
    }

    #[test]
    fn an_old_reaction_arriving_now_is_history_not_news() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let mine = a
            .engine
            .author(conv, EventKind::MessageCreated, msg("hello"))
            .unwrap();
        flush(a, b, true);
        // B reacted long ago (its clock says so) and A hears of it only now.
        let reaction = react(b, conv, mine.event.id, "👍", false);
        b.store
            .with_conn(|c| {
                c.execute(
                    "DELETE FROM events WHERE id = ?1",
                    params![reaction.event.id],
                )?;
                Ok(())
            })
            .unwrap();
        let mut old = reaction.event.clone();
        old.created_ms -= (crate::apply::REACTION_NEWS_MS as u64) + 60_000;
        old.signature = n[1].engine.key.sign(&old.signing_bytes().unwrap()).to_vec();
        let out = a.engine.receive_batch(b.dev(), &[old]).unwrap();
        assert_eq!(out.inserted, 1);
        assert_eq!(notes(a), vec![("QT-B".to_string(), "👍".to_string(), true)]);
    }

    /* ------------------------------------------- one reaction per person */

    /// The view of `conv` on `n` after it has been thrown away and made again from
    /// the event log, as a late change to a group's membership does.
    fn rebuilt(n: &Node, conv: &ConversationId) -> View {
        let me = n.emp.to_string();
        n.store
            .with_tx(|tx| {
                let local = messages::wipe_view(tx, conv)?;
                ev::reset_content(tx, conv)?;
                apply_pending(tx, conv, Some(&me), now_ms())?;
                messages::restore_local(tx, &local)?;
                Ok(())
            })
            .unwrap();
        view(n, conv)
    }

    /// Hand `events` of `from` to `to` one by one, in the given order.
    fn hand_over(from: &Node, to: &Node, events: &[&Event]) -> usize {
        let mut made = 0;
        for e in events {
            made += to
                .engine
                .receive_batch(from.dev(), std::slice::from_ref(*e))
                .unwrap()
                .notifications;
        }
        made
    }

    /// Round H, stage 10: a person has at most one reaction on a message, and which
    /// one is decided where the events are applied, so a device that runs older or
    /// changed software cannot make two devices disagree.
    #[test]
    fn one_reaction_per_person_whatever_order_the_events_arrive_in() {
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D", "QT-E", "QT-F"]);
        let (a, b) = (&n[0], &n[1]);
        let others = [&n[2], &n[3], &n[4], &n[5]];
        let conv = group(a, &[b, others[0], others[1], others[2], others[3]], true);
        for x in n.iter().skip(1) {
            flush(a, x, true);
        }
        let m = say(a, conv, "Release is out").unwrap().event.id;
        for x in n.iter().skip(1) {
            flush(a, x, true);
        }

        // What a build from before the rule writes: two different emojis with no
        // removal between them, then a third that is given and taken back.
        let thumbs = react(b, conv, m, "👍", false).event;
        let heart = react(b, conv, m, "❤️", false).event;
        let fire = react(b, conv, m, "🔥", false).event;
        let no_fire = react(b, conv, m, "🔥", true).event;
        let want = vec![("QT-B".to_string(), "❤️".to_string())];
        // The device that wrote them shows one, the latest that was not taken back.
        assert_eq!(view(b, &conv)[0].3, want);

        // Every other device receives the same four events in another order.
        let orders: [Vec<&Event>; 5] = [
            vec![&thumbs, &heart, &fire, &no_fire],
            vec![&no_fire, &fire, &heart, &thumbs],
            vec![&heart, &no_fire, &thumbs, &fire],
            vec![&fire, &thumbs, &no_fire, &heart],
            vec![&no_fire, &heart, &fire, &thumbs],
        ];
        let receivers = [a, others[0], others[1], others[2], others[3]];
        for (to, order) in receivers.iter().zip(orders.iter()) {
            let made = hand_over(b, to, order);
            assert_eq!(view(to, &conv)[0].3, want, "order {:?}", to.emp);
            // Only the author of the message is told, and once.
            assert_eq!(made, usize::from(to.emp.as_str() == "QT-A"));
            // Made again from the log, the view is the same.
            assert_eq!(rebuilt(to, &conv)[0].3, want, "rebuilt on {:?}", to.emp);
            assert_eq!(view(to, &conv), view(b, &conv));
        }
        // One of them gets all four in a single batch, backwards: nothing changes.
        let out = others[0]
            .engine
            .receive_batch(
                b.dev(),
                &[no_fire.clone(), fire.clone(), heart.clone(), thumbs.clone()],
            )
            .unwrap();
        assert_eq!(out.duplicates, 4);
        assert_eq!(view(others[0], &conv)[0].3, want);
        // A's history has one entry about B, showing the heart.
        assert_eq!(
            notes(a),
            vec![("QT-B".to_string(), "❤️".to_string(), false)]
        );
        // The thumbs-up is still a row that was never removed (what an older build
        // shows beside the heart); it only does not count.
        assert_eq!(
            a.store
                .with_conn(|c| messages::reactions_given(c, &m, "QT-B"))
                .unwrap(),
            vec!["👍".to_string(), "❤️".to_string()]
        );

        // What this build writes when the reaction is replaced: the earlier ones
        // taken back, then the new one. In either order, on every device: the new
        // one alone, and after it also for a build that knows nothing of the rule.
        let no_thumbs = react(b, conv, m, "👍", true).event;
        let no_heart = react(b, conv, m, "❤️", true).event;
        let party = react(b, conv, m, "🎉", false).event;
        let want = vec![("QT-B".to_string(), "🎉".to_string())];
        assert_eq!(view(b, &conv)[0].3, want);
        let orders: [Vec<&Event>; 5] = [
            vec![&no_thumbs, &no_heart, &party],
            vec![&party, &no_heart, &no_thumbs],
            vec![&no_heart, &party, &no_thumbs],
            vec![&party, &no_thumbs, &no_heart],
            vec![&no_thumbs, &party, &no_heart],
        ];
        for (to, order) in receivers.iter().zip(orders.iter()) {
            // The new emoji arriving before the removals is shown at once.
            if std::ptr::eq(order[0], &party) {
                hand_over(b, to, &order[..1]);
                assert_eq!(view(to, &conv)[0].3, want);
            }
            assert_eq!(hand_over(b, to, order), 0, "replacing announces nothing");
            assert_eq!(view(to, &conv)[0].3, want);
            assert_eq!(rebuilt(to, &conv)[0].3, want);
            assert_eq!(
                to.store
                    .with_conn(|c| messages::reactions_given(c, &m, "QT-B"))
                    .unwrap(),
                vec!["🎉".to_string()],
                "an older build shows the same single reaction"
            );
        }
        assert_eq!(
            notes(a),
            vec![("QT-B".to_string(), "🎉".to_string(), false)]
        );

        // Somebody else's reaction is their own: the counts per emoji add up.
        let also = react(others[0], conv, m, "🎉", false).event;
        hand_over(others[0], a, &[&also]);
        let mut shown = view(a, &conv)[0].3.clone();
        shown.sort();
        assert_eq!(
            shown,
            vec![
                ("QT-B".to_string(), "🎉".to_string()),
                ("QT-C".to_string(), "🎉".to_string())
            ]
        );

        // The same emoji again takes it back: B has none, on every device.
        let none = react(b, conv, m, "🎉", true).event;
        assert!(view(b, &conv)[0].3.is_empty());
        for to in &receivers[1..] {
            hand_over(b, to, &[&none]);
            assert!(view(to, &conv)[0].3.iter().all(|(who, _)| who != "QT-B"));
        }
        hand_over(b, a, &[&none]);
        assert_eq!(
            view(a, &conv)[0].3,
            vec![("QT-C".to_string(), "🎉".to_string())]
        );
        // What A was told stays in the history as it last read; nothing is added.
        assert_eq!(notes(a).len(), 2);

        // Two reactions with the same Lamport value and time (two computers of one
        // person, neither having heard of the other): the rows decide, the same
        // way in whichever order they were written.
        let (x, y) = (others[1], others[2]);
        for (node, order) in [(x, ["👍", "🔥"]), (y, ["🔥", "👍"])] {
            node.store
                .with_conn(|c| {
                    for e in order {
                        messages::apply_reaction(c, &m, "QT-F", e, false, 900, 900)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        let of_f = |n: &Node| {
            n.store
                .with_conn(|c| messages::reaction_in_force(c, &m, "QT-F"))
                .unwrap()
                .map(|r| r.0)
        };
        assert!(of_f(x).is_some());
        assert_eq!(of_f(x), of_f(y));
    }

    /// The author of a message hears once about a person's reaction, whatever
    /// order that person's events arrive in and however often they change it.
    #[test]
    fn replacing_a_reaction_leaves_one_notification() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let first = say(a, conv, "one").unwrap().event.id;
        let second = say(a, conv, "two").unwrap().event.id;
        let third = say(a, conv, "three").unwrap().event.id;
        flush(a, b, true);

        // Thumbs-up, then a heart in its place: the heart arrives first.
        let thumbs = react(b, conv, first, "👍", false).event;
        let no_thumbs = react(b, conv, first, "👍", true).event;
        let heart = react(b, conv, first, "❤️", false).event;
        assert_eq!(hand_over(b, a, &[&heart]), 1);
        assert_eq!(hand_over(b, a, &[&thumbs, &no_thumbs]), 0);
        assert_eq!(
            notes(a),
            vec![("QT-B".to_string(), "❤️".to_string(), false)]
        );

        // In the order they were written: one announcement for the thumbs-up, and
        // the heart corrects the entry without a second one. It stays unread.
        let thumbs = react(b, conv, second, "👍", false).event;
        let no_thumbs = react(b, conv, second, "👍", true).event;
        let heart = react(b, conv, second, "❤️", false).event;
        assert_eq!(hand_over(b, a, &[&thumbs]), 1);
        assert_eq!(hand_over(b, a, &[&no_thumbs, &heart]), 0);
        let about_second: Vec<(String, bool)> = a
            .store
            .with_conn(|c| qtonz_store::repo::notifications::list(c, 100))
            .unwrap()
            .into_iter()
            .filter(|r| r.message_id == Some(second))
            .map(|r| (r.emoji.unwrap(), r.is_read))
            .collect();
        assert_eq!(about_second, vec![("❤️".to_string(), false)]);

        // All of it in one step: one announcement, of the reaction that stands.
        let thumbs = react(b, conv, third, "👍", false).event;
        let no_thumbs = react(b, conv, third, "👍", true).event;
        let heart = react(b, conv, third, "❤️", false).event;
        let out = a
            .engine
            .receive_batch(b.dev(), &[thumbs, no_thumbs, heart])
            .unwrap();
        assert_eq!(out.notifications, 1);
        assert_eq!(notes(a).len(), 3);
        assert!(notes(a).iter().all(|n| n.1 == "❤️" && !n.2));

        // Given and taken back within one step still tells nobody, and a reaction
        // replaced and then taken back within one step neither.
        let fourth = say(a, conv, "four").unwrap().event.id;
        flush(a, b, true);
        let up = react(b, conv, fourth, "👍", false).event;
        let down = react(b, conv, fourth, "👍", true).event;
        let heart = react(b, conv, fourth, "❤️", false).event;
        let no_heart = react(b, conv, fourth, "❤️", true).event;
        let out = a
            .engine
            .receive_batch(b.dev(), &[up, down, heart, no_heart])
            .unwrap();
        assert_eq!((out.inserted, out.notifications), (4, 0));
        assert_eq!(notes(a).len(), 3);

        // Read, and then changed once more: the entry shows the new emoji and is
        // not unread again.
        a.store
            .with_conn(|x| qtonz_store::repo::notifications::mark_read(x, None))
            .unwrap();
        let no_heart = react(b, conv, first, "❤️", true).event;
        let fire = react(b, conv, first, "🔥", false).event;
        assert_eq!(hand_over(b, a, &[&no_heart, &fire]), 0);
        assert!(notes(a).contains(&("QT-B".to_string(), "🔥".to_string(), true)));
        assert_eq!(notes(a).len(), 3);
        assert!(notes(a).iter().all(|n| n.2));
    }

    /* ---------------------------------------------------------------- emoji */

    /// Module E7: an emoji is stored and sent as the plain Unicode text it is. Skin
    /// tones, flags and joined sequences reach the other device, the search index and
    /// the reaction table code point for code point.
    #[test]
    fn emoji_sequences_round_trip_as_plain_unicode() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        // thumbs up with a skin tone, the flag of India, a family joined with
        // zero-width joiners, a heart with its variation selector, the flag of
        // England (tag sequence), a keycap, and a technologist with a tone inside a
        // joined sequence.
        let samples = [
            "\u{1F44D}\u{1F3FD}",
            "\u{1F1EE}\u{1F1F3}",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}",
            "\u{2764}\u{FE0F}",
            "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            "1\u{FE0F}\u{20E3}",
            "\u{1F9D1}\u{1F3FC}\u{200D}\u{1F4BB}",
        ];
        let text = format!("Launch day {} done", samples.join(" "));
        let sent = say(a, conv, &text).unwrap();
        flush(a, b, true);
        // The text arrives byte for byte, on both sides.
        assert_eq!(texts(b, &conv), vec![text.clone()]);
        assert_eq!(texts(a, &conv), vec![text.clone()]);
        assert_eq!(texts(b, &conv)[0].as_bytes(), text.as_bytes());
        // Words around the emoji are still found by the search on the receiving side.
        let hits = b
            .store
            .with_conn(|c| messages::search(c, "launch", None, 10))
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message.text.as_deref(), Some(text.as_str()));

        // Each of them as a reaction, from B, one after the other: a person has
        // one reaction on a message, so each takes the place of the one before,
        // and each arrives exactly as it was given.
        for e in samples {
            react(b, conv, sent.event.id, e, false);
            flush(b, a, true);
            assert_eq!(
                view(a, &conv)[0].3,
                vec![("QT-B".to_string(), e.to_string())]
            );
            assert_eq!(view(a, &conv), view(b, &conv));
            // A's one notification about B shows it code point for code point.
            let told: Vec<String> = notes(a).into_iter().map(|n| n.1).collect();
            assert_eq!(told, vec![e.to_string()]);
        }
        // Every one of them is in the table as its own row, named by its code points.
        let rows = a
            .store
            .with_conn(|c| messages::reactions_given(c, &sent.event.id, "QT-B"))
            .unwrap();
        let mut want: Vec<String> = samples.iter().map(|s| s.to_string()).collect();
        let mut got = rows.clone();
        want.sort();
        got.sort();
        assert_eq!(got, want);
        // Taking one back names it by the same code points. These events are what a
        // build from before the rule writes (nothing was removed in between), so
        // with the last one gone the one given before it is in force.
        let last = samples.len() - 1;
        react(b, conv, sent.event.id, samples[last], true);
        flush(b, a, true);
        assert_eq!(
            view(a, &conv)[0].3,
            vec![("QT-B".to_string(), samples[last - 1].to_string())]
        );
        assert_eq!(view(a, &conv), view(b, &conv));

        // The limit on a reaction is 16 code points: the longest emoji in use fit,
        // arbitrary text does not.
        let longest =
            "\u{1F469}\u{1F3FD}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F48B}\u{200D}\u{1F468}\u{1F3FB}";
        assert_eq!(longest.chars().count(), 10);
        react(b, conv, sent.event.id, longest, false);
        let too_long = "x".repeat(17);
        assert!(b
            .engine
            .author(
                conv,
                EventKind::ReactionAdded,
                cbor::encode(&Reaction {
                    message_id: sent.event.id,
                    emoji: too_long,
                })
                .unwrap(),
            )
            .is_err());
    }

    /* ------------------------------------------------------------- deletion */

    fn delete(n: &Node, conv: ConversationId, message: EventId) -> Result<Authored, SyncError> {
        n.engine.author(
            conv,
            EventKind::MessageDeleted,
            cbor::encode(&MessageDeleted {
                message_id: message,
            })
            .unwrap(),
        )
    }

    /// (devices the deletion was sent to, devices that confirmed it), as `n` knows.
    fn deletion_progress(n: &Node, message: EventId) -> (usize, usize) {
        let st = n
            .store
            .with_conn(|c| deletions::status(c, &message))
            .unwrap()
            .expect("a deletion record");
        (
            st.targets.len(),
            st.targets
                .iter()
                .filter(|t| t.confirmed_ms.is_some())
                .count(),
        )
    }

    fn is_deleted(n: &Node, conv: &ConversationId, message: EventId) -> bool {
        view(n, conv).iter().any(|m| m.0 == message && m.2)
    }

    /// Module E8: a deletion for everyone claims only what has been confirmed. It
    /// reaches a device that was off, an unauthorized one is refused, and the
    /// status never says more than the acknowledgements and frontiers support.
    #[test]
    fn deletion_for_everyone_reports_only_confirmed_devices() {
        let n = network(&["QT-A", "QT-B", "QT-C"]);
        let (a, b, c) = (&n[0], &n[1], &n[2]);
        let conv = group(a, &[b, c], true);
        flush(a, b, true);
        flush(a, c, true);
        let msg = say(a, conv, "Salary sheet attached by mistake")
            .unwrap()
            .event
            .id;
        let other = say(b, conv, "B wrote this").unwrap().event.id;
        for (x, y) in [(a, b), (a, c), (b, a), (b, c)] {
            flush(x, y, true);
        }

        // Someone who neither wrote the message nor administers the group cannot
        // delete it, and nothing is recorded or queued for the attempt.
        assert!(delete(c, conv, msg).is_err());
        assert!(c
            .store
            .with_conn(|x| deletions::status(x, &msg))
            .unwrap()
            .is_none());
        assert_eq!(c.engine.pending_count(), 0);

        // The author deletes. On this device it is gone at once; for the others the
        // status starts at "sent to 2, confirmed by 0".
        let del = delete(a, conv, msg).unwrap();
        assert!(is_deleted(a, &conv, msg));
        assert_eq!(deletion_progress(a, msg), (2, 0));
        let st = a
            .store
            .with_conn(|x| deletions::status(x, &msg))
            .unwrap()
            .unwrap();
        assert_eq!(
            (st.kind.as_str(), st.deleted_by.as_str()),
            ("author", "QT-A")
        );
        assert_eq!(
            view(a, &conv).len(),
            2,
            "the message stays as a tombstone, nothing vanishes"
        );

        // B receives and acknowledges it.
        flush(a, b, true);
        assert!(is_deleted(b, &conv, msg));
        assert_eq!(deletion_progress(a, msg), (2, 1));
        // On B the deletion is known, with no claim about anybody else.
        assert_eq!(deletion_progress(b, msg), (0, 0));

        // C receives it, but its acknowledgement is lost: still not confirmed.
        flush(a, c, false);
        assert!(is_deleted(c, &conv, msg));
        assert_eq!(
            deletion_progress(a, msg),
            (2, 1),
            "no acknowledgement, no claim"
        );
        // When the two next exchange what they hold, C shows that it has A's events
        // up to and including the deletion: that confirms it.
        let offer = c.engine.offer(a.dev()).unwrap().unwrap();
        let reply = a.engine.on_offer_full(c.dev(), &offer).unwrap();
        assert!(reply.changed.contains(&conv));
        assert_eq!(deletion_progress(a, msg), (2, 2));
        assert_eq!(a.engine.pending_count(), 0);
        // Hearing it again changes nothing.
        let out = c
            .engine
            .receive_batch(a.dev(), std::slice::from_ref(&del.event))
            .unwrap();
        a.engine.on_ack(c.dev(), &out.ack).unwrap();
        assert_eq!(deletion_progress(a, msg), (2, 2));

        // A group administrator deletes somebody else's message: allowed, and
        // recorded as that.
        delete(a, conv, other).unwrap();
        flush(a, b, true);
        let st = b
            .store
            .with_conn(|x| deletions::status(x, &other))
            .unwrap()
            .unwrap();
        assert_eq!(
            (st.kind.as_str(), st.deleted_by.as_str()),
            ("group_admin", "QT-A")
        );
        assert_eq!(deletion_progress(a, other), (2, 1));
        // A revoked device will never confirm: it leaves the count.
        a.engine.drop_device(c.dev()).unwrap();
        assert_eq!(deletion_progress(a, other), (1, 1));
    }

    #[test]
    fn deletion_reaches_a_device_that_was_off_and_beats_a_concurrent_edit() {
        let n = network(&["QT-A", "QT-B", "QT-C"]);
        let (a, b, c) = (&n[0], &n[1], &n[2]);
        let conv = group(a, &[b, c], true);
        flush(a, b, true);
        flush(a, c, true);
        let msg = say(b, conv, "first draft").unwrap().event.id;
        flush(b, a, true);
        flush(b, c, true);

        // At the same moment the author edits the message and the administrator
        // deletes it. Neither has seen the other's event.
        let edit = b
            .engine
            .author(
                conv,
                EventKind::MessageEdited,
                cbor::encode(&MessageEdited {
                    message_id: msg,
                    text: "second draft".into(),
                    mentions: vec![],
                })
                .unwrap(),
            )
            .unwrap();
        let del = delete(a, conv, msg).unwrap();
        assert_eq!(texts(b, &conv), vec!["second draft"]);
        assert!(is_deleted(a, &conv, msg));

        // C was off and gets both later, the edit last: the deletion still wins.
        let out = c
            .engine
            .receive_batch(a.dev(), std::slice::from_ref(&del.event))
            .unwrap();
        assert_eq!(out.inserted, 1);
        assert!(is_deleted(c, &conv, msg));
        c.engine
            .receive_batch(b.dev(), std::slice::from_ref(&edit.event))
            .unwrap();
        assert!(
            is_deleted(c, &conv, msg),
            "an edit never brings a deleted message back"
        );
        // A and B exchange: both end deleted, in whichever order the events came.
        flush(a, b, true);
        flush(b, a, true);
        for node in [a, b, c] {
            assert!(is_deleted(node, &conv, msg));
            // The tombstone is there; the text, old or edited, is not.
            assert_eq!(texts(node, &conv), vec![String::new()]);
        }
        assert_eq!(view(a, &conv), view(b, &conv));
        assert_eq!(view(a, &conv), view(c, &conv));
        // The deletion that was queued for C while it was off is delivered and
        // confirmed like any other.
        flush(a, c, true);
        assert_eq!(deletion_progress(a, msg), (2, 2));
    }

    #[test]
    fn delete_for_me_stays_on_this_device() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let one = a
            .engine
            .author(conv, EventKind::MessageCreated, msg("keep this"))
            .unwrap();
        let two = a
            .engine
            .author(conv, EventKind::MessageCreated, msg("hide this on B"))
            .unwrap();
        flush(a, b, true);
        let events_before = log(b, &conv);
        let unread = |n: &Node| -> i64 {
            n.store
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT unread_count FROM conversations WHERE conversation_id = ?1",
                        params![conv],
                        |r| r.get(0),
                    )?)
                })
                .unwrap()
        };
        assert_eq!(unread(b), 2);

        b.store
            .with_tx(|tx| {
                assert_eq!(deletions::hide(tx, &two.event.id, 5)?, Some(conv));
                assert_eq!(
                    deletions::hide(tx, &EventId::new(), 5)?,
                    None,
                    "no such message"
                );
                messages::refresh_last_message(tx, &conv)?;
                messages::recompute_unread(tx, &conv, "QT-B")?;
                Ok(())
            })
            .unwrap();
        // Gone from B's view, search, unread count and preview ...
        assert_eq!(texts(b, &conv), vec!["keep this"]);
        assert!(b
            .store
            .with_conn(|c| messages::search(c, "hide", None, 10))
            .unwrap()
            .is_empty());
        assert_eq!(unread(b), 1);
        let last: EventId = b
            .store
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT last_message_id FROM conversations WHERE conversation_id = ?1",
                    params![conv],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(last, one.event.id);
        // ... while nothing was written to the log, nothing is queued for anyone,
        // and the sender still has both.
        assert_eq!(log(b, &conv), events_before);
        assert_eq!(b.engine.pending_count(), 0);
        assert_eq!(texts(a, &conv), vec!["keep this", "hide this on B"]);
        assert!(b
            .store
            .with_conn(|c| deletions::status(c, &two.event.id))
            .unwrap()
            .is_none());
        // A later edit by the sender still arrives and still is not shown.
        a.engine
            .author(
                conv,
                EventKind::MessageEdited,
                cbor::encode(&MessageEdited {
                    message_id: two.event.id,
                    text: "edited".into(),
                    mentions: vec![],
                })
                .unwrap(),
            )
            .unwrap();
        flush(a, b, true);
        assert_eq!(texts(b, &conv), vec!["keep this"]);
        assert_eq!(log(a, &conv), log(b, &conv));
    }

    /* ---------------------------------------- round H, stage 4 (docs/11 §4) */

    fn unread_of(n: &Node, conv: &ConversationId) -> i64 {
        n.store
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT unread_count FROM conversations WHERE conversation_id = ?1",
                    params![conv],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    }

    fn listed(n: &Node) -> usize {
        n.store.with_conn(conversations::list).unwrap().len()
    }

    #[test]
    fn a_forward_carries_the_first_author_and_a_bad_origin_is_refused() {
        use qtonz_proto::events::ForwardedFrom;
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let forward = |name: &str, id: &str| {
            cbor::encode(&MessageCreated {
                text: "as written by Carol".into(),
                mentions: vec![],
                reply_to: None,
                attachments: vec![],
                forwarded_from: Some(ForwardedFrom {
                    employee_id: EmployeeId::new(id),
                    display_name: name.into(),
                }),
            })
            .unwrap()
        };
        let sent = a
            .engine
            .author(
                conv,
                EventKind::MessageCreated,
                forward("Carol Dsouza", "QT-C"),
            )
            .unwrap();
        flush(a, b, true);
        let row = b
            .store
            .with_conn(|c| messages::get(c, &sent.event.id))
            .unwrap()
            .unwrap();
        assert_eq!(row.sender_employee, "QT-A", "the forwarder is the sender");
        assert_eq!(row.forwarded_from_employee.as_deref(), Some("QT-C"));
        assert_eq!(row.forwarded_from_name.as_deref(), Some("Carol Dsouza"));
        // An ordinary message says nothing of the kind.
        let plain = say(a, conv, "mine").unwrap();
        let row = a
            .store
            .with_conn(|c| messages::get(c, &plain.event.id))
            .unwrap()
            .unwrap();
        assert_eq!(
            (row.forwarded_from_employee, row.forwarded_from_name),
            (None, None)
        );
        // A name that is too long, a name with control characters, no employee.
        let before = log(a, &conv);
        for (name, id) in [
            ("x".repeat(129), "QT-C"),
            ("Carol\u{7}".to_string(), "QT-C"),
            ("Carol".to_string(), " "),
        ] {
            assert!(
                a.engine
                    .author(conv, EventKind::MessageCreated, forward(&name, id))
                    .is_err(),
                "{name:?} / {id:?}"
            );
        }
        assert_eq!(log(a, &conv), before, "nothing was stored");

        // A message written before forwarding existed still decodes.
        #[derive(serde::Serialize)]
        struct Before {
            text: String,
        }
        let old = cbor::encode(&Before { text: "old".into() }).unwrap();
        let back: MessageCreated = cbor::decode(&old).unwrap();
        assert_eq!(back.forwarded_from, None);
        // And one that is not a forward is written exactly as it was before.
        assert_eq!(
            msg("old"),
            cbor::encode(&{
                #[derive(serde::Serialize)]
                struct V4 {
                    text: String,
                    mentions: Vec<EmployeeId>,
                    reply_to: Option<EventId>,
                    attachments: Vec<AttachmentMeta>,
                }
                V4 {
                    text: "old".into(),
                    mentions: vec![],
                    reply_to: None,
                    attachments: vec![],
                }
            })
            .unwrap()
        );
    }

    #[test]
    fn a_deleted_chat_returns_with_only_what_is_new() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        say(a, conv, "one").unwrap();
        say(b, conv, "two").unwrap_err(); // B has not got the conversation yet
        flush(a, b, true);
        say(b, conv, "two").unwrap();
        flush(b, a, true);
        assert_eq!(texts(b, &conv), vec!["one", "two"]);
        assert_eq!((listed(b), unread_of(b, &conv)), (1, 1));
        let events_before = log(b, &conv);

        b.store
            .with_tx(|tx| {
                assert_eq!(conversations::delete_chat(tx, &conv, 5)?, Some(2));
                assert_eq!(
                    conversations::delete_chat(tx, &ConversationId::new(), 5)?,
                    None,
                    "no such conversation"
                );
                messages::refresh_last_message(tx, &conv)?;
                messages::recompute_unread(tx, &conv, "QT-B")?;
                Ok(())
            })
            .unwrap();
        // Gone from B's list, view, search and unread count ...
        assert_eq!(listed(b), 0);
        assert!(texts(b, &conv).is_empty());
        assert_eq!(unread_of(b, &conv), 0);
        assert!(b
            .store
            .with_conn(|c| messages::search(c, "one", None, 10))
            .unwrap()
            .is_empty());
        // ... while the log is whole, nothing is queued, and A has everything.
        assert_eq!(log(b, &conv), events_before);
        assert_eq!(b.engine.pending_count(), 0);
        assert_eq!(texts(a, &conv), vec!["one", "two"]);
        assert_eq!(listed(a), 1);

        // Something that is not a message does not bring it back.
        a.engine
            .author(
                conv,
                EventKind::ReadMarker,
                cbor::encode(&ReadMarker { up_to_lamport: 2 }).unwrap(),
            )
            .unwrap();
        flush(a, b, true);
        assert_eq!(listed(b), 0);

        // A new message does, and it is all that is shown.
        say(a, conv, "three").unwrap();
        flush(a, b, true);
        assert_eq!(listed(b), 1);
        assert_eq!(texts(b, &conv), vec!["three"]);
        assert_eq!(unread_of(b, &conv), 1);
        assert_eq!(texts(a, &conv), vec!["one", "two", "three"]);
        assert_eq!(log(a, &conv), log(b, &conv));
        // B's own next message is sent as ever.
        say(b, conv, "four").unwrap();
        flush(b, a, true);
        assert_eq!(texts(a, &conv), vec!["one", "two", "three", "four"]);
        assert_eq!(texts(b, &conv), vec!["three", "four"]);
    }

    #[test]
    fn a_mark_as_unread_is_local_and_counts_from_the_marked_message() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let first = say(a, conv, "one").unwrap().event;
        say(a, conv, "two").unwrap();
        let third = say(a, conv, "three").unwrap().event;
        flush(a, b, true);
        assert_eq!(unread_of(b, &conv), 3);
        // B reads everything; A learns of it.
        b.engine
            .author(
                conv,
                EventKind::ReadMarker,
                cbor::encode(&ReadMarker {
                    up_to_lamport: third.lamport,
                })
                .unwrap(),
            )
            .unwrap();
        flush(b, a, true);
        assert_eq!(unread_of(b, &conv), 0);
        let read_on_a = |n: &Node| {
            n.store
                .with_conn(|c| messages::read_by_others(c, &conv, "QT-A"))
                .unwrap()
        };
        assert_eq!(read_on_a(a), third.lamport);
        let events_before = (log(a, &conv), log(b, &conv));

        let mark = |from: Option<u64>| {
            b.store
                .with_tx(|tx| {
                    conversations::set_marked_unread(tx, &conv, from)?;
                    messages::recompute_unread(tx, &conv, "QT-B")?;
                    Ok(())
                })
                .unwrap()
        };
        // A mark with nothing of the other side after it still shows as one.
        mark(Some(1_000));
        assert_eq!(unread_of(b, &conv), 1);
        // From the second message on: two unread.
        mark(Some(first.lamport + 1));
        assert_eq!(unread_of(b, &conv), 2);
        assert!(b.store.with_conn(conversations::list).unwrap()[0].marked_unread);
        // Nothing was written, nothing is queued, and A still sees it as read.
        assert_eq!((log(a, &conv), log(b, &conv)), events_before);
        assert_eq!(b.engine.pending_count(), 0);
        flush(b, a, true);
        assert_eq!(read_on_a(a), third.lamport);
        assert!(!a.store.with_conn(conversations::list).unwrap()[0].marked_unread);
        // A new message counts on top of the mark.
        say(a, conv, "four").unwrap();
        flush(a, b, true);
        assert_eq!(unread_of(b, &conv), 3);
        // Taken away: back to what the read marker says.
        mark(None);
        assert_eq!(
            unread_of(b, &conv),
            1,
            "only the message that came after reading"
        );
        assert!(!b.store.with_conn(conversations::list).unwrap()[0].marked_unread);
    }

    /// Notes to Self (`docs/11` §5): a conversation of one employee. Its events go
    /// to that employee's other devices and to nobody else, by queue or by offer,
    /// and nothing is taken into it from, or through, another employee's device.
    #[test]
    fn notes_go_to_the_owners_devices_and_are_taken_from_nobody_else() {
        let n = network(&["QT-A", "QT-A", "QT-B"]);
        let (a1, a2, b) = (&n[0], &n[1], &n[2]);
        let conv = a1.engine.ensure_notes().unwrap();
        assert_eq!(conv, ConversationId::for_notes(&a1.emp));
        assert_eq!(a1.engine.ensure_notes().unwrap(), conv, "made once");
        assert_ne!(conv, ConversationId::for_notes(&b.emp));
        let au = a1
            .engine
            .author(conv, EventKind::MessageCreated, msg("buy milk"))
            .unwrap();
        // Queued for the owner's other device only.
        assert_eq!(au.targets, vec![a2.dev()]);
        assert!(a1.engine.take_queue(b.dev()).unwrap().is_empty());
        // Not offered to B, and not given to B when B asks for it by its id,
        // in a partial offer or in a full one.
        let offer = a1.engine.offer(b.dev()).unwrap().unwrap();
        assert!(offer
            .conversations
            .iter()
            .all(|c| c.conversation_id != conv));
        for partial in [true, false] {
            let ask = SyncOffer {
                conversations: vec![ConversationFrontier {
                    conversation_id: conv,
                    frontier: vec![],
                    missing: vec![],
                }],
                partial,
                reply: false,
            };
            assert!(a1.engine.on_offer(b.dev(), &ask).unwrap().is_empty());
        }

        // The genuine event, handed on by B's device, is not taken by A's other
        // device: notes come from the owner's own devices only.
        let out = a2
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&au.event))
            .unwrap();
        assert!(out.ack.is_empty());
        assert!(out.rejected[0].1.contains("own devices"), "{out:?}");
        assert!(!a2
            .store
            .with_conn(|c| conversations::exists(c, &conv))
            .unwrap());

        // From A's first device it arrives, and makes the conversation there: of
        // the notes kind, with the owner as its only member.
        flush(a1, a2, true);
        assert_eq!(view(a2, &conv).len(), 1);
        assert_eq!(
            a2.store
                .with_conn(|c| groups::kind(c, &conv))
                .unwrap()
                .as_deref(),
            Some(conversations::KIND_NOTES)
        );
        assert_eq!(
            a2.store
                .with_conn(|c| conversations::members(c, &conv))
                .unwrap(),
            vec!["QT-A".to_string()]
        );
        let row = &a1
            .store
            .with_conn(|c| messages::list(c, &conv, None, 10))
            .unwrap()[0];
        assert_eq!(row.send_state, "delivered_all");
        // Never unread, on the device that wrote it or on the other.
        for node in [a1, a2] {
            let rows = node.store.with_conn(conversations::list).unwrap();
            assert_eq!(rows[0].unread_count, 0);
        }
        // The second device passes it on to nobody.
        assert_eq!(a2.engine.pending_count(), 0);
        assert!(a2.engine.take_queue(b.dev()).unwrap().is_empty());
        let offer = a2.engine.offer(b.dev()).unwrap().unwrap();
        assert!(offer
            .conversations
            .iter()
            .all(|c| c.conversation_id != conv));

        // B signs a message into A's notes with its own key.
        let forge = |conv: ConversationId, text: &str| {
            let mut e = Event {
                id: EventId::new(),
                conversation_id: conv,
                author_device: b.dev(),
                author_employee: b.emp.clone(),
                seq: 1,
                lamport: 5,
                created_ms: 1,
                kind: EventKind::MessageCreated,
                body: msg(text),
                signature: vec![],
            };
            e.signature = b.engine.key.sign(&e.signing_bytes().unwrap()).to_vec();
            e
        };
        let before = log(a1, &conv);
        let out = a1
            .engine
            .receive_batch(b.dev(), &[forge(conv, "I was here")])
            .unwrap();
        assert!(out.ack.is_empty() && out.inserted == 0);
        assert!(out.rejected[0].1.contains("only its owner"), "{out:?}");
        assert_eq!(log(a1, &conv), before);
        assert_eq!(view(a1, &conv).len(), 1);
        // B's own notes are no conversation of A's.
        let theirs = ConversationId::for_notes(&b.emp);
        let out = a1
            .engine
            .receive_batch(b.dev(), &[forge(theirs, "mine")])
            .unwrap();
        assert!(out.ack.is_empty());
        assert!(!a1
            .store
            .with_conn(|c| conversations::exists(c, &theirs))
            .unwrap());

        // An edit and a deletion made on the second device reach the first. A
        // deleted note leaves no line behind on either.
        a2.engine
            .author(
                conv,
                EventKind::MessageEdited,
                cbor::encode(&MessageEdited {
                    message_id: au.event.id,
                    text: "buy oat milk".into(),
                    mentions: vec![],
                })
                .unwrap(),
            )
            .unwrap();
        flush(a2, a1, true);
        assert_eq!(view(a1, &conv)[0].1.as_deref(), Some("buy oat milk"));
        a2.engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted {
                    message_id: au.event.id,
                })
                .unwrap(),
            )
            .unwrap();
        flush(a2, a1, true);
        assert!(view(a1, &conv).is_empty() && view(a2, &conv).is_empty());
        assert_eq!(log(a1, &conv), log(a2, &conv));
        assert_eq!(a1.engine.pending_count() + a2.engine.pending_count(), 0);
        // Nothing of any of it is on B.
        assert!(!b
            .store
            .with_conn(|c| conversations::exists(c, &conv))
            .unwrap());
    }

    /// A device that has not opened its notes yet still takes nothing into them
    /// from another employee, and does not get a notes conversation that way.
    #[test]
    fn a_forged_first_note_does_not_create_the_conversation() {
        let n = network(&["QT-A", "QT-B"]);
        let (a, b) = (&n[0], &n[1]);
        let conv = ConversationId::for_notes(&a.emp);
        let mut e = Event {
            id: EventId::new(),
            conversation_id: conv,
            author_device: b.dev(),
            author_employee: b.emp.clone(),
            seq: 1,
            lamport: 1,
            created_ms: 1,
            kind: EventKind::MessageCreated,
            body: msg("first"),
            signature: vec![],
        };
        e.signature = b.engine.key.sign(&e.signing_bytes().unwrap()).to_vec();
        let out = a.engine.receive_batch(b.dev(), &[e]).unwrap();
        assert!(out.ack.is_empty());
        assert!(out.rejected[0].1.contains("only its owner"), "{out:?}");
        assert!(!a
            .store
            .with_conn(|c| conversations::exists(c, &conv))
            .unwrap());
        // A device with a tampered member table still sends notes nowhere else.
        let conv = a.engine.ensure_notes().unwrap();
        a.store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms) VALUES (?1, 'QT-B', 'member', 0, 1)",
                    params![conv],
                )?;
                Ok(())
            })
            .unwrap();
        let au = a
            .engine
            .author(conv, EventKind::MessageCreated, msg("private"))
            .unwrap();
        assert!(au.targets.is_empty());
        assert_eq!(a.engine.pending_count(), 0);
        let offer = a.engine.offer(b.dev()).unwrap().unwrap();
        assert!(offer
            .conversations
            .iter()
            .all(|c| c.conversation_id != conv));
    }

    /* ----------------------------------------------- file responses (H6) */

    fn file_message(n: &Node, conv: ConversationId, file: &qtonz_proto::ContentHash) -> Authored {
        n.engine
            .author(
                conv,
                EventKind::MessageCreated,
                cbor::encode(&MessageCreated {
                    text: String::new(),
                    mentions: vec![],
                    reply_to: None,
                    attachments: vec![AttachmentMeta {
                        id: *file,
                        name: "plan.pdf".into(),
                        size: 10,
                        mime: "application/pdf".into(),
                        width: None,
                        height: None,
                        thumb: vec![],
                    }],
                    forwarded_from: None,
                })
                .unwrap(),
            )
            .unwrap()
    }

    fn answer(
        n: &Node,
        conv: ConversationId,
        message: EventId,
        file: &qtonz_proto::ContentHash,
        status: qtonz_proto::events::FileResponseStatus,
    ) -> Result<Authored, SyncError> {
        n.engine.author(
            conv,
            EventKind::FileResponse,
            cbor::encode(&qtonz_proto::events::FileResponse {
                message_id: message,
                attachment_id: *file,
                status,
            })
            .unwrap(),
        )
    }

    fn answers(
        n: &Node,
        message: &EventId,
        file: &qtonz_proto::ContentHash,
    ) -> Vec<(String, String)> {
        n.store
            .with_conn(|c| qtonz_store::repo::attachments::responses(c, file, message))
            .unwrap()
            .into_iter()
            .map(|r| (r.employee_id, r.status))
            .collect()
    }

    #[test]
    fn a_file_response_reaches_the_sender_and_only_a_recipients_counts() {
        use qtonz_proto::events::{FileResponse, FileResponseStatus as S};
        let n = network(&["QT-A", "QT-B", "QT-C"]);
        let (a, b, c) = (&n[0], &n[1], &n[2]);
        let conv = a.engine.ensure_dm(&b.emp).unwrap();
        let file = qtonz_proto::ContentHash::digest(b"the plan");
        let sent = file_message(a, conv, &file);
        let message = sent.event.id;
        flush(a, b, true);
        assert_eq!(unread_of(b, &conv), 1);
        assert_eq!(unread_of(a, &conv), 0);

        // The sender has the file: there is nothing for them to answer.
        assert!(answer(a, conv, message, &file, S::Accepted).is_err());
        // A file the message does not carry, and a message that does not exist.
        let other = qtonz_proto::ContentHash::digest(b"something else");
        assert!(answer(b, conv, message, &other, S::Accepted).is_err());
        assert!(answer(b, conv, EventId::new(), &file, S::Accepted).is_err());
        let before = log(b, &conv);

        // B accepts: A learns it, as an answer and not as a message.
        let accepted = answer(b, conv, message, &file, S::Accepted).unwrap();
        assert_eq!(accepted.targets, vec![a.dev()]);
        let out = a
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&accepted.event))
            .unwrap();
        a.engine.on_ack(b.dev(), &out.ack).unwrap();
        assert_eq!(out.file_responses, vec![accepted.event.id]);
        assert_eq!((out.new_messages, out.notifications), (0, 0));
        assert_eq!(unread_of(a, &conv), 0, "an answer is never unread");
        assert_eq!(
            answers(a, &message, &file),
            vec![("QT-B".into(), "accepted".into())]
        );
        assert_eq!(texts(a, &conv).len(), 1, "and never a message");
        // Brought again, it is not news a second time.
        let again = a
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&accepted.event))
            .unwrap();
        assert!(again.file_responses.is_empty());

        // Declined, then accepted and received: the later answer stands, in
        // whichever order the two arrive.
        let declined = answer(b, conv, message, &file, S::Declined).unwrap();
        let completed = answer(b, conv, message, &file, S::Completed).unwrap();
        a.engine
            .receive_batch(b.dev(), std::slice::from_ref(&completed.event))
            .unwrap();
        a.engine
            .receive_batch(b.dev(), std::slice::from_ref(&declined.event))
            .unwrap();
        assert_eq!(
            answers(a, &message, &file),
            vec![("QT-B".into(), "completed".into())]
        );
        assert_eq!(
            answers(b, &message, &file),
            vec![("QT-B".into(), "completed".into())]
        );
        assert_eq!(log(a, &conv), log(b, &conv));
        assert_eq!(log(b, &conv).len(), before.len() + 3);

        // C is in the directory but not in this conversation. Its device writes the
        // conversation into its own database and signs an answer properly: A takes
        // nothing of it, whoever hands it over.
        c.store
            .with_tx(|tx| conversations::ensure_dm(tx, &conv, "QT-A", "QT-C", 1))
            .unwrap();
        c.engine
            .receive_batch(a.dev(), std::slice::from_ref(&sent.event))
            .unwrap();
        let forged = answer(c, conv, message, &file, S::Declined).unwrap();
        let held = log(a, &conv);
        for from in [c.dev(), b.dev()] {
            let out = a
                .engine
                .receive_batch(from, std::slice::from_ref(&forged.event))
                .unwrap();
            assert_eq!(
                (out.inserted, out.rejected.len()),
                (0, 1),
                "{:?}",
                out.rejected
            );
            assert!(out.file_responses.is_empty());
        }
        assert_eq!(log(a, &conv), held);
        assert_eq!(
            answers(a, &message, &file),
            vec![("QT-B".into(), "completed".into())]
        );

        // B's own device skips its checks and signs an answer about a file the
        // message does not carry: A stores the event and does not apply it.
        let mut bad = completed.event.clone();
        bad.id = EventId::new();
        bad.seq += 1;
        bad.lamport += 1;
        bad.body = cbor::encode(&FileResponse {
            message_id: message,
            attachment_id: other,
            status: S::Failed,
        })
        .unwrap();
        bad.signature = b.engine.key.sign(&bad.signing_bytes().unwrap()).to_vec();
        let out = a
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&bad))
            .unwrap();
        assert_eq!(out.inserted, 1);
        assert!(out.file_responses.is_empty());
        let state: i64 = a
            .store
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT applied FROM events WHERE id = ?1",
                    params![bad.id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(state, ev::REJECTED);
        assert_eq!(
            answers(a, &message, &file),
            vec![("QT-B".into(), "completed".into())]
        );

        // The message deleted for everyone: its answers go, and a late one adds none.
        let late = answer(b, conv, message, &file, S::Failed).unwrap();
        a.engine
            .author(
                conv,
                EventKind::MessageDeleted,
                cbor::encode(&MessageDeleted {
                    message_id: message,
                })
                .unwrap(),
            )
            .unwrap();
        assert!(answers(a, &message, &file).is_empty());
        a.engine
            .receive_batch(b.dev(), std::slice::from_ref(&late.event))
            .unwrap();
        assert!(answers(a, &message, &file).is_empty());
    }

    #[test]
    fn file_responses_in_a_group_follow_membership_and_a_rebuild() {
        use qtonz_proto::events::FileResponseStatus as S;
        let n = network(&["QT-A", "QT-B", "QT-C", "QT-D"]);
        let (a, b, c, d) = (&n[0], &n[1], &n[2], &n[3]);
        let conv = group(a, &[b, c], false);
        flush(a, b, true);
        flush(a, c, true);
        let file = qtonz_proto::ContentHash::digest(b"minutes");
        let sent = file_message(a, conv, &file);
        let message = sent.event.id;
        flush(a, b, true);
        flush(a, c, true);

        // Each member answers for themselves; everybody learns both answers.
        let by_b = answer(b, conv, message, &file, S::Completed).unwrap();
        let by_c = answer(c, conv, message, &file, S::Declined).unwrap();
        assert!(by_b.targets.contains(&a.dev()) && by_b.targets.contains(&c.dev()));
        for (from, x) in [(b, a), (b, c), (c, a), (c, b)] {
            flush(from, x, true);
        }
        let want: Vec<(String, String)> = vec![
            ("QT-B".into(), "completed".into()),
            ("QT-C".into(), "declined".into()),
        ];
        for x in [a, b, c] {
            let mut got = answers(x, &message, &file);
            got.sort();
            assert_eq!(got, want);
            assert_eq!(texts(x, &conv).len(), 1);
        }
        assert_eq!(unread_of(a, &conv), 0);

        // D is not in the group. An answer signed by D's device is stored (a group
        // decides membership when it applies) and counts for nothing.
        let mut forged = by_b.event.clone();
        forged.id = EventId::new();
        forged.author_device = d.dev();
        forged.author_employee = d.emp.clone();
        forged.seq = 1;
        forged.lamport += 5;
        forged.signature = d.engine.key.sign(&forged.signing_bytes().unwrap()).to_vec();
        let out = a
            .engine
            .receive_batch(b.dev(), std::slice::from_ref(&forged))
            .unwrap();
        assert!(out.file_responses.is_empty());
        let mut got = answers(a, &message, &file);
        got.sort();
        assert_eq!(got, want);

        // The view rebuilt from the log gives the same answers.
        a.store
            .with_tx(|tx| {
                let r: Result<(), SyncError> = (|| {
                    let local = messages::wipe_view(tx, &conv)?;
                    assert!(
                        qtonz_store::repo::attachments::responses(tx, &file, &message)?.is_empty()
                    );
                    ev::reset_content(tx, &conv)?;
                    let stats = apply_pending(tx, &conv, Some("QT-A"), 1)?;
                    assert_eq!(stats.file_responses.len(), 2);
                    messages::restore_local(tx, &local)?;
                    Ok(())
                })();
                r.map_err(Into::into)
            })
            .unwrap();
        let mut got = answers(a, &message, &file);
        got.sort();
        assert_eq!(got, want);

        // C is removed. C's own device no longer writes an answer, and one signed
        // by it all the same, after the removal, does not count.
        a.engine
            .author(
                conv,
                EventKind::MemberRemoved,
                cbor::encode(&MemberChange {
                    employee_id: c.emp.clone(),
                    by: a.emp.clone(),
                })
                .unwrap(),
            )
            .unwrap();
        flush(a, c, true);
        assert!(answer(c, conv, message, &file, S::Completed).is_err());
        let mut late = by_c.event.clone();
        late.id = EventId::new();
        late.seq += 1;
        late.lamport += 10;
        late.body = cbor::encode(&qtonz_proto::events::FileResponse {
            message_id: message,
            attachment_id: file,
            status: S::Completed,
        })
        .unwrap();
        late.signature = c.engine.key.sign(&late.signing_bytes().unwrap()).to_vec();
        a.engine
            .receive_batch(c.dev(), std::slice::from_ref(&late))
            .unwrap();
        let mut got = answers(a, &message, &file);
        got.sort();
        assert_eq!(got, want);
    }
}
