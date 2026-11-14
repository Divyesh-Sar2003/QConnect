//! `events`, `sync_frontier`, `author_counters` — the event log (source of truth).

use crate::error::StoreError;
use qtonz_proto::events::{Event, EventKind};
use qtonz_proto::{ConversationId, DeviceId, EventId};
use rusqlite::{params, Connection, OptionalExtension};

/// `events.applied` states.
pub const UNAPPLIED: i64 = 0;
pub const APPLIED: i64 = 1;
/// Stored (keeps the sequence contiguous) but refused by the authorization rules.
pub const REJECTED: i64 = 2;

#[derive(Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    Inserted,
    /// Same (conversation, author device, seq) and same id: already stored.
    Duplicate,
    /// Same (conversation, author device, seq) but a different id: forked history.
    SeqConflict,
}

const COLS: &str = "id, conversation_id, author_device, author_employee, seq, lamport, created_ms, kind, body, signature";

fn row_to_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    let kind: i64 = r.get(7)?;
    Ok(Event {
        id: r.get(0)?,
        conversation_id: r.get(1)?,
        author_device: r.get(2)?,
        author_employee: r.get(3)?,
        seq: r.get::<_, i64>(4)? as u64,
        lamport: r.get::<_, i64>(5)? as u64,
        created_ms: r.get::<_, i64>(6)? as u64,
        kind: EventKind::from_u16(kind as u16).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Integer,
                "unknown event kind".into(),
            )
        })?,
        body: r.get(8)?,
        signature: r.get(9)?,
    })
}

/// Insert an event (unapplied) and advance the contiguous frontier.
pub fn insert(
    conn: &Connection,
    e: &Event,
    received_ms: i64,
    received_from: Option<&DeviceId>,
) -> Result<InsertOutcome, StoreError> {
    let existing: Option<EventId> = conn
        .query_row(
            "SELECT id FROM events WHERE conversation_id = ?1 AND author_device = ?2 AND seq = ?3",
            params![e.conversation_id, e.author_device, e.seq as i64],
            |r| r.get(0),
        )
        .optional()?;
    match existing {
        Some(id) if id == e.id => return Ok(InsertOutcome::Duplicate),
        Some(_) => return Ok(InsertOutcome::SeqConflict),
        None => {}
    }
    // The same id under another (device, seq) would violate the primary key.
    let by_id: Option<i64> = conn
        .query_row("SELECT 1 FROM events WHERE id = ?1", params![e.id], |r| {
            r.get(0)
        })
        .optional()?;
    if by_id.is_some() {
        return Ok(InsertOutcome::SeqConflict);
    }
    conn.execute(
        &format!("INSERT INTO events ({COLS}, received_ms, received_from, applied) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0)"),
        params![
            e.id,
            e.conversation_id,
            e.author_device,
            e.author_employee,
            e.seq as i64,
            e.lamport as i64,
            e.created_ms as i64,
            e.kind as u16 as i64,
            e.body,
            e.signature,
            received_ms,
            received_from
        ],
    )?;
    advance_frontier(conn, &e.conversation_id, &e.author_device, received_ms)?;
    Ok(InsertOutcome::Inserted)
}

fn advance_frontier(
    conn: &Connection,
    conv: &ConversationId,
    dev: &DeviceId,
    now_ms: i64,
) -> Result<(), StoreError> {
    let mut max = max_contiguous(conn, conv, dev)?;
    let mut st = conn.prepare("SELECT seq FROM events WHERE conversation_id = ?1 AND author_device = ?2 AND seq > ?3 ORDER BY seq")?;
    let seqs = st.query_map(params![conv, dev, max as i64], |r| r.get::<_, i64>(0))?;
    for s in seqs {
        let s = s? as u64;
        if s == max + 1 {
            max = s;
        } else {
            break;
        }
    }
    conn.execute(
        "INSERT INTO sync_frontier (conversation_id, author_device, max_contiguous_seq, updated_ms) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(conversation_id, author_device) DO UPDATE SET max_contiguous_seq = excluded.max_contiguous_seq, updated_ms = excluded.updated_ms",
        params![conv, dev, max as i64, now_ms],
    )?;
    Ok(())
}

pub fn max_contiguous(
    conn: &Connection,
    conv: &ConversationId,
    dev: &DeviceId,
) -> Result<u64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT max_contiguous_seq FROM sync_frontier WHERE conversation_id = ?1 AND author_device = ?2",
            params![conv, dev],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0) as u64)
}

/// One author device's state in a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frontier {
    pub author_device: DeviceId,
    pub max_contiguous: u64,
    /// Inclusive gaps between `max_contiguous` and the highest sequence held.
    pub missing: Vec<(u64, u64)>,
    pub highest: u64,
}

