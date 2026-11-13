//! The synchronization engine. See the crate documentation for the overall flow.

use crate::apply::{apply_pending, note_lamport};
use crate::error::SyncError;
use qtonz_identity::device_key::verify_signature;
use qtonz_identity::DeviceKey;
use qtonz_proto::consts::MAX_EVENTS_PER_FRAME;
use qtonz_proto::events::{Event, EventKind};
use qtonz_proto::sync::{
    ConversationFrontier, EventsBatch, FrontierEntry, MissingRange, SyncOffer,
};
use qtonz_proto::{ConversationId, DeviceId, EmployeeId, EventId};
use qtonz_store::repo::events::InsertOutcome;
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
                if !conversations::is_member(tx, &conv, me.as_str())? {
                    return Err(SyncError::NotMember);
                }
                let now = now_ms();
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
                let targets: Vec<DeviceId> = conversations::member_devices(tx, &conv)?
                    .into_iter()
                    .filter(|d| *d != ours)
                    .collect();
                for t in &targets {
                    sync_queue::enqueue(tx, &e.id, t, now)?;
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
                for conv in &touched {
                    out.new_messages += apply_pending(tx, conv, me.as_ref().map(|m| m.as_str()), now)?.new_messages;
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
        let me = self.me();
        let out = self.store.with_conn(|c| {
            let Some(peer_emp) = employee_of(c, &peer)? else {
                return Ok(None);
            };
            let mut conversations_out = Vec::new();
            for conv in shared_conversations(c, &peer_emp, me.as_ref())? {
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
            Ok(Some(SyncOffer {
                conversations: conversations_out,
            }))
        })?;
        Ok(out)
    }

    /// The peer told us what it holds: compute what it lacks, drop queue rows it no
    /// longer needs, and fast-forward our own sequence counters if the peer has seen
    /// more of our events than we remember (restore from an old backup).
    pub fn on_offer(
        &self,
        from: DeviceId,
        offer: &SyncOffer,
    ) -> Result<Vec<EventsBatch>, SyncError> {
        let me = self.me();
        let ours = self.key.device_id();
        let out = self.store.with_tx(|tx| {
            let r: Result<Vec<EventsBatch>, SyncError> = (|| {
                let Some(from_emp) = employee_of(tx, &from)? else {
                    return Ok(vec![]);
                };
                let theirs: HashMap<ConversationId, &ConversationFrontier> = offer
                    .conversations
                    .iter()
                    .map(|c| (c.conversation_id, c))
                    .collect();
                let mut to_send: Vec<Event> = Vec::new();
                for conv in shared_conversations(tx, &from_emp, me.as_ref())? {
                    let their = theirs.get(&conv);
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
                        for f in &t.frontier {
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
                    for f in ev::frontier(tx, &conv)? {
                        let max = their_max(&f.author_device);
                        let missing = their_missing(&f.author_device);
                        let beyond = missing.iter().map(|m| m.1).max().unwrap_or(0).max(max);
                        for e in ev::after(tx, &conv, &f.author_device, max)? {
                            // Above their contiguous prefix they hold everything that
                            // is not inside one of their reported gaps, up to `beyond`.
                            if e.seq > beyond
                                || missing.iter().any(|(a, b)| e.seq >= *a && e.seq <= *b)
                            {
                                to_send.push(e);
                            }
                        }
                    }
                }
                to_send.sort_by_key(|e| (e.conversation_id, e.lamport, e.created_ms, e.id));
                Ok(batches(to_send))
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
                    if author == ours && kind == EventKind::MessageCreated as u16 as i64 {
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
    if me.map(|m| m.as_str() == peer_emp).unwrap_or(false) {
        Ok(conversations::all_ids(conn)?)
    } else {
        Ok(conversations::with_member(conn, peer_emp)?)
    }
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
}
