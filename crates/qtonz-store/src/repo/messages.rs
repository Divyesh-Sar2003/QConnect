//! `messages`, `reactions`, `read_markers`, `message_receipts` — materialized from the
//! event log by `qtonz-sync::apply`.

use crate::error::StoreError;
use qtonz_proto::{ConversationId, DeviceId, EventId};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub struct NewMessage<'a> {
    pub message_id: &'a EventId,
    pub conversation_id: &'a ConversationId,
    pub sender_employee: &'a str,
    pub sender_device: &'a DeviceId,
    pub lamport: u64,
    pub created_ms: u64,
    pub text: &'a str,
    pub mentions_json: &'a str,
    pub reply_to: Option<&'a EventId>,
    pub has_attachments: bool,
    pub send_state: &'a str,
    pub received_ms: i64,
    /// For a forwarded message: who wrote the original (employee id, name).
    pub forwarded_from: Option<(&'a str, &'a str)>,
}

/// Insert the message row; also makes it the conversation's last message if it sorts
/// after the current one. Returns false if it already existed.
pub fn insert(conn: &Connection, m: &NewMessage<'_>) -> Result<bool, StoreError> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO messages (message_id, conversation_id, sender_employee, sender_device, lamport, created_ms, text, text_original,
                                         mentions, reply_to, has_attachments, send_state, received_ms,
                                         forwarded_from_employee, forwarded_from_name)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            m.message_id,
            m.conversation_id,
            m.sender_employee,
            m.sender_device,
            m.lamport as i64,
            m.created_ms as i64,
            m.text,
            m.mentions_json,
            m.reply_to,
            m.has_attachments as i64,
            m.send_state,
            m.received_ms,
            m.forwarded_from.map(|f| f.0),
            m.forwarded_from.map(|f| f.1)
        ],
    )?;
    if n > 0 {
        refresh_last_message(conn, m.conversation_id)?;
    }
    Ok(n > 0)
}

pub fn refresh_last_message(conn: &Connection, conv: &ConversationId) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE conversations SET
           last_message_id = (SELECT m.message_id FROM messages m WHERE m.conversation_id = ?1 AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id) ORDER BY m.lamport DESC, m.created_ms DESC, m.message_id DESC LIMIT 1),
           last_message_ms = (SELECT m.created_ms FROM messages m WHERE m.conversation_id = ?1 AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id) ORDER BY m.lamport DESC, m.created_ms DESC, m.message_id DESC LIMIT 1)
         WHERE conversation_id = ?1",
        params![conv],
    )?;
    Ok(())
}

/// What the apply rules need to know about an existing message.
pub struct MessageMeta {
    pub conversation_id: ConversationId,
    pub sender_employee: String,
    pub text: Option<String>,
    pub edited_lamport: Option<u64>,
    pub edited_ms: Option<u64>,
    pub deleted: bool,
}

pub fn meta(conn: &Connection, id: &EventId) -> Result<Option<MessageMeta>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT conversation_id, sender_employee, text, edited_lamport, edited_ms, deleted_ms FROM messages WHERE message_id = ?1",
            params![id],
            |r| {
                Ok(MessageMeta {
                    conversation_id: r.get(0)?,
                    sender_employee: r.get(1)?,
                    text: r.get(2)?,
                    edited_lamport: r.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                    edited_ms: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                    deleted: r.get::<_, Option<i64>>(5)?.is_some(),
                })
            },
        )
        .optional()?)
}

pub fn apply_edit(
    conn: &Connection,
    id: &EventId,
    text: &str,
    mentions_json: &str,
    lamport: u64,
    edited_ms: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE messages SET text = ?2, mentions = ?3, edited_lamport = ?4, edited_ms = ?5 WHERE message_id = ?1 AND deleted_ms IS NULL",
        params![id, text, mentions_json, lamport as i64, edited_ms as i64],
    )?;
    // A saved copy reads as the message reads now.
    super::saved::on_edited(conn, id, text)?;
    Ok(())
}

