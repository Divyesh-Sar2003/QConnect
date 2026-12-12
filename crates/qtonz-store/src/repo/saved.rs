//! `saved_messages` — this employee's Saved Messages (migration 0013).
//!
//! A snapshot of each saved message: it stays readable when the chat it came from is
//! deleted on this device. Local only; nothing about saving is sent to anyone. Two
//! things follow the original all the same: an edit changes the saved text, and a
//! deletion for everyone removes it (the entry stays, saying that it was deleted).

use crate::error::StoreError;
use qtonz_proto::{ContentHash, ConversationId, EventId};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A file of a saved message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SavedAttachment {
    /// SHA-256 of the file, hex.
    pub attachment_id: String,
    pub name: String,
    #[ts(type = "number")]
    pub size: u64,
    pub mime: String,
    /// The file is on this device now and can be opened from here.
    #[serde(default)]
    pub available: bool,
}

/// One entry of Saved Messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SavedRow {
    /// The message it was saved from.
    #[ts(type = "string")]
    pub message_id: EventId,
    #[ts(type = "string")]
    pub conversation_id: ConversationId,
    /// What the conversation was called when the message was saved: the group or
    /// channel, or the other person of a direct conversation.
    pub conversation_title: String,
    /// `dm` | `group` | `channel` | …
    pub conversation_kind: String,
    pub sender_employee: String,
    /// The sender's name when the message was saved (empty if it was not known).
    pub sender_name: String,
    /// `None` once the message was deleted for everyone.
    pub text: Option<String>,
    #[ts(type = "number")]
    pub created_ms: u64,
    #[ts(type = "number")]
    pub saved_ms: i64,
    /// The original was deleted for everyone after it was saved.
    pub deleted: bool,
    pub attachments: Vec<SavedAttachment>,
    /// The message can still be shown in its conversation on this device: the chat
    /// was not deleted here and the message is not hidden.
    pub can_open: bool,
}

/// Save a message. `me` is this device's employee, to name a direct conversation
/// after the other person. Returns false if there is no such message here or it has
/// been deleted; saving twice changes nothing.
pub fn save(
    conn: &Connection,
    message: &EventId,
    me: Option<&str>,
    now_ms: i64,
) -> Result<bool, StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO saved_messages
           (message_id, conversation_id, conversation_title, conversation_kind, sender_employee, sender_name,
            text, created_ms, saved_ms, attachments)
         SELECT m.message_id, m.conversation_id,
                COALESCE(
                  c.title,
                  (SELECT u.display_name FROM conversation_members cm
                     JOIN users u ON u.employee_id = cm.employee_id
                    WHERE cm.conversation_id = c.conversation_id AND cm.employee_id != ?2 LIMIT 1),
                  'Conversation'),
                c.kind, m.sender_employee,
                COALESCE((SELECT u.display_name FROM users u WHERE u.employee_id = m.sender_employee), ''),
                m.text, m.created_ms, ?3,
                COALESCE(
                  (SELECT json_group_array(json_object(
                            'attachment_id', lower(hex(a.attachment_id)),
                            'name', a.name, 'size', a.size, 'mime', a.mime))
                     FROM attachments a WHERE a.message_id = m.message_id),
                  '[]')
         FROM messages m JOIN conversations c ON c.conversation_id = m.conversation_id
         WHERE m.message_id = ?1 AND m.deleted_ms IS NULL",
        params![message, me, now_ms],
    )?;
    is_saved(conn, message)
}

pub fn is_saved(conn: &Connection, message: &EventId) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM saved_messages WHERE message_id = ?1)",
        params![message],
        |r| r.get(0),
    )?)
}

/// Take a message out of Saved Messages. Returns whether it was there.
pub fn remove(conn: &Connection, message: &EventId) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "DELETE FROM saved_messages WHERE message_id = ?1",
        params![message],
    )? > 0)
}

/// The conversation a saved message came from, if it is saved.
pub fn conversation_of(
    conn: &Connection,
    message: &EventId,
) -> Result<Option<ConversationId>, StoreError> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT conversation_id FROM saved_messages WHERE message_id = ?1",
            params![message],
            |r| r.get(0),
        )
        .optional()?)
}

/// The original was edited: the saved copy reads as the message does.
pub fn on_edited(conn: &Connection, message: &EventId, text: &str) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE saved_messages SET text = ?2 WHERE message_id = ?1 AND deleted = 0",
        params![message, text],
    )?;
    Ok(())
}

/// The original was deleted for everyone: the saved text and file names go too. The
/// entry stays, so that the reader sees what happened to it.
pub fn on_deleted(conn: &Connection, message: &EventId) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE saved_messages SET text = NULL, attachments = '[]', deleted = 1 WHERE message_id = ?1",
        params![message],
    )?;
    Ok(())
}

