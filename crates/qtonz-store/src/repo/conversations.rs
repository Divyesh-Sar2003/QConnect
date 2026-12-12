//! `conversations`, `conversation_members`.

use crate::error::StoreError;
use qtonz_proto::{ConversationId, DeviceId};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub fn exists(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The stored kind of a conversation, `None` if there is no such row.
pub fn kind_of(conn: &Connection, conv: &ConversationId) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT kind FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get(0),
        )
        .optional()?)
}

/// Stored kind of a direct conversation.
pub const KIND_DM: &str = "dm";

/// A row with this id exists and is of another kind than the caller means: the id
/// of a direct conversation and of Notes to Self can be computed by anybody, so
/// finding a row under it proves nothing about what the row is. Nothing is ever
/// written into such a row on the strength of its id.
fn wrong_kind(conv: &ConversationId, wanted: &str, found: &str) -> StoreError {
    StoreError::Internal(format!(
        "conversation {conv} is stored as \"{found}\", not \"{wanted}\"; nothing was written to it"
    ))
}

/// Create a DM conversation between two employees (idempotent). Fails if a
/// conversation of another kind is stored under that id.
pub fn ensure_dm(
    conn: &Connection,
    conv: &ConversationId,
    a: &str,
    b: &str,
    now_ms: i64,
) -> Result<(), StoreError> {
    match kind_of(conn, conv)?.as_deref() {
        Some(KIND_DM) => return Ok(()),
        Some(other) => return Err(wrong_kind(conv, KIND_DM, other)),
        None => {}
    }
    conn.execute(
        "INSERT INTO conversations (conversation_id, kind, created_ms, updated_ms) VALUES (?1, 'dm', ?2, ?2)",
        params![conv, now_ms],
    )?;
    for e in [a, b] {
        conn.execute(
            "INSERT OR IGNORE INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms) VALUES (?1, ?2, 'member', 0, ?3)",
            params![conv, e, now_ms],
        )?;
    }
    Ok(())
}

/// Stored kind of an employee's Notes to Self conversation.
pub const KIND_NOTES: &str = "notes";
/// What that conversation is called everywhere (list, search, Saved Messages).
pub const NOTES_TITLE: &str = "Notes to Self";

/// Create the Notes to Self conversation of `owner` (idempotent): a conversation
/// of its own kind whose only member is that employee. Returns whether it was
/// created now. Fails if a conversation of another kind is stored under that id.
pub fn ensure_notes(
    conn: &Connection,
    conv: &ConversationId,
    owner: &str,
    now_ms: i64,
) -> Result<bool, StoreError> {
    match kind_of(conn, conv)?.as_deref() {
        Some(KIND_NOTES) => return Ok(false),
        Some(other) => return Err(wrong_kind(conv, KIND_NOTES, other)),
        None => {}
    }
    conn.execute(
        "INSERT INTO conversations (conversation_id, kind, title, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?4, ?4)",
        params![conv, KIND_NOTES, NOTES_TITLE, now_ms],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms) VALUES (?1, ?2, 'member', 0, ?3)",
        params![conv, owner, now_ms],
    )?;
    Ok(true)
}

/// Whether the conversation is somebody's Notes to Self.
pub fn is_notes(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT kind FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .as_deref()
        == Some(KIND_NOTES))
}

/// The stored title: a group's or a channel's name.
pub fn title(conn: &Connection, conv: &ConversationId) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT title FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