pub fn apply_delete(
    conn: &Connection,
    id: &EventId,
    by: &str,
    deleted_ms: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE messages SET text = NULL, text_original = NULL, deleted_ms = ?3, deleted_by = ?2 WHERE message_id = ?1 AND deleted_ms IS NULL",
        params![id, by, deleted_ms as i64],
    )?;
    // Earlier texts of a deleted message go with it.
    conn.execute(
        "DELETE FROM message_revisions WHERE message_id = ?1",
        params![id],
    )?;
    // And so does a copy in Saved Messages: saving does not defeat a deletion.
    super::saved::on_deleted(conn, id)?;
    // What the recipients answered about its files goes with it.
    super::attachments::forget_responses_of_message(conn, id)?;
    Ok(())
}

/// One text a message has had (module F4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevisionRow {
    /// The edit event; the message id itself for the text it was first sent with.
    pub event_id: EventId,
    pub lamport: u64,
    pub edited_ms: u64,
    pub text: String,
}

/// Remember the text an edit event carries, and, the first time a message is
/// edited, the text it had until then. Called for every valid edit, including one
/// that loses against a newer edit. A second call for the same event changes nothing.
pub fn record_revision(
    conn: &Connection,
    id: &EventId,
    event_id: &EventId,
    lamport: u64,
    edited_ms: u64,
    text: &str,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO message_revisions (message_id, event_id, lamport, edited_ms, text)
         SELECT message_id, message_id, 0, created_ms, text FROM messages
         WHERE message_id = ?1 AND edited_lamport IS NULL AND text IS NOT NULL AND deleted_ms IS NULL",
        params![id],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO message_revisions (message_id, event_id, lamport, edited_ms, text) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, event_id, lamport as i64, edited_ms as i64, text],
    )?;
    Ok(())
}

/// The texts of a message in the order of the conflict rule: oldest first, the last
/// one is the text in force.
pub fn revisions(conn: &Connection, id: &EventId) -> Result<Vec<RevisionRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT event_id, lamport, edited_ms, text FROM message_revisions WHERE message_id = ?1
         ORDER BY lamport, edited_ms, text",
    )?;
    let rows = st
        .query_map(params![id], |r| {
            Ok(RevisionRow {
                event_id: r.get(0)?,
                lamport: r.get::<_, i64>(1)? as u64,
                edited_ms: r.get::<_, i64>(2)? as u64,
                text: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// SQL condition: the row `r` of `reactions` is the reaction in force of its
/// employee on its message.
///
/// A person has at most one reaction on a message (`docs/11` section 10). The table
/// still keeps one row per (message, employee, emoji), each decided by its own
/// last-writer-wins rule, because that is what the events say and what an older
/// build shows. Of the rows of one employee that are not removed, the one with the
/// highest `(lamport, created_ms, emoji)` is in force and the others count as
/// removed. It is worked out when it is read, from rows whose content does not
/// depend on the order in which the events arrived, so every device answers the
/// same, also for rows written before the rule existed.
pub const REACTION_IN_FORCE: &str = "r.removed = 0 AND NOT EXISTS (
        SELECT 1 FROM reactions o
        WHERE o.message_id = r.message_id AND o.employee_id = r.employee_id AND o.removed = 0
          AND (o.lamport, o.created_ms, o.emoji) > (r.lamport, r.created_ms, r.emoji))";

/// The reaction of `employee` on a message that is in force, with the time it was
/// given; `None` if they have none.
pub fn reaction_in_force(
    conn: &Connection,
    id: &EventId,
    employee: &str,
) -> Result<Option<(String, i64)>, StoreError> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT r.emoji, r.created_ms FROM reactions r
                 WHERE r.message_id = ?1 AND r.employee_id = ?2 AND {REACTION_IN_FORCE}"
            ),
            params![id, employee],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Every emoji of `employee` on a message whose row is not removed: the one in
/// force and, from an older build or older data, any that it stands in front of.
pub fn reactions_given(
    conn: &Connection,
    id: &EventId,
    employee: &str,
) -> Result<Vec<String>, StoreError> {
    let mut st = conn.prepare_cached(
        "SELECT emoji FROM reactions WHERE message_id = ?1 AND employee_id = ?2 AND removed = 0
         ORDER BY lamport, created_ms, emoji",
    )?;
    let rows = st.query_map(params![id, employee], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Last-writer-wins per (message, employee, emoji); `removed` rows are tombstones.
/// Returns true if this event decided the state of its row. Which of an employee's
/// rows is shown is decided when they are read ([`REACTION_IN_FORCE`]).
pub fn apply_reaction(
    conn: &Connection,
    id: &EventId,
    employee: &str,
    emoji: &str,
    removed: bool,
    lamport: u64,
    created_ms: u64,
) -> Result<bool, StoreError> {
    let cur: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT lamport, created_ms, removed FROM reactions WHERE message_id = ?1 AND employee_id = ?2 AND emoji = ?3",
            params![id, employee, emoji],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let new = (lamport as i64, created_ms as i64, removed as i64);
    if let Some(c) = cur {
        // Ties (same lamport and time) resolve towards "removed" on every device.
        if new <= c {
            return Ok(false);
        }
    }
    conn.execute(
        "INSERT INTO reactions (message_id, employee_id, emoji, lamport, created_ms, removed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(message_id, employee_id, emoji) DO UPDATE SET lamport = excluded.lamport, created_ms = excluded.created_ms, removed = excluded.removed",
        params![id, employee, emoji, new.0, new.1, new.2],
    )?;
    Ok(true)
}

pub fn apply_read_marker(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
    up_to: u64,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO read_markers (conversation_id, employee_id, up_to_lamport, updated_ms) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(conversation_id, employee_id) DO UPDATE SET up_to_lamport = MAX(read_markers.up_to_lamport, excluded.up_to_lamport), updated_ms = excluded.updated_ms",
        params![conv, employee, up_to as i64, now_ms],
    )?;
    Ok(())
}

pub fn read_marker(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
) -> Result<u64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT up_to_lamport FROM read_markers WHERE conversation_id = ?1 AND employee_id = ?2",
            params![conv, employee],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0) as u64)
}