/// Saved messages, the most recently saved first.
pub fn list(conn: &Connection, limit: u32) -> Result<Vec<SavedRow>, StoreError> {
    let mut st = conn.prepare_cached(
        "SELECT s.message_id, s.conversation_id, s.conversation_title, s.conversation_kind, s.sender_employee,
                s.sender_name, s.text, s.created_ms, s.saved_ms, s.deleted, s.attachments,
                EXISTS (SELECT 1 FROM messages m JOIN conversations c ON c.conversation_id = m.conversation_id
                         WHERE m.message_id = s.message_id AND c.is_archived = 0
                           AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id))
         FROM saved_messages s ORDER BY s.saved_ms DESC, s.created_ms DESC LIMIT ?1",
    )?;
    let mut rows: Vec<SavedRow> = st
        .query_map(params![limit], |r| {
            let files: String = r.get(10)?;
            Ok(SavedRow {
                message_id: r.get(0)?,
                conversation_id: r.get(1)?,
                conversation_title: r.get(2)?,
                conversation_kind: r.get(3)?,
                sender_employee: r.get(4)?,
                sender_name: r.get(5)?,
                text: r.get(6)?,
                created_ms: r.get::<_, i64>(7)? as u64,
                saved_ms: r.get(8)?,
                deleted: r.get::<_, i64>(9)? != 0,
                attachments: serde_json::from_str(&files).unwrap_or_default(),
                can_open: r.get(11)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    // Whether each file is on this device right now.
    let mut here = conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM attachments WHERE attachment_id = ?1 AND message_id = ?2
                         AND state = 'local' AND local_path IS NOT NULL)",
    )?;
    for row in rows.iter_mut() {
        for a in row.attachments.iter_mut() {
            a.available = match ContentHash::from_hex(&a.attachment_id) {
                Ok(id) => here.query_row(params![id, row.message_id], |r| r.get(0))?,
                Err(_) => false,
            };
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::{attachments, conversations, messages};
    use crate::Store;
    use qtonz_proto::{DeviceId, EmployeeId};

    fn message(c: &Connection, conv: &ConversationId, lamport: u64, text: &str) -> EventId {
        let id = EventId::new();
        messages::insert(
            c,
            &messages::NewMessage {
                message_id: &id,
                conversation_id: conv,
                sender_employee: "B",
                sender_device: &DeviceId::digest(b"d"),
                lamport,
                created_ms: 1000 + lamport,
                text,
                mentions_json: "[]",
                reply_to: None,
                has_attachments: false,
                send_state: "stored",
                received_ms: 1,
                forwarded_from: None,
            },
        )
        .unwrap();
        id
    }

    #[test]
    fn a_saved_message_is_a_snapshot_that_follows_edits_and_deletion() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            c.execute(
                "INSERT INTO users (employee_id, display_name, updated_ms) VALUES ('B', 'Bina Shah', 1)",
                [],
            )?;
            let conv = ConversationId::for_dm(&EmployeeId::new("A"), &EmployeeId::new("B"));
            conversations::ensure_dm(c, &conv, "A", "B", 1)?;
            let m = message(c, &conv, 1, "the door code is 4411");
            let file = ContentHash::digest(b"plan");
            attachments::insert(
                c,
                &attachments::NewAttachment {
                    attachment_id: &file,
                    message_id: &m,
                    conversation_id: &conv,
                    name: "plan.pdf",
                    safe_name: "plan.pdf",
                    size: 9,
                    mime: "application/pdf",
                    width: None,
                    height: None,
                    thumb: &[],
                    own: false,
                },
            )?;
            assert!(save(c, &m, Some("A"), 500)?);
            assert!(save(c, &m, Some("A"), 900)?, "saving twice is harmless");
            assert!(!save(c, &EventId::new(), Some("A"), 500)?);
            let rows = list(c, 10)?;
            assert_eq!(rows.len(), 1);
            let r = &rows[0];
            assert_eq!(r.saved_ms, 500, "the first saving stands");
            // A direct conversation is named after the other person.
            assert_eq!(
                (r.conversation_title.as_str(), r.conversation_kind.as_str()),
                ("Bina Shah", "dm")
            );
            assert_eq!(r.sender_name, "Bina Shah");
            assert_eq!(r.text.as_deref(), Some("the door code is 4411"));
            assert!(r.can_open && !r.deleted);
            assert_eq!(r.attachments.len(), 1);
            assert_eq!(r.attachments[0].attachment_id, file.to_hex());
            assert_eq!((r.attachments[0].name.as_str(), r.attachments[0].size), ("plan.pdf", 9));
            assert!(!r.attachments[0].available, "the file is not on this device");
            attachments::set_local(c, &file, &m, "C:/a/plan.pdf", None, 5)?;
            assert!(list(c, 10)?[0].attachments[0].available);

            // An edit of the original is an edit of the copy.
            messages::apply_edit(c, &m, "the door code is 7788", "[]", 2, 2)?;
            assert_eq!(list(c, 10)?[0].text.as_deref(), Some("the door code is 7788"));

            // Deleted for everyone: the text and the files go, the entry says so.
            messages::apply_delete(c, &m, "B", 3)?;
            let r = &list(c, 10)?[0];
            assert!(r.deleted && r.text.is_none() && r.attachments.is_empty());
            // A late edit does not bring the text back.
            on_edited(c, &m, "again")?;
            assert!(list(c, 10)?[0].text.is_none());

            assert!(remove(c, &m)? && !remove(c, &m)?);
            assert!(list(c, 10)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    /// The stars of before become saved messages when the database is migrated.
    #[test]
    fn the_migration_turns_stars_into_saved_messages() {
        let conn = Connection::open_in_memory().unwrap();
        // Everything up to the migration before this one.
        let upto = 12;
        conn.execute_batch(include_str!("../../migrations/0001_initial.sql"))
            .unwrap();
        for sql in [
            include_str!("../../migrations/0002_reaction_tombstones.sql"),
            include_str!("../../migrations/0003_device_presence.sql"),
            include_str!("../../migrations/0004_broadcasts.sql"),
            include_str!("../../migrations/0005_channels.sql"),
            include_str!("../../migrations/0006_reaction_notifications.sql"),
            include_str!("../../migrations/0007_deletions.sql"),
            include_str!("../../migrations/0008_message_revisions.sql"),
            include_str!("../../migrations/0009_employee_registrations.sql"),
            include_str!("../../migrations/0010_app_versions.sql"),
            include_str!("../../migrations/0011_name_changes.sql"),
            include_str!("../../migrations/0012_conversation_avatar.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", upto).unwrap();
        conn.execute(
            "INSERT INTO local_identity (id, device_id, device_pubkey, device_name, employee_id, created_ms, updated_ms)
             VALUES (1, x'01', x'02', 'pc', 'A', 1, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO users (employee_id, display_name, updated_ms) VALUES ('B', 'Bina Shah', 1)",
            [],
        )
        .unwrap();
        let conv = ConversationId::for_dm(&EmployeeId::new("A"), &EmployeeId::new("B"));
        conversations::ensure_dm(&conn, &conv, "A", "B", 1).unwrap();
        let dev = DeviceId::digest(b"d");
        let mut ids = vec![];
        for (i, (text, starred, deleted)) in [
            ("keep me", 1, false),
            ("not starred", 0, false),
            ("starred, then deleted", 1, true),
            ("starred, then deleted for me", 1, false),
        ]
        .into_iter()
        .enumerate()
        {
            let id = EventId::new();
            conn.execute(
                "INSERT INTO messages (message_id, conversation_id, sender_employee, sender_device, lamport, created_ms,
                                       text, is_starred, deleted_ms, received_ms)
                 VALUES (?1, ?2, 'B', ?3, ?4, ?5, ?6, ?7, ?8, 1)",
                params![
                    id,
                    conv,
                    dev,
                    i as i64 + 1,
                    1000 + i as i64,
                    (!deleted).then_some(text),
                    starred,
                    deleted.then_some(5i64)
                ],
            )
            .unwrap();
            ids.push(id);
        }
        let file = ContentHash::digest(b"f");
        conn.execute(
            "INSERT INTO attachments (attachment_id, message_id, conversation_id, name, safe_name, size, mime)
             VALUES (?1, ?2, ?3, 'a.txt', 'a.txt', 3, 'text/plain')",
            params![file, ids[0], conv],
        )
        .unwrap();
        // Deleted "for me" before the migration: it must not come back as saved.
        conn.execute(
            "INSERT INTO hidden_messages (message_id, conversation_id, hidden_ms) VALUES (?1, ?2, 7)",
            params![ids[3], conv],
        )
        .unwrap();

        assert_eq!(
            crate::migrate::run(&conn).unwrap(),
            crate::migrate::LATEST_VERSION - upto
        );
        let rows = list(&conn, 10).unwrap();
        assert_eq!(rows.len(), 1, "the starred message that still has its text");
        assert_eq!(rows[0].message_id, ids[0]);
        assert_eq!(rows[0].text.as_deref(), Some("keep me"));
        assert_eq!(rows[0].conversation_title, "Bina Shah");
        assert_eq!(rows[0].attachments[0].attachment_id, file.to_hex());
        assert!(rows[0].saved_ms > 1_600_000_000_000);
        assert!(messages::get(&conn, &ids[0]).unwrap().unwrap().is_saved);
        assert!(!messages::get(&conn, &ids[1]).unwrap().unwrap().is_saved);
        assert!(
            !messages::get(&conn, &ids[3]).unwrap().unwrap().is_saved,
            "a message hidden on this device is not resurrected"
        );
    }
}
