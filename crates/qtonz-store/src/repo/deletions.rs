//! Deletion: `hidden_messages` ("delete for me"), `message_deletions` and
//! `deletion_targets` ("delete for everyone" and how far it has got). Migration 0007.

use crate::error::StoreError;
use qtonz_proto::{ConversationId, DeviceId, EventId};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const KIND_AUTHOR: &str = "author";
pub const KIND_GROUP_ADMIN: &str = "group_admin";

/// SQL fragment: the message `m` is not hidden on this device.
pub const NOT_HIDDEN: &str =
    "NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)";

/* ------------------------------------------------------------ for me */

/// Hide a message on this device. Returns its conversation, or `None` if there is no
/// such message here.
pub fn hide(
    conn: &Connection,
    message: &EventId,
    now_ms: i64,
) -> Result<Option<ConversationId>, StoreError> {
    let conv: Option<ConversationId> = conn
        .query_row(
            "SELECT conversation_id FROM messages WHERE message_id = ?1",
            params![message],
            |r| r.get(0),
        )
        .optional()?;
    let Some(conv) = conv else {
        return Ok(None);
    };
    conn.execute(
        "INSERT OR IGNORE INTO hidden_messages (message_id, conversation_id, hidden_ms) VALUES (?1, ?2, ?3)",
        params![message, conv, now_ms],
    )?;
    Ok(Some(conv))
}

pub fn is_hidden(conn: &Connection, message: &EventId) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM hidden_messages WHERE message_id = ?1",
            params![message],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/* ------------------------------------------------------ for everyone */

/// Note that a message was deleted for everyone, by which event and under which rule.
pub fn record(
    conn: &Connection,
    message: &EventId,
    conv: &ConversationId,
    event: &EventId,
    deleted_by: &str,
    kind: &str,
    deleted_ms: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO message_deletions (message_id, conversation_id, event_id, deleted_by, kind, deleted_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![message, conv, event, deleted_by, kind, deleted_ms as i64],
    )?;
    Ok(())
}

/// The device that issued a deletion remembers who it has to reach.
pub fn add_target(
    conn: &Connection,
    event: &EventId,
    device: &DeviceId,
    employee: &str,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO deletion_targets (event_id, device_id, employee_id) VALUES (?1, ?2, ?3)",
        params![event, device, employee],
    )?;
    Ok(())
}

/// `device` acknowledged the deletion event. Returns whether that was news.
pub fn confirm(
    conn: &Connection,
    event: &EventId,
    device: &DeviceId,
    at_ms: i64,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "UPDATE deletion_targets SET confirmed_ms = ?3 WHERE event_id = ?1 AND device_id = ?2 AND confirmed_ms IS NULL",
        params![event, device, at_ms],
    )? > 0)
}

/// `device` showed, in a sync offer, that it holds every event of `author` in `conv`
/// up to sequence number `max_seq`: any deletion among them is confirmed, however it
/// got there. Returns how many were news.
pub fn confirm_held(
    conn: &Connection,
    conv: &ConversationId,
    author: &DeviceId,
    device: &DeviceId,
    max_seq: u64,
    at_ms: i64,
) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "UPDATE deletion_targets SET confirmed_ms = ?5
         WHERE device_id = ?3 AND confirmed_ms IS NULL AND event_id IN (
             SELECT id FROM events WHERE conversation_id = ?1 AND author_device = ?2 AND seq <= ?4)",
        params![conv, author, device, max_seq as i64, at_ms],
    )?)
}

/// A device was revoked: it will never confirm anything.
pub fn drop_device(conn: &Connection, device: &DeviceId) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "DELETE FROM deletion_targets WHERE device_id = ?1",
        params![device],
    )?)
}

/// One device a deletion was sent to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeletionTargetRow {
    #[ts(type = "string")]
    pub device_id: DeviceId,
    pub employee_id: String,
    pub device_name: Option<String>,
    /// When it confirmed; `None`: this device has not been told yet.
    #[ts(type = "number | null")]
    pub confirmed_ms: Option<i64>,
}

/// How far a "delete for everyone" has got, as known to this device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeletionRow {
    #[ts(type = "string")]
    pub message_id: EventId,
    #[ts(type = "string")]
    pub conversation_id: ConversationId,
    pub deleted_by: String,
    /// `author` | `group_admin`
    pub kind: String,
    #[ts(type = "number")]
    pub deleted_ms: i64,
    /// Empty unless the deletion was issued on this device.
    pub targets: Vec<DeletionTargetRow>,
}

pub fn status(conn: &Connection, message: &EventId) -> Result<Option<DeletionRow>, StoreError> {
    let head: Option<(ConversationId, EventId, String, String, i64)> = conn
        .query_row(
            "SELECT conversation_id, event_id, deleted_by, kind, deleted_ms FROM message_deletions WHERE message_id = ?1",
            params![message],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((conversation_id, event, deleted_by, kind, deleted_ms)) = head else {
        return Ok(None);
    };
    let mut st = conn.prepare(
        "SELECT t.device_id, t.employee_id, d.device_name, t.confirmed_ms FROM deletion_targets t
         LEFT JOIN devices d ON d.device_id = t.device_id
         WHERE t.event_id = ?1 ORDER BY t.employee_id, d.device_name",
    )?;
    let targets = st
        .query_map(params![event], |r| {
            Ok(DeletionTargetRow {
                device_id: r.get(0)?,
                employee_id: r.get(1)?,
                device_name: r.get(2)?,
                confirmed_ms: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(Some(DeletionRow {
        message_id: *message,
        conversation_id,
        deleted_by,
        kind,
        deleted_ms,
        targets,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn targets_confirm_once_and_status_lists_them() {
        let s = Store::open_in_memory().unwrap();
        s.with_tx(|c| {
            let (conv, msg, ev) = (ConversationId::new(), EventId::new(), EventId::new());
            let (d1, d2) = (DeviceId::digest(b"1"), DeviceId::digest(b"2"));
            assert!(status(c, &msg)?.is_none());
            record(c, &msg, &conv, &ev, "QT-A", KIND_AUTHOR, 100)?;
            record(
                c,
                &msg,
                &conv,
                &EventId::new(),
                "QT-Z",
                KIND_GROUP_ADMIN,
                200,
            )?;
            let st = status(c, &msg)?.unwrap();
            assert_eq!(
                (st.deleted_by.as_str(), st.kind.as_str()),
                ("QT-A", "author"),
                "first one stands"
            );
            assert!(st.targets.is_empty(), "not issued here");

            add_target(c, &ev, &d1, "QT-B")?;
            add_target(c, &ev, &d2, "QT-C")?;
            add_target(c, &ev, &d2, "QT-C")?;
            assert!(confirm(c, &ev, &d1, 300)?);
            assert!(!confirm(c, &ev, &d1, 400)?, "the first confirmation stands");
            assert!(!confirm(c, &ev, &DeviceId::digest(b"stranger"), 400)?);
            let st = status(c, &msg)?.unwrap();
            assert_eq!(st.targets.len(), 2);
            assert_eq!(st.targets[0].confirmed_ms, Some(300));
            assert_eq!(st.targets[1].confirmed_ms, None);
            assert_eq!(drop_device(c, &d2)?, 1);
            assert_eq!(status(c, &msg)?.unwrap().targets.len(), 1);
            Ok(())
        })
        .unwrap();
    }
}