pub fn frontier(conn: &Connection, conv: &ConversationId) -> Result<Vec<Frontier>, StoreError> {
    let devices: Vec<DeviceId> = {
        let mut st =
            conn.prepare("SELECT DISTINCT author_device FROM events WHERE conversation_id = ?1")?;
        let rows = st.query_map(params![conv], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut out = Vec::new();
    for dev in devices {
        let max = max_contiguous(conn, conv, &dev)?;
        let mut st = conn.prepare("SELECT seq FROM events WHERE conversation_id = ?1 AND author_device = ?2 AND seq > ?3 ORDER BY seq")?;
        let seqs: Vec<u64> = st
            .query_map(params![conv, dev, max as i64], |r| r.get::<_, i64>(0))?
            .map(|s| s.map(|v| v as u64))
            .collect::<Result<_, _>>()?;
        let mut missing = Vec::new();
        let mut expect = max + 1;
        for s in &seqs {
            if *s > expect {
                missing.push((expect, *s - 1));
            }
            expect = *s + 1;
        }
        out.push(Frontier {
            author_device: dev,
            max_contiguous: max,
            missing,
            highest: seqs.last().copied().unwrap_or(max),
        });
    }
    Ok(out)
}

/// Events of one author device with `seq > after`, oldest first.
pub fn after(
    conn: &Connection,
    conv: &ConversationId,
    dev: &DeviceId,
    after: u64,
) -> Result<Vec<Event>, StoreError> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM events WHERE conversation_id = ?1 AND author_device = ?2 AND seq > ?3 ORDER BY seq"))?;
    let rows = st.query_map(params![conv, dev, after as i64], row_to_event)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: &EventId) -> Result<Option<Event>, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM events WHERE id = ?1"),
            params![id],
            row_to_event,
        )
        .optional()?)
}

/// Unapplied events of a conversation in display order.
pub fn unapplied(conn: &Connection, conv: &ConversationId) -> Result<Vec<Event>, StoreError> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM events WHERE conversation_id = ?1 AND applied = 0 ORDER BY lamport, created_ms, id"))?;
    let rows = st.query_map(params![conv], row_to_event)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn set_applied(conn: &Connection, id: &EventId, state: i64) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE events SET applied = ?2 WHERE id = ?1",
        params![id, state],
    )?;
    Ok(())
}

/// Whole log of a conversation in display order (diagnostics / convergence checks).
pub fn all(conn: &Connection, conv: &ConversationId) -> Result<Vec<Event>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM events WHERE conversation_id = ?1 ORDER BY lamport, created_ms, id"
    ))?;
    let rows = st.query_map(params![conv], row_to_event)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Kinds 10–15: the events that define a group and its membership.
pub const CONTROL_KINDS: &str = "kind BETWEEN 10 AND 15";

/// Every group-control event of a conversation in canonical order, with its
/// current `applied` state.
pub fn control(conn: &Connection, conv: &ConversationId) -> Result<Vec<(Event, i64)>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLS}, applied FROM events WHERE conversation_id = ?1 AND {CONTROL_KINDS} ORDER BY lamport, created_ms, id"
    ))?;
    let rows = st.query_map(params![conv], |r| {
        Ok((row_to_event(r)?, r.get::<_, i64>(10)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Unapplied events that are not group-control events, in display order.
pub fn unapplied_content(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Vec<Event>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM events WHERE conversation_id = ?1 AND applied = 0 AND NOT ({CONTROL_KINDS}) ORDER BY lamport, created_ms, id"
    ))?;
    let rows = st.query_map(params![conv], row_to_event)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Is there any stored content event at or after `lamport`? (Decides whether a
/// membership change can affect events already processed.)
pub fn has_content_from(
    conn: &Connection,
    conv: &ConversationId,
    lamport: u64,
) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT 1 FROM events WHERE conversation_id = ?1 AND lamport >= ?2 AND NOT ({CONTROL_KINDS}) LIMIT 1"),
            params![conv, lamport as i64],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Mark every content event of the conversation as unapplied (before a rebuild).
pub fn reset_content(conn: &Connection, conv: &ConversationId) -> Result<usize, StoreError> {
    Ok(conn.execute(
        &format!(
            "UPDATE events SET applied = 0 WHERE conversation_id = ?1 AND NOT ({CONTROL_KINDS})"
        ),
        params![conv],
    )?)
}

/// Every event of a conversation, group-control events first, then display order.
/// This is the order in which a device that has nothing yet should receive them.
pub fn all_control_first(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Vec<Event>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM events WHERE conversation_id = ?1 ORDER BY ({CONTROL_KINDS}) DESC, lamport, created_ms, id"
    ))?;
    let rows = st.query_map(params![conv], row_to_event)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn count(conn: &Connection) -> Result<u64, StoreError> {
    Ok(conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, i64>(0))? as u64)
}

/// Take the next sequence number for our own events in `conv`.
pub fn take_next_seq(conn: &Connection, conv: &ConversationId) -> Result<u64, StoreError> {
    let next: u64 = conn
        .query_row(
            "SELECT next_seq FROM author_counters WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(1) as u64;
    conn.execute(
        "INSERT INTO author_counters (conversation_id, next_seq) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET next_seq = excluded.next_seq",
        params![conv, (next + 1) as i64],
    )?;
    Ok(next)
}

/// Never author below `min_next` (peers told us they hold our events up to there).
pub fn fast_forward_seq(
    conn: &Connection,
    conv: &ConversationId,
    min_next: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO author_counters (conversation_id, next_seq) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET next_seq = MAX(author_counters.next_seq, excluded.next_seq)",
        params![conv, min_next as i64],
    )?;
    Ok(())
}