/// Whether anybody else has written anything after `me`'s read marker: only then
/// is there something to report as read.
pub fn anything_to_read(
    conn: &Connection,
    conv: &ConversationId,
    me: &str,
) -> Result<bool, StoreError> {
    let marker = read_marker(conn, conv, me)?;
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages m WHERE m.conversation_id = ?1 AND m.sender_employee != ?2 AND m.lamport > ?3)",
        params![conv, me, marker as i64],
        |r| r.get(0),
    )?)
}

/// Recompute the denormalized unread counter for `me`.
///
/// Unread is what other people wrote after this employee's read marker. A
/// conversation marked as unread on this device ("Mark as unread") counts from the
/// marked message instead, and never shows as read while the mark stands: a mark on
/// a message with nothing of other people's after it counts as one.
pub fn recompute_unread(
    conn: &Connection,
    conv: &ConversationId,
    me: &str,
) -> Result<u32, StoreError> {
    let mut marker = read_marker(conn, conv, me)?;
    let marked = super::conversations::marked_unread_from(conn, conv)?;
    if let Some(from) = marked {
        marker = marker.min(from.saturating_sub(1));
    }
    let mut n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages m WHERE m.conversation_id = ?1 AND m.deleted_ms IS NULL AND m.sender_employee != ?2 AND m.lamport > ?3
           AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)",
        params![conv, me, marker as i64],
        |r| r.get(0),
    )?;
    if marked.is_some() && n == 0 {
        n = 1;
    }
    conn.execute(
        "UPDATE conversations SET unread_count = ?2 WHERE conversation_id = ?1",
        params![conv, n],
    )?;
    Ok(n as u32)
}