pub fn is_member(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM conversation_members WHERE conversation_id = ?1 AND employee_id = ?2 AND left_lamport IS NULL",
            params![conv, employee],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn members(conn: &Connection, conv: &ConversationId) -> Result<Vec<String>, StoreError> {
    let mut st = conn.prepare("SELECT employee_id FROM conversation_members WHERE conversation_id = ?1 AND left_lamport IS NULL ORDER BY employee_id")?;
    let rows = st.query_map(params![conv], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Conversations in which `employee` is a current member.
pub fn with_member(conn: &Connection, employee: &str) -> Result<Vec<ConversationId>, StoreError> {
    let mut st = conn.prepare("SELECT conversation_id FROM conversation_members WHERE employee_id = ?1 AND left_lamport IS NULL")?;
    let rows = st.query_map(params![employee], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn all_ids(conn: &Connection) -> Result<Vec<ConversationId>, StoreError> {
    let mut st = conn.prepare("SELECT conversation_id FROM conversations")?;
    let rows = st.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Active devices of every current member.
pub fn member_devices(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Vec<DeviceId>, StoreError> {
    let mut st = conn.prepare(
        "SELECT d.device_id FROM devices d JOIN conversation_members m ON m.employee_id = d.employee_id
         WHERE m.conversation_id = ?1 AND m.left_lamport IS NULL AND d.status = 'active'",
    )?;
    let rows = st.query_map(params![conv], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn lamport(conn: &Connection, conv: &ConversationId) -> Result<u64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT lamport FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0) as u64)
}

pub fn bump_lamport(
    conn: &Connection,
    conv: &ConversationId,
    seen: u64,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE conversations SET lamport = MAX(lamport, ?2), updated_ms = ?3 WHERE conversation_id = ?1",
        params![conv, seen as i64, now_ms],
    )?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConversationRow {
    #[ts(type = "string")]
    pub conversation_id: ConversationId,
    /// `dm` | `group` | `channel` | `notes` (the employee's own Notes to Self);
    /// `broadcast_all` | `broadcast_dept` | `broadcast_custom` for broadcasts.
    /// Anything else was written by a newer build and is shown as "Other", never as
    /// a direct conversation.
    pub kind: String,
    pub title: Option<String>,
    pub members: Vec<String>,
    #[ts(type = "number | null")]
    pub last_message_ms: Option<i64>,
    pub last_text: Option<String>,
    pub last_sender: Option<String>,
    pub unread_count: u32,
    pub is_muted: bool,
    pub is_pinned: bool,
    /// The picture of a group or channel as a `data:` URL (a small JPEG), if set.
    pub avatar: Option<String>,
    /// Marked as unread on this device ("Mark as unread"): shown as unread until it
    /// is read again, whatever the read marker says. Never sent to anyone.
    pub marked_unread: bool,
    /// The latest message is a forward (it names a first author).
    #[serde(default)]
    pub last_forwarded: bool,
    /// How many files the latest message carries, and the name of the first.
    #[serde(default)]
    pub last_file_count: u32,
    #[serde(default)]
    pub last_file_name: Option<String>,
    /// Files in this conversation that wait for Accept or Decline on this device
    /// (state `remote`, on a message that is neither deleted nor hidden here).
    #[serde(default)]
    pub pending_files: u32,
}

/// A stored picture as the `data:` URL the interface shows.
pub fn avatar_data_url(jpeg: &[u8]) -> String {
    use base64::Engine;
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    )
}

pub fn list(conn: &Connection) -> Result<Vec<ConversationRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT c.conversation_id, c.kind, c.title, c.last_message_ms, m.text, m.sender_employee, c.unread_count, c.is_muted, c.is_pinned, c.avatar, c.marked_unread_from,
                m.deleted_ms IS NULL AND (m.forwarded_from_employee IS NOT NULL OR m.forwarded_from_name IS NOT NULL)
         FROM conversations c LEFT JOIN messages m ON m.message_id = c.last_message_id
         WHERE c.is_archived = 0 OR c.kind = 'notes'
         ORDER BY (c.kind = 'notes') DESC, c.is_pinned DESC, c.last_message_ms DESC NULLS LAST",
    )?;
    let rows: Vec<ConversationRow> = st
        .query_map([], |r| {
            Ok(ConversationRow {
                conversation_id: r.get(0)?,
                kind: r.get(1)?,
                title: r.get(2)?,
                members: vec![],
                last_message_ms: r.get(3)?,
                last_text: r.get(4)?,
                last_sender: r.get(5)?,
                unread_count: r.get::<_, i64>(6)? as u32,
                is_muted: r.get::<_, i64>(7)? != 0,
                is_pinned: r.get::<_, i64>(8)? != 0,
                avatar: r
                    .get::<_, Option<Vec<u8>>>(9)?
                    .filter(|b| !b.is_empty())
                    .map(|b| avatar_data_url(&b)),
                marked_unread: r.get::<_, Option<i64>>(10)?.is_some(),
                last_forwarded: r.get::<_, Option<bool>>(11)?.unwrap_or(false),
                last_file_count: 0,
                last_file_name: None,
                pending_files: 0,
            })
        })?
        .collect::<Result<_, _>>()?;
    // What the list says about files, in one pass over the attachments: those of
    // each conversation's latest message, and those still waiting for an answer.
    let mut files: std::collections::HashMap<ConversationId, (u32, Option<String>, u32)> =
        std::collections::HashMap::new();
    {
        let mut st = conn.prepare(
            "SELECT a.conversation_id, a.name, a.message_id = c.last_message_id, a.state = 'remote'
             FROM attachments a
             JOIN messages m ON m.message_id = a.message_id
             JOIN conversations c ON c.conversation_id = a.conversation_id
             WHERE m.deleted_ms IS NULL
               AND (a.state = 'remote' OR a.message_id = c.last_message_id)
               AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = a.message_id)
             ORDER BY a.rowid",
        )?;
        let found = st.query_map([], |r| {
            Ok((
                r.get::<_, ConversationId>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<bool>>(2)?.unwrap_or(false),
                r.get::<_, bool>(3)?,
            ))
        })?;
        for f in found {
            let (conv, name, of_last, waiting) = f?;
            let entry = files.entry(conv).or_default();
            if of_last {
                entry.0 += 1;
                entry.1.get_or_insert(name);
            }
            if waiting {
                entry.2 += 1;
            }
        }
    }
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        row.members = members(conn, &row.conversation_id)?;
        if let Some((count, name, waiting)) = files.remove(&row.conversation_id) {
            row.last_file_count = count;
            row.last_file_name = name;
            row.pending_files = waiting;
        }
        out.push(row);
    }
    Ok(out)
}

/// Mute notifications for a conversation on this device only.
pub fn set_muted(
    conn: &Connection,
    conv: &ConversationId,
    muted: bool,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        // Notes to Self never notify, so there is nothing to mute there.
        "UPDATE conversations SET is_muted = ?2 WHERE conversation_id = ?1 AND (kind != 'notes' OR ?2 = 0)",
        params![conv, muted as i64],
    )? > 0)
}

