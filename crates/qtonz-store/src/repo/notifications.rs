//! `notifications`: this device's own record of things its employee should hear
//! about. Written so far for one kind, `reaction` (migration 0006).

use crate::error::StoreError;
use qtonz_proto::{ConversationId, EventId};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const KIND_REACTION: &str = "reaction";

/// Bring the notification about `actor`'s reaction to a message of this employee in
/// line with the reaction that is in force (`emoji`, given at `ts_ms`).
///
/// A person has one reaction on a message, so there is one notification per person
/// and message. If there is one already it is made to show `emoji` and nothing is
/// announced again, whether it was read or not: replacing a thumbs-up by a heart is
/// the same piece of news, corrected. (Rows from before that rule, one per emoji,
/// are folded into the oldest.) Without one, a notification is created if `create`
/// says that there is something new to tell.
///
/// Returns whether a notification was created.
#[allow(clippy::too_many_arguments)]
pub fn record_reaction(
    conn: &Connection,
    conv: &ConversationId,
    message: &EventId,
    actor: &str,
    emoji: &str,
    ts_ms: i64,
    already_read: bool,
    create: bool,
) -> Result<bool, StoreError> {
    let existing: Option<i64> = conn.query_row(
        "SELECT MIN(id) FROM notifications WHERE kind = 'reaction' AND message_id = ?1 AND actor = ?2",
        params![message, actor],
        |r| r.get(0),
    )?;
    if let Some(id) = existing {
        conn.execute(
            "DELETE FROM notifications WHERE kind = 'reaction' AND message_id = ?1 AND actor = ?2 AND id != ?3",
            params![message, actor, id],
        )?;
        conn.execute(
            "UPDATE notifications SET emoji = ?2, ts_ms = ?3 WHERE id = ?1 AND emoji IS NOT ?2",
            params![id, emoji, ts_ms],
        )?;
        return Ok(false);
    }
    if !create {
        return Ok(false);
    }
    let key = format!("reaction:{message}:{actor}");
    Ok(conn.execute(
        "INSERT OR IGNORE INTO notifications (ts_ms, kind, conversation_id, message_id, title, body, is_read, actor, emoji, dedupe_key)
         VALUES (?1, 'reaction', ?2, ?3, '', NULL, ?4, ?5, ?6, ?7)",
        params![ts_ms, conv, message, already_read as i64, actor, emoji, key],
    )? > 0)
}

/// The id of the newest notification (0 if there is none): a mark from which to
/// count what a step added.
pub fn last_id(conn: &Connection) -> Result<i64, StoreError> {
    Ok(
        conn.query_row("SELECT COALESCE(MAX(id), 0) FROM notifications", [], |r| {
            r.get(0)
        })?,
    )
}

/// Close a step that started at `mark`: a reaction notification created in it whose
/// person has, by the end of the same step, no reaction left on that message is
/// dropped (the employee would be told about something that is no longer there).
/// Returns the number of notifications the step leaves behind.
pub fn settle_since(conn: &Connection, mark: i64) -> Result<usize, StoreError> {
    conn.execute(
        "DELETE FROM notifications WHERE id > ?1 AND kind = 'reaction' AND NOT EXISTS (
             SELECT 1 FROM reactions r
             WHERE r.message_id = notifications.message_id AND r.employee_id = notifications.actor
               AND r.removed = 0)",
        params![mark],
    )?;
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM notifications WHERE id > ?1",
        params![mark],
        |r| r.get::<_, i64>(0),
    )? as usize)
}

/// Every notification on this device, read or not.
pub fn total(conn: &Connection) -> Result<i64, StoreError> {
    Ok(conn.query_row("SELECT COUNT(*) FROM notifications", [], |r| r.get(0))?)
}

pub fn unread_count(conn: &Connection) -> Result<u32, StoreError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM notifications WHERE is_read = 0",
        [],
        |r| r.get::<_, i64>(0),
    )? as u32)
}

/// Mark one notification, or all of them, as read. Returns how many changed.
pub fn mark_read(conn: &Connection, id: Option<i64>) -> Result<usize, StoreError> {
    Ok(match id {
        Some(id) => conn.execute(
            "UPDATE notifications SET is_read = 1 WHERE id = ?1 AND is_read = 0",
            params![id],
        )?,
        None => conn.execute("UPDATE notifications SET is_read = 1 WHERE is_read = 0", [])?,
    })
}

/// A notification with what is needed to show it and to go to what it is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NotificationRow {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub ts_ms: i64,
    /// `reaction`
    pub kind: String,
    #[ts(type = "string | null")]
    pub conversation_id: Option<ConversationId>,
    #[ts(type = "string | null")]
    pub message_id: Option<EventId>,
    /// Employee who did it.
    pub actor: Option<String>,
    pub emoji: Option<String>,
    pub is_read: bool,
    /// Kind and stored title of the conversation, if it is still on this device.
    pub conversation_kind: Option<String>,
    pub conversation_title: Option<String>,
    /// Current text of the message; `None` if it was deleted or is gone.
    pub message_text: Option<String>,
    pub message_deleted: bool,
    /// The message carries files.
    pub message_has_files: bool,
    /// The message was removed from this computer (deleted "for me", its chat
    /// deleted here, or a broadcast cleared): there is nothing to go to.
    pub message_hidden: bool,
}