pub fn record_receipt(
    conn: &Connection,
    id: &EventId,
    device: &DeviceId,
    employee: &str,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        // The message may not exist in the view: an event of ours that the group's
        // membership rules rejected is still acknowledged by the devices that store it.
        "INSERT OR IGNORE INTO message_receipts (message_id, device_id, employee_id, delivered_ms)
         SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM messages WHERE message_id = ?1)",
        params![id, device, employee, now_ms],
    )?;
    Ok(())
}

pub fn set_send_state(conn: &Connection, id: &EventId, state: &str) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE messages SET send_state = ?2 WHERE message_id = ?1",
        params![id, state],
    )?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReactionRow {
    pub employee_id: String,
    pub emoji: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MessageRow {
    #[ts(type = "string")]
    pub message_id: EventId,
    #[ts(type = "string")]
    pub conversation_id: ConversationId,
    pub sender_employee: String,
    #[ts(type = "string")]
    pub sender_device: DeviceId,
    #[ts(type = "number")]
    pub lamport: u64,
    #[ts(type = "number")]
    pub created_ms: u64,
    pub text: Option<String>,
    #[ts(type = "string | null")]
    pub reply_to: Option<EventId>,
    #[ts(type = "number | null")]
    pub edited_ms: Option<u64>,
    #[ts(type = "number | null")]
    pub deleted_ms: Option<u64>,
    /// In this employee's Saved Messages on this device.
    pub is_saved: bool,
    /// stored | pending | delivered_some | delivered_all
    pub send_state: String,
    pub delivered_devices: u32,
    pub reactions: Vec<ReactionRow>,
    /// Sender and text of the message this one replies to (text is `None` if that
    /// message was deleted or has not arrived yet).
    pub reply_sender: Option<String>,
    pub reply_text: Option<String>,
    /// Employees mentioned in the text.
    pub mentions: Vec<String>,
    /// Files sent with the message (empty once the message is deleted).
    pub attachments: Vec<super::attachments::AttachmentRow>,
    /// For a message this device deleted for everyone: the other devices the
    /// deletion was sent to, and how many of them have confirmed it. Both are 0 for
    /// every other message, including one somebody else deleted.
    pub deletion_targets: u32,
    pub deletion_confirmed: u32,
    /// For a forwarded message: who wrote the original, and their name as the
    /// forwarding device knew it. Both None for a message that is not a forward.
    pub forwarded_from_employee: Option<String>,
    pub forwarded_from_name: Option<String>,
}

/// One attachment row's local state: where the file is on this device, how its
/// transfer stands and where the user's copy was placed.
#[derive(Debug)]
struct FileState {
    file: qtonz_proto::ContentHash,
    message: EventId,
    state: String,
    local_path: Option<String>,
    mime_sniffed: Option<String>,
    verified_ms: Option<i64>,
    received_path: Option<String>,
    downloaded_ms: Option<i64>,
    copy_error: Option<String>,
    transfer_error: Option<String>,
    partial_bytes: i64,
}

/// What a device knows about its own copy of the messages, beyond the event log:
/// stars, delivery state, receipts and which files are on disk. Kept across a rebuild
/// of a conversation view.
#[derive(Debug, Default)]
pub struct LocalState {
    rows: Vec<(EventId, i64, String, i64)>,
    receipts: Vec<(EventId, DeviceId, String, Option<i64>)>,
    files: Vec<FileState>,
}

/// Remove everything materialized from a conversation's content events (messages,
/// reactions, read markers) and return the local state to put back afterwards.
/// The event log itself is not touched.
pub fn wipe_view(conn: &Connection, conv: &ConversationId) -> Result<LocalState, StoreError> {
    let mut local = LocalState::default();
    {
        let mut st = conn.prepare(
            "SELECT message_id, is_starred, send_state, received_ms FROM messages WHERE conversation_id = ?1",
        )?;
        let rows = st.query_map(params![conv], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        local.rows = rows.collect::<Result<_, _>>()?;
        let mut st = conn.prepare(
            "SELECT r.message_id, r.device_id, r.employee_id, r.delivered_ms FROM message_receipts r
             JOIN messages m ON m.message_id = r.message_id WHERE m.conversation_id = ?1",
        )?;
        let rows = st.query_map(params![conv], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        local.receipts = rows.collect::<Result<_, _>>()?;
        // Attachment rows go with their messages (ON DELETE CASCADE).
        let mut st = conn.prepare(
            "SELECT attachment_id, message_id, state, local_path, mime_sniffed, verified_ms,
                    received_path, downloaded_ms, copy_error, transfer_error, partial_bytes
             FROM attachments WHERE conversation_id = ?1",
        )?;
        let rows = st.query_map(params![conv], |r| {
            Ok(FileState {
                file: r.get(0)?,
                message: r.get(1)?,
                state: r.get(2)?,
                local_path: r.get(3)?,
                mime_sniffed: r.get(4)?,
                verified_ms: r.get(5)?,
                received_path: r.get(6)?,
                downloaded_ms: r.get(7)?,
                copy_error: r.get(8)?,
                transfer_error: r.get(9)?,
                partial_bytes: r.get(10)?,
            })
        })?;
        local.files = rows.collect::<Result<_, _>>()?;
    }
    conn.execute(
        "DELETE FROM reactions WHERE message_id IN (SELECT message_id FROM messages WHERE conversation_id = ?1)",
        params![conv],
    )?;
    conn.execute(
        "DELETE FROM message_receipts WHERE message_id IN (SELECT message_id FROM messages WHERE conversation_id = ?1)",
        params![conv],
    )?;
    conn.execute(
        "DELETE FROM messages WHERE conversation_id = ?1",
        params![conv],
    )?;
    conn.execute(
        "DELETE FROM read_markers WHERE conversation_id = ?1",
        params![conv],
    )?;
    // Rebuilt from the events like everything else.
    super::attachments::forget_responses_of_conversation(conn, conv)?;
    Ok(local)
}

/// Put stars, delivery state and receipts back on the messages that exist again.
pub fn restore_local(conn: &Connection, local: &LocalState) -> Result<(), StoreError> {
    let mut st = conn.prepare(
        "UPDATE messages SET is_starred = ?2, send_state = ?3, received_ms = ?4 WHERE message_id = ?1",
    )?;
    for (id, starred, state, received) in &local.rows {
        st.execute(params![id, starred, state, received])?;
    }
    let mut st = conn.prepare(
        "INSERT OR IGNORE INTO message_receipts (message_id, device_id, employee_id, delivered_ms)
         SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM messages WHERE message_id = ?1)",
    )?;
    for (id, device, employee, delivered) in &local.receipts {
        st.execute(params![id, device, employee, delivered])?;
    }
    let mut st = conn.prepare(
        "UPDATE attachments SET state = ?3, local_path = ?4, mime_sniffed = ?5, verified_ms = ?6,
                received_path = ?7, downloaded_ms = ?8, copy_error = ?9, transfer_error = ?10, partial_bytes = ?11
         WHERE attachment_id = ?1 AND message_id = ?2",
    )?;
    for f in &local.files {
        st.execute(params![
            f.file,
            f.message,
            f.state,
            f.local_path,
            f.mime_sniffed,
            f.verified_ms,
            f.received_path,
            f.downloaded_ms,
            f.copy_error,
            f.transfer_error,
            f.partial_bytes
        ])?;
    }
    Ok(())
}

/// Lowest read marker among the *current* other members: everything up to this
/// Lamport value has been read by all of them (0 if someone has read nothing).
pub fn read_by_all_others(
    conn: &Connection,
    conv: &ConversationId,
    me: &str,
) -> Result<u64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT MIN(COALESCE(r.up_to_lamport, 0)) FROM conversation_members m
             LEFT JOIN read_markers r ON r.conversation_id = m.conversation_id AND r.employee_id = m.employee_id
             WHERE m.conversation_id = ?1 AND m.left_lamport IS NULL AND m.employee_id != ?2",
            params![conv, me],
            |r| r.get::<_, Option<i64>>(0),
        )?
        .unwrap_or(0) as u64)
}

