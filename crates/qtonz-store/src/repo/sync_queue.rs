//! `sync_queue` — store-and-forward: one row per (event, target device), removed on ACK.

use crate::error::StoreError;
use qtonz_proto::events::Event;
use qtonz_proto::{ConversationId, DeviceId, EventId};
use rusqlite::{params, Connection};

pub fn enqueue(
    conn: &Connection,
    event_id: &EventId,
    target: &DeviceId,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO sync_queue (event_id, target_device, enqueued_ms, next_attempt_ms) VALUES (?1, ?2, ?3, 0)",
        params![event_id, target, now_ms],
    )?;
    Ok(())
}

/// Events due for `target`, oldest (by lamport) first. Marks them as attempted so they
/// are not re-sent before `retry_after_ms` unless the device reconnects.
pub fn take_due(
    conn: &Connection,
    target: &DeviceId,
    now_ms: i64,
    retry_after_ms: i64,
    limit: u32,
) -> Result<Vec<Event>, StoreError> {
    let ids: Vec<EventId> = {
        let mut st = conn.prepare(
            "SELECT q.event_id FROM sync_queue q JOIN events e ON e.id = q.event_id
             WHERE q.target_device = ?1 AND q.next_attempt_ms <= ?2
             ORDER BY e.conversation_id, (e.kind BETWEEN 10 AND 15) DESC, e.lamport, e.created_ms, e.id LIMIT ?3",
        )?;
        let rows = st.query_map(params![target, now_ms, limit], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        conn.execute(
            "UPDATE sync_queue SET attempts = attempts + 1, next_attempt_ms = ?3 WHERE event_id = ?1 AND target_device = ?2",
            params![id, target, now_ms + retry_after_ms],
        )?;
        if let Some(e) = super::events::get(conn, &id)? {
            out.push(e);
        }
    }
    Ok(out)
}

/// The device reconnected: everything queued for it is due again.
pub fn reset_attempts(conn: &Connection, target: &DeviceId) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE sync_queue SET next_attempt_ms = 0 WHERE target_device = ?1",
        params![target],
    )?;
    Ok(())
}

pub fn remove(
    conn: &Connection,
    event_id: &EventId,
    target: &DeviceId,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "DELETE FROM sync_queue WHERE event_id = ?1 AND target_device = ?2",
        params![event_id, target],
    )? > 0)
}

/// The target told us it already holds `author`'s events up to `max_seq`.
pub fn remove_held(
    conn: &Connection,
    target: &DeviceId,
    conv: &ConversationId,
    author: &DeviceId,
    max_seq: u64,
) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "DELETE FROM sync_queue WHERE target_device = ?1 AND event_id IN
           (SELECT id FROM events WHERE conversation_id = ?2 AND author_device = ?3 AND seq <= ?4)",
        params![target, conv, author, max_seq as i64],
    )?)
}

pub fn targets_left(conn: &Connection, event_id: &EventId) -> Result<u32, StoreError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM sync_queue WHERE event_id = ?1",
        params![event_id],
        |r| r.get::<_, i64>(0),
    )? as u32)
}

/// Distinct events still waiting for at least one device.
pub fn pending_events(conn: &Connection) -> Result<u32, StoreError> {
    Ok(
        conn.query_row("SELECT COUNT(DISTINCT event_id) FROM sync_queue", [], |r| {
            r.get::<_, i64>(0)
        })? as u32,
    )
}

pub fn drop_target(conn: &Connection, target: &DeviceId) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "DELETE FROM sync_queue WHERE target_device = ?1",
        params![target],
    )?)
}