/// Newest first.
pub fn list(conn: &Connection, limit: u32) -> Result<Vec<NotificationRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT n.id, n.ts_ms, n.kind, n.conversation_id, n.message_id, n.actor, n.emoji, n.is_read,
                c.kind, c.title, m.text, m.deleted_ms IS NOT NULL, COALESCE(m.has_attachments, 0),
                EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = n.message_id)
         FROM notifications n
         LEFT JOIN conversations c ON c.conversation_id = n.conversation_id
         LEFT JOIN messages m ON m.message_id = n.message_id
         ORDER BY n.ts_ms DESC, n.id DESC LIMIT ?1",
    )?;
    let rows = st.query_map(params![limit], |r| {
        Ok(NotificationRow {
            id: r.get(0)?,
            ts_ms: r.get(1)?,
            kind: r.get(2)?,
            conversation_id: r.get(3)?,
            message_id: r.get(4)?,
            actor: r.get(5)?,
            emoji: r.get(6)?,
            is_read: r.get::<_, i64>(7)? != 0,
            conversation_kind: r.get(8)?,
            conversation_title: r.get(9)?,
            message_text: r.get(10)?,
            message_deleted: r.get::<_, Option<i64>>(11)?.unwrap_or(0) != 0,
            message_has_files: r.get::<_, i64>(12)? != 0,
            message_hidden: r.get::<_, i64>(13)? != 0,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn a_reaction_notifies_once_per_person_and_read_state_is_kept() {
        let s = Store::open_in_memory().unwrap();
        s.with_tx(|c| {
            let conv = ConversationId::new();
            let msg = EventId::new();
            assert!(record_reaction(
                c, &conv, &msg, "QT-B", "👍", 100, false, true
            )?);
            assert!(
                !record_reaction(c, &conv, &msg, "QT-B", "👍", 200, false, true)?,
                "same reaction"
            );
            // Another emoji of the same person replaces what the notification
            // shows: no second one, and what was unread stays unread.
            assert!(!record_reaction(
                c, &conv, &msg, "QT-B", "🔥", 300, false, true
            )?);
            let all = list(c, 10)?;
            assert_eq!(all.len(), 1);
            assert_eq!(
                (all[0].emoji.as_deref(), all[0].ts_ms, all[0].is_read),
                (Some("🔥"), 300, false)
            );
            assert!(
                record_reaction(c, &conv, &msg, "QT-C", "👍", 400, false, true)?,
                "another person"
            );
            // Nothing to create when the caller has nothing new to tell.
            assert!(!record_reaction(
                c, &conv, &msg, "QT-D", "👍", 450, false, false
            )?);
            assert!(record_reaction(
                c,
                &conv,
                &EventId::new(),
                "QT-B",
                "👍",
                50,
                true,
                true
            )?);
            assert_eq!((total(c)?, unread_count(c)?), (3, 2));
            let all = list(c, 10)?;
            assert_eq!(all[0].actor.as_deref(), Some("QT-C"), "newest first");
            assert_eq!(all[0].emoji.as_deref(), Some("👍"));
            assert!(all[2].is_read);
            // The conversation and the message are not on this device: still listed.
            assert!(all[0].conversation_kind.is_none() && all[0].message_text.is_none());
            assert!(!all[0].message_hidden);

            assert_eq!(mark_read(c, Some(all[0].id))?, 1);
            assert_eq!(mark_read(c, Some(all[0].id))?, 0);
            assert_eq!(unread_count(c)?, 1);
            // Reading it and then seeing the same reaction again, or another emoji
            // in its place, does not bring it back.
            assert!(!record_reaction(
                c, &conv, &msg, "QT-C", "👍", 900, false, true
            )?);
            assert!(!record_reaction(
                c, &conv, &msg, "QT-C", "❤️", 950, false, true
            )?);
            assert_eq!(unread_count(c)?, 1);
            assert_eq!(list(c, 10)?[0].emoji.as_deref(), Some("❤️"));
            assert_eq!(mark_read(c, None)?, 1);
            assert_eq!(unread_count(c)?, 0);
            assert_eq!(list(c, 2)?.len(), 2);

            // Rows from before the rule, one per emoji of the same person, are
            // folded into the oldest when the reaction is next looked at.
            let old = EventId::new();
            for (emoji, key) in [("👍", "k1"), ("🎉", "k2")] {
                c.execute(
                    "INSERT INTO notifications (ts_ms, kind, conversation_id, message_id, title, is_read, actor, emoji, dedupe_key)
                     VALUES (10, 'reaction', ?1, ?2, '', 0, 'QT-B', ?3, ?4)",
                    params![conv, old, emoji, key],
                )?;
            }
            assert_eq!(total(c)?, 5);
            assert!(!record_reaction(
                c, &conv, &old, "QT-B", "🎉", 20, false, true
            )?);
            assert_eq!(total(c)?, 4);
            Ok(())
        })
        .unwrap();
    }
}