const ROW_COLUMNS: &str = "m.message_id, m.conversation_id, m.sender_employee, m.sender_device, m.lamport, m.created_ms, m.text, m.reply_to,
        m.edited_ms, m.deleted_ms,
        EXISTS (SELECT 1 FROM saved_messages s WHERE s.message_id = m.message_id), m.send_state,
        (SELECT COUNT(*) FROM message_receipts r WHERE r.message_id = m.message_id),
        (SELECT p.sender_employee FROM messages p WHERE p.message_id = m.reply_to),
        (SELECT p.text FROM messages p WHERE p.message_id = m.reply_to),
        m.mentions,
        (SELECT COUNT(*) FROM deletion_targets t JOIN message_deletions d ON d.event_id = t.event_id WHERE d.message_id = m.message_id),
        (SELECT COUNT(*) FROM deletion_targets t JOIN message_deletions d ON d.event_id = t.event_id WHERE d.message_id = m.message_id AND t.confirmed_ms IS NOT NULL),
        m.forwarded_from_employee, m.forwarded_from_name";

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        message_id: r.get(0)?,
        conversation_id: r.get(1)?,
        sender_employee: r.get(2)?,
        sender_device: r.get(3)?,
        lamport: r.get::<_, i64>(4)? as u64,
        created_ms: r.get::<_, i64>(5)? as u64,
        text: r.get(6)?,
        reply_to: r.get(7)?,
        edited_ms: r.get::<_, Option<i64>>(8)?.map(|v| v as u64),
        deleted_ms: r.get::<_, Option<i64>>(9)?.map(|v| v as u64),
        is_saved: r.get::<_, i64>(10)? != 0,
        send_state: r.get(11)?,
        delivered_devices: r.get::<_, i64>(12)? as u32,
        reactions: vec![],
        reply_sender: r.get(13)?,
        reply_text: r.get(14)?,
        mentions: r
            .get::<_, Option<String>>(15)?
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default(),
        attachments: vec![],
        deletion_targets: r.get::<_, i64>(16)? as u32,
        deletion_confirmed: r.get::<_, i64>(17)? as u32,
        forwarded_from_employee: r.get(18)?,
        forwarded_from_name: r.get(19)?,
    })
}