/// Pin a conversation to the top of the list on this device only.
pub fn set_pinned(
    conn: &Connection,
    conv: &ConversationId,
    pinned: bool,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        // Notes to Self are always first: a pin would say nothing.
        "UPDATE conversations SET is_pinned = ?2 WHERE conversation_id = ?1 AND (kind != 'notes' OR ?2 = 0)",
        params![conv, pinned as i64],
    )? > 0)
}

pub fn is_muted(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT is_muted FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0)
        != 0)
}

/* --------------------------------------------------------- mark as unread */

/// The Lamport value from which the conversation is marked as unread on this
/// device; `None` when it is not marked.
pub fn marked_unread_from(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Option<u64>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT marked_unread_from FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten()
        .map(|v| v as u64))
}

/// Mark the conversation as unread from `from` on (a Lamport value), or take the
/// mark away with `None`. Local to this device. Returns whether anything changed.
pub fn set_marked_unread(
    conn: &Connection,
    conv: &ConversationId,
    from: Option<u64>,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        // Notes to Self are never unread: one's own notes are not news.
        "UPDATE conversations SET marked_unread_from = ?2 WHERE conversation_id = ?1 AND marked_unread_from IS NOT ?2
           AND (kind != 'notes' OR ?2 IS NULL)",
        params![conv, from.map(|v| v as i64)],
    )? > 0)
}