fn load_reactions(conn: &Connection, rows: &mut [MessageRow]) -> Result<(), StoreError> {
    // One reaction per person: the one in force.
    let mut st = conn.prepare_cached(&format!(
        "SELECT r.employee_id, r.emoji FROM reactions r WHERE r.message_id = ?1 AND {REACTION_IN_FORCE}
         ORDER BY r.created_ms, r.employee_id"
    ))?;
    for m in rows.iter_mut() {
        m.reactions = st
            .query_map(params![m.message_id], |r| {
                Ok(ReactionRow {
                    employee_id: r.get(0)?,
                    emoji: r.get(1)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        if m.deleted_ms.is_none() {
            m.attachments = super::attachments::for_message(conn, &m.message_id)?;
        }
    }
    Ok(())
}

/// Messages of a conversation in display order; `before_lamport` pages backwards.
pub fn list(
    conn: &Connection,
    conv: &ConversationId,
    before_lamport: Option<u64>,
    limit: u32,
) -> Result<Vec<MessageRow>, StoreError> {
    let sql = format!(
        "SELECT {ROW_COLUMNS} FROM messages m
         WHERE m.conversation_id = ?1 AND (?2 IS NULL OR m.lamport < ?2)
           AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)
         ORDER BY m.lamport DESC, m.created_ms DESC, m.message_id DESC LIMIT ?3"
    );
    let mut st = conn.prepare_cached(&sql)?;
    let mut rows: Vec<MessageRow> = st
        .query_map(
            params![conv, before_lamport.map(|v| v as i64), limit],
            map_row,
        )?
        .collect::<Result<_, _>>()?;
    rows.reverse();
    load_reactions(conn, &mut rows)?;
    Ok(rows)
}

pub fn get(conn: &Connection, id: &EventId) -> Result<Option<MessageRow>, StoreError> {
    let sql = format!("SELECT {ROW_COLUMNS} FROM messages m WHERE m.message_id = ?1");
    let row = conn.query_row(&sql, params![id], map_row).optional()?;
    match row {
        Some(m) => {
            let mut v = [m];
            load_reactions(conn, &mut v)?;
            let [m] = v;
            Ok(Some(m))
        }
        None => Ok(None),
    }
}

/// Highest read marker among the other members: everything up to this Lamport value
/// has been read by at least one of them (in a DM: by the peer).
pub fn read_by_others(
    conn: &Connection,
    conv: &ConversationId,
    me: &str,
) -> Result<u64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT MAX(up_to_lamport) FROM read_markers WHERE conversation_id = ?1 AND employee_id != ?2",
            params![conv, me],
            |r| r.get::<_, Option<i64>>(0),
        )?
        .unwrap_or(0) as u64)
}

/// Marks the start / end of a matched word inside [`SearchHit::snippet`].
pub const SNIPPET_OPEN: char = '\u{1}';
pub const SNIPPET_CLOSE: char = '\u{2}';

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchHit {
    pub message: MessageRow,
    /// Excerpt with the matched words wrapped in U+0001 … U+0002.
    pub snippet: String,
    /// Kind of the conversation the message is in (`dm`, `group`, …), so that a
    /// result can say where it comes from without a second lookup.
    pub conversation_kind: String,
    /// The stored title: a group's name; `None` for a direct conversation.
    pub conversation_title: Option<String>,
}

/// Turn free text into an FTS5 query: every word must match, the last one as a
/// prefix. Each word is passed as a quoted string, so FTS operators typed by the user
/// have no effect. Returns `None` when there is nothing searchable.
pub fn fts_query(input: &str) -> Option<String> {
    let words: Vec<String> = input
        .split_whitespace()
        .map(|w| w.replace('"', ""))
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .take(12)
        .map(|w| format!("\"{w}\""))
        .collect();
    if words.is_empty() {
        return None;
    }
    let mut q = words.join(" ");
    q.push('*');
    Some(q)
}

/// Full-text search over message text, newest first. `conv` restricts the search to
/// one conversation. Deleted messages have no text and never match.
pub fn search(
    conn: &Connection,
    query: &str,
    conv: Option<&ConversationId>,
    limit: u32,
) -> Result<Vec<SearchHit>, StoreError> {
    let Some(q) = fts_query(query) else {
        return Ok(vec![]);
    };
    let sql = format!(
        "SELECT {ROW_COLUMNS}, snippet(messages_fts, 0, char(1), char(2), char(8230), 14), c.kind, c.title
         FROM messages_fts JOIN messages m ON m.rowid = messages_fts.rowid
         JOIN conversations c ON c.conversation_id = m.conversation_id
         WHERE messages_fts MATCH ?1 AND m.deleted_ms IS NULL AND (?2 IS NULL OR m.conversation_id = ?2)
           AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)
         ORDER BY m.created_ms DESC LIMIT ?3"
    );
    let mut st = conn.prepare_cached(&sql)?;
    type Extra = (String, String, Option<String>);
    let pairs: Vec<(MessageRow, Extra)> = st
        .query_map(params![q, conv, limit], |r| {
            Ok((map_row(r)?, (r.get(20)?, r.get(21)?, r.get(22)?)))
        })?
        .collect::<Result<_, _>>()?;
    let (mut rows, extras): (Vec<MessageRow>, Vec<Extra>) = pairs.into_iter().unzip();
    load_reactions(conn, &mut rows)?;
    Ok(rows
        .into_iter()
        .zip(extras)
        .map(
            |(message, (snippet, conversation_kind, conversation_title))| SearchHit {
                message,
                snippet,
                conversation_kind,
                conversation_title,
            },
        )
        .collect())
}

#[cfg(test)]
mod phase7_tests {
    use super::*;
    use crate::repo::conversations;
    use crate::Store;
    use qtonz_proto::EmployeeId;