/// Lamport value of the newest visible message somebody else wrote, if any: where a
/// conversation marked as unread as a whole starts to count.
pub fn last_from_others(
    conn: &Connection,
    conv: &ConversationId,
    me: &str,
) -> Result<Option<u64>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT MAX(m.lamport) FROM messages m WHERE m.conversation_id = ?1 AND m.sender_employee != ?2
               AND m.deleted_ms IS NULL
               AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)",
            params![conv, me],
            |r| r.get::<_, Option<i64>>(0),
        )?
        .map(|v| v as u64))
}

/* ------------------------------------------------------------ delete chat */

/// Delete a chat on this device: every message it holds now is hidden here, the
/// group's change notices up to this point with them, and the conversation leaves
/// the list until a new message arrives. Nothing is removed from the event log and
/// nothing is sent, so synchronization goes on as before and every other device
/// keeps the whole conversation. Returns how many messages were hidden, or `None`
/// if there is no such conversation.
pub fn delete_chat(
    conn: &Connection,
    conv: &ConversationId,
    now_ms: i64,
) -> Result<Option<usize>, StoreError> {
    // Notes to Self cannot be deleted as a chat: for the caller they are "not a
    // conversation to delete", like one that is not there.
    if !exists(conn, conv)? || is_notes(conn, conv)? {
        return Ok(None);
    }
    let hidden = conn.execute(
        "INSERT OR IGNORE INTO hidden_messages (message_id, conversation_id, hidden_ms)
         SELECT message_id, conversation_id, ?2 FROM messages WHERE conversation_id = ?1",
        params![conv, now_ms],
    )?;
    conn.execute(
        "UPDATE conversations SET is_archived = 1, cleared_lamport = lamport, marked_unread_from = NULL, is_pinned = 0
         WHERE conversation_id = ?1",
        params![conv],
    )?;
    Ok(Some(hidden))
}

/// A deleted chat comes back into the list (a new message arrived in it, or its
/// owner opened it again). What was hidden stays hidden. Returns whether it had
/// been deleted.
pub fn restore_chat(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "UPDATE conversations SET is_archived = 0 WHERE conversation_id = ?1 AND is_archived != 0",
        params![conv],
    )? > 0)
}

/// Whether the chat is deleted on this device and has not come back.
pub fn is_deleted_here(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT is_archived FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0)
        != 0)
}

/// Everything up to this Lamport value was removed from this device's view by
/// "Delete chat" (0: never).
pub fn cleared_lamport(conn: &Connection, conv: &ConversationId) -> Result<u64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT cleared_lamport FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::{channels, groups};
    use crate::Store;
    use qtonz_proto::EmployeeId;

    /// The ids of Notes to Self and of a direct conversation can be computed by
    /// anybody. A row of another kind that sits on such an id is never taken for
    /// the notes or the direct conversation (`docs/11` §8, finding 1).
    #[test]
    fn a_row_of_another_kind_is_never_taken_for_notes_or_a_direct_conversation() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            let (a, b) = (EmployeeId::new("A"), EmployeeId::new("B"));
            let notes = ConversationId::for_notes(&a);
            let dm = ConversationId::for_dm(&a, &b);

            // A group and a channel squatting on the two ids.
            groups::create_shell(c, &notes, 1)?;
            channels::create_shell(c, &dm, 1)?;
            assert!(ensure_notes(c, &notes, "A", 2).is_err());
            assert!(ensure_dm(c, &dm, "A", "B", 2).is_err());
            assert!(!is_notes(c, &notes)?);
            assert!(members(c, &notes)?.is_empty(), "nothing was added to it");
            assert!(members(c, &dm)?.is_empty());

            // The real ones are made once and found again.
            c.execute("DELETE FROM conversations", [])?;
            assert!(ensure_notes(c, &notes, "A", 3)?);
            assert!(!ensure_notes(c, &notes, "A", 4)?);
            ensure_dm(c, &dm, "A", "B", 3)?;
            ensure_dm(c, &dm, "A", "B", 4)?;
            assert_eq!(members(c, &dm)?, vec!["A", "B"]);
            // Nor is the one taken for the other.
            assert!(ensure_dm(c, &notes, "A", "B", 5).is_err());
            assert!(ensure_notes(c, &dm, "A", 5).is_err());
            Ok(())
        })
        .unwrap();
    }
}