    fn seed(c: &Connection) -> (ConversationId, Vec<EventId>) {
        let conv = ConversationId::for_dm(&EmployeeId::new("A"), &EmployeeId::new("B"));
        conversations::ensure_dm(c, &conv, "A", "B", 1).unwrap();
        let dev = DeviceId::digest(b"d");
        let texts = [
            "Quarterly budget review at noon",
            "lunch?",
            "Budget numbers attached",
            "नमस्ते टीम",
        ];
        let mut ids: Vec<EventId> = vec![];
        for (i, t) in texts.iter().enumerate() {
            let id = EventId::new();
            insert(
                c,
                &NewMessage {
                    message_id: &id,
                    conversation_id: &conv,
                    sender_employee: if i % 2 == 0 { "A" } else { "B" },
                    sender_device: &dev,
                    lamport: i as u64 + 1,
                    created_ms: 1000 + i as u64,
                    text: t,
                    mentions_json: "[]",
                    reply_to: ids.first(),
                    has_attachments: false,
                    send_state: "stored",
                    received_ms: 1,
                    forwarded_from: None,
                },
            )
            .unwrap();
            ids.push(id);
        }
        (conv, ids)
    }

    #[test]
    fn search_star_reply_preview_and_read_state() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            let (conv, ids) = seed(c);
            // Search: every word, the last one as a prefix, case-insensitive, newest first.
            let hits = search(c, "budg", None, 10)?;
            assert_eq!(hits.len(), 2);
            assert_eq!(hits[0].message.message_id, ids[2]);
            assert!(hits[0].snippet.contains(SNIPPET_OPEN));
            assert_eq!(search(c, "budget review", Some(&conv), 10)?.len(), 1);
            assert_eq!(search(c, "नमस्ते", None, 10)?.len(), 1);
            assert!(search(c, "\"*) OR (", None, 10)?.is_empty());
            assert!(search(c, "   ", None, 10)?.is_empty());
            // Edited text is searchable, the old text and deleted messages are not.
            apply_edit(c, &ids[1], "dinner instead", "[]", 9, 9)?;
            assert_eq!(search(c, "dinner", None, 10)?.len(), 1);
            assert!(search(c, "lunch", None, 10)?.is_empty());
            apply_delete(c, &ids[2], "A", 10)?;
            assert_eq!(search(c, "budget", None, 10)?.len(), 1);

            // The reply preview comes with the row.
            let rows = list(c, &conv, None, 10)?;
            assert_eq!(rows[1].reply_sender.as_deref(), Some("A"));
            assert_eq!(
                rows[1].reply_text.as_deref(),
                Some("Quarterly budget review at noon")
            );
            assert_eq!(rows[0].reply_sender, None);

            // Saved messages are local and skip deleted messages.
            use crate::repo::saved;
            assert!(saved::save(c, &ids[0], Some("A"), 50)?);
            assert!(!saved::save(c, &ids[2], Some("A"), 50)?);
            assert_eq!(saved::list(c, 10)?.len(), 1);
            assert!(get(c, &ids[0])?.unwrap().is_saved);
            assert!(saved::remove(c, &ids[0])?);
            assert!(saved::list(c, 10)?.is_empty());
            assert!(!get(c, &ids[0])?.unwrap().is_saved);

            // Read state of the other side.
            assert_eq!(read_by_others(c, &conv, "A")?, 0);
            apply_read_marker(c, &conv, "B", 3, 1)?;
            apply_read_marker(c, &conv, "A", 4, 1)?;
            assert_eq!(read_by_others(c, &conv, "A")?, 3);

            // Mute and pin.
            conversations::set_muted(c, &conv, true)?;
            conversations::set_pinned(c, &conv, true)?;
            let row = &conversations::list(c)?[0];
            assert!(row.is_muted && row.is_pinned);
            assert!(conversations::is_muted(c, &conv)?);
            Ok(())
        })
        .unwrap();
    }
}
