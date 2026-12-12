//! `attachments` — the files named by messages. One row per (file, message); the
//! bytes live in the content-addressed attachment directory, not in the database.
//!
//! States (`docs/11` §6):
//!
//! | State | Meaning on this device |
//! |---|---|
//! | `remote` | only the description is here: waiting for this device to accept |
//! | `declined` | the user declined it here (it can still be accepted) |
//! | `downloading` | accepted: waiting for a free slot, or being transferred |
//! | `paused` | the user paused the transfer; the partial file is kept |
//! | `interrupted` | the transfer stopped by itself (connection lost, application closed); the partial file is kept |
//! | `cancelled` | the user cancelled; the partial file was discarded |
//! | `failed` | the last attempt did not produce a file that matches |
//! | `local` | the file is on this device and verified |
//!
//! A state belongs to one row, that is to one file *in one message*: the same
//! bytes named by two messages are two requests, answered separately.
//!
//! Having the bytes is not the same as having accepted them somewhere. A row
//! becomes `local` in exactly three ways (`docs/11` §8, finding 4):
//!
//! 1. this device's own employee wrote the message ([`NewAttachment::own`],
//!    [`set_local`] after sending): they attached or forwarded the file themselves;
//! 2. the user accepted the file through that message and it was fetched from a
//!    member of that conversation and verified ([`set_local`]);
//! 3. the user accepted it through that message and the bytes were already on this
//!    device ([`accept_held`]): complete at once, nothing fetched.
//!
//! Only 1 and 2 set `verified_ms`, and only a row with `verified_ms` is given out
//! by the file server ([`servable`]). In case 3 nobody in that conversation has
//! shown that they hold the file: a message that merely names the hash of a file
//! from another conversation must not become a way to fetch it, even after its
//! recipient was talked into accepting it.

use crate::error::StoreError;
use base64::Engine;
use qtonz_proto::{ContentHash, ConversationId, EventId};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const REMOTE: &str = "remote";
pub const DECLINED: &str = "declined";
pub const DOWNLOADING: &str = "downloading";
pub const PAUSED: &str = "paused";
pub const INTERRUPTED: &str = "interrupted";
pub const CANCELLED: &str = "cancelled";
pub const LOCAL: &str = "local";
pub const FAILED: &str = "failed";

pub struct NewAttachment<'a> {
    pub attachment_id: &'a ContentHash,
    pub message_id: &'a EventId,
    pub conversation_id: &'a ConversationId,
    /// The sender's name for the file (display only).
    pub name: &'a str,
    /// What it is called on disk.
    pub safe_name: &'a str,
    pub size: u64,
    /// As declared by the sender; `mime_sniffed` is set once the file is here.
    pub mime: &'a str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub thumb: &'a [u8],
    /// The message was written by this device's own employee (on this or another
    /// of their devices). Only then may the row be `local` from the start.
    pub own: bool,
}

pub fn insert(conn: &Connection, a: &NewAttachment<'_>) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO attachments (attachment_id, message_id, conversation_id, name, safe_name, size, mime, width, height, thumb, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'remote')",
        params![
            a.attachment_id,
            a.message_id,
            a.conversation_id,
            a.name,
            a.safe_name,
            a.size as i64,
            a.mime,
            a.width,
            a.height,
            (!a.thumb.is_empty()).then_some(a.thumb),
        ],
    )?;
    // This employee's own message (a forward, or the same file sent again) naming
    // a file that is on this device: it is here, and theirs to share there. For a
    // message of anybody else the row waits for the user's answer even if the same
    // bytes are on disk: naming a hash obtains nothing.
    if a.own {
        conn.execute(
            "UPDATE attachments SET state = 'local',
                 local_path = (SELECT local_path FROM attachments o WHERE o.attachment_id = ?1 AND o.state = 'local' AND o.local_path IS NOT NULL LIMIT 1),
                 mime_sniffed = (SELECT mime_sniffed FROM attachments o WHERE o.attachment_id = ?1 AND o.state = 'local' AND o.local_path IS NOT NULL LIMIT 1),
                 verified_ms = COALESCE(
                   (SELECT MAX(verified_ms) FROM attachments o WHERE o.attachment_id = ?1 AND o.state = 'local'),
                   CAST(strftime('%s', 'now') AS INTEGER) * 1000)
             WHERE attachment_id = ?1 AND message_id = ?2 AND state = 'remote'
               AND EXISTS (SELECT 1 FROM attachments o WHERE o.attachment_id = ?1 AND o.state = 'local' AND o.local_path IS NOT NULL)",
            params![a.attachment_id, a.message_id],
        )?;
    }
    Ok(())
}

/// Where this device holds the bytes of a file, through any message: (stored path,
/// type found in the content). For completing an accepted request without a
/// transfer ([`accept_held`]); never a reason to serve the file.
pub fn held(
    conn: &Connection,
    attachment: &ContentHash,
) -> Result<Option<(String, Option<String>)>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT local_path, mime_sniffed FROM attachments
             WHERE attachment_id = ?1 AND state = 'local' AND local_path IS NOT NULL
             ORDER BY verified_ms IS NULL, rowid LIMIT 1",
            params![attachment],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// The user accepted (file, message) and the bytes are already on this device at
/// `path`: the request is complete without a transfer. `verified_ms` stays empty,
/// so the file server does not give the file out through this row ([`servable`]).
/// Returns whether the row changed.
pub fn accept_held(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
    path: &str,
    mime_sniffed: Option<&str>,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "UPDATE attachments SET state = 'local', local_path = ?3, mime_sniffed = ?4, verified_ms = NULL,
                transfer_error = NULL, partial_bytes = 0
         WHERE attachment_id = ?1 AND message_id = ?2 AND state != 'local'",
        params![attachment, message, path, mime_sniffed],
    )? > 0)
}

/// What one recipient answered about a file (`FileResponse`, `docs/11` §6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileResponseRow {
    pub employee_id: String,
    /// `accepted` | `declined` | `completed` | `failed` | `cancelled`
    pub status: String,
    /// When they answered, by the clock of their device.
    #[ts(type = "number")]
    pub created_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AttachmentRow {
    /// SHA-256 of the file, hex.
    #[ts(type = "string")]
    pub attachment_id: ContentHash,
    #[ts(type = "string")]
    pub message_id: EventId,
    #[ts(type = "string")]
    pub conversation_id: ConversationId,
    pub name: String,
    #[ts(type = "number")]
    pub size: u64,
    /// Declared by the sender.
    pub mime: String,
    /// Determined from the content once the file is on this device.
    pub mime_sniffed: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Small JPEG preview from the sender as a `data:` URL, if any.
    pub thumb: Option<String>,
    /// `remote` | `declined` | `downloading` | `paused` | `interrupted` |
    /// `cancelled` | `failed` | `local`
    pub state: String,
    pub local_path: Option<String>,
    /// The user's copy in Received Files, if one was made.
    pub received_path: Option<String>,
    /// When the verified download finished here. `None` for a file this device sent.
    #[ts(type = "number | null")]
    pub downloaded_ms: Option<i64>,
    /// Why the copy into Received Files could not be made (the file itself is here).
    pub copy_error: Option<String>,
    /// Why the last attempt failed or was interrupted.
    pub transfer_error: Option<String>,
    /// Bytes kept from a transfer that stopped (paused, interrupted, failed).
    #[ts(type = "number")]
    pub partial_bytes: u64,
    /// What the recipients answered, as known to this device.
    pub responses: Vec<FileResponseRow>,
}

/// The columns of [`map`], each with the table alias `a.`.
const COLS: &str = "a.attachment_id, a.message_id, a.conversation_id, a.name, a.size, a.mime, a.mime_sniffed, a.width, a.height, a.thumb, a.state, a.local_path, a.received_path, a.downloaded_ms, a.copy_error, a.transfer_error, a.partial_bytes";

fn map(r: &rusqlite::Row<'_>) -> rusqlite::Result<AttachmentRow> {
    let thumb: Option<Vec<u8>> = r.get(9)?;
    Ok(AttachmentRow {
        attachment_id: r.get(0)?,
        message_id: r.get(1)?,
        conversation_id: r.get(2)?,
        name: r.get(3)?,
        size: r.get::<_, i64>(4)? as u64,
        mime: r.get(5)?,
        mime_sniffed: r.get(6)?,
        width: r.get(7)?,
        height: r.get(8)?,
        thumb: thumb.map(|t| {
            format!(
                "data:image/jpeg;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(t)
            )
        }),
        state: r.get(10)?,
        local_path: r.get(11)?,
        received_path: r.get(12)?,
        downloaded_ms: r.get(13)?,
        copy_error: r.get(14)?,
        transfer_error: r.get(15)?,
        partial_bytes: r.get::<_, i64>(16)?.max(0) as u64,
        responses: Vec::new(),
    })
}

fn with_responses(
    conn: &Connection,
    mut rows: Vec<AttachmentRow>,
) -> Result<Vec<AttachmentRow>, StoreError> {
    for r in &mut rows {
        r.responses = responses(conn, &r.attachment_id, &r.message_id)?;
    }
    Ok(rows)
}

pub fn for_message(conn: &Connection, message: &EventId) -> Result<Vec<AttachmentRow>, StoreError> {
    let rows = {
        let mut st = conn.prepare_cached(&format!(
            "SELECT {COLS} FROM attachments a WHERE a.message_id = ?1 ORDER BY a.rowid"
        ))?;
        let rows = st.query_map(params![message], map)?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    with_responses(conn, rows)
}

pub fn get(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
) -> Result<Option<AttachmentRow>, StoreError> {
    let row = conn
        .query_row(
            &format!(
                "SELECT {COLS} FROM attachments a WHERE a.attachment_id = ?1 AND a.message_id = ?2"
            ),
            params![attachment, message],
            map,
        )
        .optional()?;
    Ok(with_responses(conn, row.into_iter().collect())?.pop())
}

/// What a holder needs to answer a request: the file must be named by a message of
/// that conversation that has not been deleted, and be on this device through that
/// message: sent in it by this employee, or fetched through it from a member of
/// that conversation (`verified_ms`; see the module documentation). Bytes that are
/// here through another conversation are not given out in this one.
/// Returns (display name, size, declared type, local path).
pub fn servable(
    conn: &Connection,
    conv: &ConversationId,
    attachment: &ContentHash,
) -> Result<Option<(String, u64, String, String)>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT a.name, a.size, COALESCE(a.mime_sniffed, a.mime), a.local_path FROM attachments a
             JOIN messages m ON m.message_id = a.message_id
             WHERE a.conversation_id = ?1 AND a.attachment_id = ?2 AND m.deleted_ms IS NULL
               AND a.state = 'local' AND a.local_path IS NOT NULL AND a.verified_ms IS NOT NULL LIMIT 1",
            params![conv, attachment],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?, r.get(3)?)),
        )
        .optional()?)
}

/// Is the file named by any live message of the conversation (whether or not the
/// bytes are here)?
pub fn referenced(
    conn: &Connection,
    conv: &ConversationId,
    attachment: &ContentHash,
) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM attachments a JOIN messages m ON m.message_id = a.message_id
             WHERE a.conversation_id = ?1 AND a.attachment_id = ?2 AND m.deleted_ms IS NULL LIMIT 1",
            params![conv, attachment],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The file of (file, message) is on this device and verified: this employee sent
/// it in that message, or it was fetched through that message. Only that row: the
/// same file named by another message is another request.
pub fn set_local(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
    path: &str,
    mime_sniffed: Option<&str>,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET state = 'local', local_path = ?3, mime_sniffed = ?4, verified_ms = ?5,
                transfer_error = NULL, partial_bytes = 0 WHERE attachment_id = ?1 AND message_id = ?2",
        params![attachment, message, path, mime_sniffed, now_ms],
    )?;
    Ok(())
}

/// Change the state of (file, message) while the file is not here through that
/// message (a `local` row is left alone).
pub fn set_state(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
    state: &str,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET state = ?3 WHERE attachment_id = ?1 AND message_id = ?2 AND state != 'local'",
        params![attachment, message, state],
    )?;
    Ok(())
}

/// The transfer of (file, message) stopped without a file, or the user answered
/// that request: record how (`declined`, `downloading`, `paused`, `interrupted`,
/// `cancelled`, `failed`), why, and how much of the partial file is kept. One row:
/// what is done about a file in one conversation says nothing about the same file
/// in another.
pub fn stop(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
    state: &str,
    error: Option<&str>,
    partial_bytes: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET state = ?3, transfer_error = ?4, partial_bytes = ?5
         WHERE attachment_id = ?1 AND message_id = ?2 AND state != 'local'",
        params![attachment, message, state, error, partial_bytes as i64],
    )?;
    Ok(())
}

/// Is a partial file of `attachment` still wanted by a request other than
/// `message` (one that is paused, interrupted or under way)? The partial file is
/// kept per file, so it is discarded only when no request needs it.
pub fn part_wanted_elsewhere(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM attachments WHERE attachment_id = ?1 AND message_id != ?2
               AND state IN ('downloading', 'paused', 'interrupted') LIMIT 1",
            params![attachment, message],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// After a restart nothing is downloading any more: what was on its way shows as
/// interrupted, and its partial file stays for a resume. A paused transfer stays
/// paused.
pub fn reset_interrupted(conn: &Connection) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "UPDATE attachments SET state = 'interrupted',
                transfer_error = 'The application was closed during the transfer'
         WHERE state = 'downloading'",
        [],
    )?)
}

/// Rows whose stored file has disappeared or been found damaged go back to `remote`
/// (every row of that file: the bytes are gone for all of them).
pub fn forget_local(conn: &Connection, attachment: &ContentHash) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET state = 'remote', local_path = NULL, verified_ms = NULL WHERE attachment_id = ?1",
        params![attachment],
    )?;
    Ok(())
}

/// The download of (file, message) finished at `now_ms`; `path` is the user's copy
/// in Received Files, or `None` with the reason in `error` when it could not be made.
pub fn set_received(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
    path: Option<&str>,
    error: Option<&str>,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET received_path = ?3, copy_error = ?4, downloaded_ms = COALESCE(downloaded_ms, ?5)
         WHERE attachment_id = ?1 AND message_id = ?2",
        params![attachment, message, path, error, now_ms],
    )?;
    Ok(())
}

/// Every copy in Received Files that was made of a file (one per message it was
/// downloaded through).
pub fn received_paths(
    conn: &Connection,
    attachment: &ContentHash,
) -> Result<Vec<String>, StoreError> {
    let mut st = conn.prepare(
        "SELECT received_path FROM attachments WHERE attachment_id = ?1 AND received_path IS NOT NULL",
    )?;
    let rows = st.query_map(params![attachment], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Files on this device that no live message names any more: every message that
/// carried them has been deleted for everyone. Returns (file, where it is stored).
pub fn orphaned_local(conn: &Connection) -> Result<Vec<(ContentHash, String)>, StoreError> {
    let mut st = conn.prepare(
        "SELECT DISTINCT a.attachment_id, a.local_path FROM attachments a
         JOIN messages m ON m.message_id = a.message_id
         WHERE a.local_path IS NOT NULL AND m.deleted_ms IS NOT NULL
           AND NOT EXISTS (
             SELECT 1 FROM attachments o JOIN messages om ON om.message_id = o.message_id
             WHERE o.attachment_id = a.attachment_id AND om.deleted_ms IS NULL)",
    )?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Every attachment in a conversation, newest message first (the "Files" list).
/// Not those of messages hidden on this device (deleted for me, or a deleted chat).
pub fn for_conversation(
    conn: &Connection,
    conv: &ConversationId,
    limit: u32,
) -> Result<Vec<AttachmentRow>, StoreError> {
    let rows = {
        let mut st = conn.prepare_cached(&format!(
            "SELECT {COLS}
             FROM attachments a JOIN messages m ON m.message_id = a.message_id
             WHERE a.conversation_id = ?1 AND m.deleted_ms IS NULL
               AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)
             ORDER BY m.lamport DESC, a.rowid LIMIT ?2"
        ))?;
        let rows = st.query_map(params![conv, limit], map)?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    with_responses(conn, rows)
}

/// A file this device downloaded, with what the Received Files screen says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedRow {
    pub attachment: AttachmentRow,
    pub sender_employee: String,
    /// `dm` | `group` | `channel` | `notes` | a broadcast kind.
    pub conversation_kind: String,
    pub conversation_title: Option<String>,
    /// The message is still shown in its conversation on this device.
    pub message_visible: bool,
}

/// Every file downloaded on this device whose message has not been deleted for
/// everyone, the most recently downloaded first.
pub fn received(conn: &Connection, limit: u32) -> Result<Vec<ReceivedRow>, StoreError> {
    let rows = {
        let mut st = conn.prepare(&format!(
            "SELECT {COLS}, m.sender_employee, c.kind, c.title,
                    NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)
             FROM attachments a
             JOIN messages m ON m.message_id = a.message_id
             JOIN conversations c ON c.conversation_id = a.conversation_id
             WHERE a.downloaded_ms IS NOT NULL AND m.deleted_ms IS NULL
             ORDER BY a.downloaded_ms DESC, a.rowid DESC LIMIT ?1"
        ))?;
        let rows = st.query_map(params![limit], |r| {
            Ok(ReceivedRow {
                attachment: map(r)?,
                sender_employee: r.get(17)?,
                conversation_kind: r.get(18)?,
                conversation_title: r.get(19)?,
                message_visible: r.get(20)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    Ok(rows)
}

/* ------------------------------------------------------------ responses */

/// One recipient's answer about a file of a message, as an event carries it.
pub struct NewResponse<'a> {
    pub attachment_id: &'a ContentHash,
    pub message_id: &'a EventId,
    pub conversation_id: &'a ConversationId,
    pub employee_id: &'a str,
    pub status: &'a str,
    pub lamport: u64,
    pub created_ms: u64,
    pub event_id: &'a EventId,
}

/// Record an answer. Per (file, message, employee) the one with the highest
/// `(lamport, created_ms, event_id)` stands, whatever order they arrive in.
/// Returns true if this one decided the state.
pub fn record_response(conn: &Connection, r: &NewResponse<'_>) -> Result<bool, StoreError> {
    let cur: Option<(i64, i64, EventId)> = conn
        .query_row(
            "SELECT lamport, created_ms, event_id FROM file_responses
             WHERE attachment_id = ?1 AND message_id = ?2 AND employee_id = ?3",
            params![r.attachment_id, r.message_id, r.employee_id],
            |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)),
        )
        .optional()?;
    let new = (r.lamport as i64, r.created_ms as i64, *r.event_id);
    if cur.is_some_and(|c| new <= c) {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO file_responses (attachment_id, message_id, employee_id, conversation_id, status, lamport, created_ms, event_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(attachment_id, message_id, employee_id) DO UPDATE SET
           status = excluded.status, lamport = excluded.lamport, created_ms = excluded.created_ms, event_id = excluded.event_id",
        params![
            r.attachment_id,
            r.message_id,
            r.employee_id,
            r.conversation_id,
            r.status,
            new.0,
            new.1,
            r.event_id
        ],
    )?;
    Ok(true)
}

/// The answers about a file of a message, in the order they were given.
pub fn responses(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
) -> Result<Vec<FileResponseRow>, StoreError> {
    let mut st = conn.prepare_cached(
        "SELECT employee_id, status, created_ms FROM file_responses
         WHERE attachment_id = ?1 AND message_id = ?2 ORDER BY lamport, created_ms, employee_id",
    )?;
    let rows = st.query_map(params![attachment, message], |r| {
        Ok(FileResponseRow {
            employee_id: r.get(0)?,
            status: r.get(1)?,
            created_ms: r.get::<_, i64>(2)? as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What `employee` last answered about a file of a message, if anything.
pub fn response_of(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
    employee: &str,
) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT status FROM file_responses WHERE attachment_id = ?1 AND message_id = ?2 AND employee_id = ?3",
            params![attachment, message, employee],
            |r| r.get(0),
        )
        .optional()?)
}

/// The answers go with their message (deleted for everyone) or with the view of
/// their conversation (rebuilt from the log).
pub fn forget_responses_of_message(conn: &Connection, message: &EventId) -> Result<(), StoreError> {
    conn.execute(
        "DELETE FROM file_responses WHERE message_id = ?1",
        params![message],
    )?;
    Ok(())
}

pub fn forget_responses_of_conversation(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<(), StoreError> {
    conn.execute(
        "DELETE FROM file_responses WHERE conversation_id = ?1",
        params![conv],
    )?;
    Ok(())
}

/// A file of a message as another message can carry it on: what the event says
/// about it, and where this device holds it, if it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarriedFile {
    pub attachment_id: ContentHash,
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// The sender's preview (JPEG bytes), empty without one.
    pub thumb: Vec<u8>,
    /// Where the verified file is on this device; `None` if it is not here.
    pub local_path: Option<String>,
}

/// The files of a message, in the order it names them (for forwarding).
pub fn carried(conn: &Connection, message: &EventId) -> Result<Vec<CarriedFile>, StoreError> {
    let mut st = conn.prepare_cached(
        "SELECT attachment_id, name, size, mime, width, height, thumb,
                CASE WHEN state = 'local' THEN local_path END
         FROM attachments WHERE message_id = ?1 ORDER BY rowid",
    )?;
    let rows = st.query_map(params![message], |r| {
        Ok(CarriedFile {
            attachment_id: r.get(0)?,
            name: r.get(1)?,
            size: r.get::<_, i64>(2)? as u64,
            mime: r.get(3)?,
            width: r.get(4)?,
            height: r.get(5)?,
            thumb: r.get::<_, Option<Vec<u8>>>(6)?.unwrap_or_default(),
            local_path: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::{conversations, messages};
    use crate::Store;
    use qtonz_proto::{DeviceId, EmployeeId};

    fn message(c: &Connection, conv: &ConversationId, lamport: u64) -> EventId {
        let id = EventId::new();
        messages::insert(
            c,
            &messages::NewMessage {
                message_id: &id,
                conversation_id: conv,
                sender_employee: "A",
                sender_device: &DeviceId::digest(b"d"),
                lamport,
                created_ms: lamport,
                text: "",
                mentions_json: "[]",
                reply_to: None,
                has_attachments: true,
                send_state: "stored",
                received_ms: 1,
                forwarded_from: None,
            },
        )
        .unwrap();
        id
    }

    fn new<'a>(
        id: &'a ContentHash,
        m: &'a EventId,
        conv: &'a ConversationId,
        thumb: &'a [u8],
    ) -> NewAttachment<'a> {
        NewAttachment {
            attachment_id: id,
            message_id: m,
            conversation_id: conv,
            name: "Plan (v2).pdf",
            safe_name: "Plan _v2_.pdf",
            size: 1234,
            mime: "application/pdf",
            width: None,
            height: None,
            thumb,
            own: false,
        }
    }

    #[test]
    fn states_serving_rules_and_shared_files() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            let conv = ConversationId::for_dm(&EmployeeId::new("A"), &EmployeeId::new("B"));
            let other = ConversationId::for_dm(&EmployeeId::new("A"), &EmployeeId::new("C"));
            conversations::ensure_dm(c, &conv, "A", "B", 1)?;
            conversations::ensure_dm(c, &other, "A", "C", 1)?;
            let file = ContentHash::digest(b"file");
            let m1 = message(c, &conv, 1);
            insert(c, &new(&file, &m1, &conv, &[0xFF, 0xD8, 0xFF]))?;
            insert(c, &new(&file, &m1, &conv, &[]))?; // idempotent
            let rows = for_message(c, &m1)?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].state, REMOTE);
            assert_eq!(
                rows[0].thumb.as_deref(),
                Some("data:image/jpeg;base64,/9j/")
            );
            assert_eq!(rows[0].name, "Plan (v2).pdf");

            // Named by the conversation, but not here yet: cannot be served.
            assert!(referenced(c, &conv, &file)?);
            assert!(
                !referenced(c, &other, &file)?,
                "another conversation does not name it"
            );
            assert!(servable(c, &conv, &file)?.is_none());

            // A restart: what was on its way is interrupted, what was paused stays so.
            set_state(c, &file, &m1, DOWNLOADING)?;
            assert_eq!(reset_interrupted(c)?, 1);
            let row = &for_message(c, &m1)?[0];
            assert_eq!(row.state, INTERRUPTED);
            assert!(row.transfer_error.is_some());
            stop(c, &file, &m1, PAUSED, None, 700)?;
            assert_eq!(reset_interrupted(c)?, 0);
            let row = &for_message(c, &m1)?[0];
            assert_eq!((row.state.as_str(), row.partial_bytes), (PAUSED, 700));
            assert!(row.transfer_error.is_none());
            stop(c, &file, &m1, FAILED, Some("checksum"), 0)?;
            let row = &for_message(c, &m1)?[0];
            assert_eq!(row.state, FAILED);
            assert_eq!(row.transfer_error.as_deref(), Some("checksum"));

            set_local(
                c,
                &file,
                &m1,
                "C:/a/Plan _v2_.pdf",
                Some("application/pdf"),
                9,
            )?;
            set_state(c, &file, &m1, FAILED)?; // a local file is not downgraded
            stop(c, &file, &m1, CANCELLED, None, 0)?; // nor by a late stop
            let row = &for_message(c, &m1)?[0];
            assert_eq!(row.state, LOCAL);
            assert!(
                row.transfer_error.is_none(),
                "cleared when the file is here"
            );
            let (name, size, mime, path) = servable(c, &conv, &file)?.unwrap();
            assert_eq!(
                (name.as_str(), size, mime.as_str(), path.as_str()),
                (
                    "Plan (v2).pdf",
                    1234,
                    "application/pdf",
                    "C:/a/Plan _v2_.pdf"
                )
            );
            assert!(
                servable(c, &other, &file)?.is_none(),
                "knowing the hash is not enough"
            );

            // The same file named by somebody else's message in another
            // conversation is a request of its own: it waits, although the bytes
            // are here, and the file is not given out there.
            let m2 = message(c, &other, 1);
            insert(c, &new(&file, &m2, &other, &[]))?;
            assert_eq!(get(c, &file, &m2)?.unwrap().state, REMOTE);
            assert!(servable(c, &other, &file)?.is_none());
            // Declined there: the first conversation is not touched.
            stop(c, &file, &m2, DECLINED, None, 0)?;
            assert_eq!(get(c, &file, &m2)?.unwrap().state, DECLINED);
            assert_eq!(get(c, &file, &m1)?.unwrap().state, LOCAL);
            assert!(!part_wanted_elsewhere(c, &file, &m1)?);
            stop(c, &file, &m2, PAUSED, None, 10)?;
            assert!(part_wanted_elsewhere(c, &file, &m1)?);
            assert!(!part_wanted_elsewhere(c, &file, &m2)?);
            // Accepted there: complete from the bytes that are here, shown as
            // received, and still not given out in that conversation.
            let (path, sniffed) = held(c, &file)?.unwrap();
            assert_eq!(path, "C:/a/Plan _v2_.pdf");
            assert!(accept_held(c, &file, &m2, &path, sniffed.as_deref())?);
            assert!(!accept_held(c, &file, &m2, &path, sniffed.as_deref())?);
            let row = get(c, &file, &m2)?.unwrap();
            assert_eq!(row.state, LOCAL);
            assert_eq!(row.local_path.as_deref(), Some("C:/a/Plan _v2_.pdf"));
            assert_eq!(row.partial_bytes, 0);
            assert!(
                servable(c, &other, &file)?.is_none(),
                "nobody there has shown that they hold it"
            );
            assert!(servable(c, &conv, &file)?.is_some());
            // This employee's own message naming it (a forward): here at once,
            // and theirs to give out there.
            let m3 = message(c, &other, 2);
            insert(
                c,
                &NewAttachment {
                    own: true,
                    ..new(&file, &m3, &other, &[])
                },
            )?;
            let row = get(c, &file, &m3)?.unwrap();
            assert_eq!(row.state, LOCAL);
            assert_eq!(row.local_path.as_deref(), Some("C:/a/Plan _v2_.pdf"));
            assert!(servable(c, &other, &file)?.is_some());
            // Their own message naming a file that is not here stays a request.
            let absent = ContentHash::digest(b"not here");
            insert(
                c,
                &NewAttachment {
                    own: true,
                    ..new(&absent, &m3, &other, &[])
                },
            )?;
            assert_eq!(get(c, &absent, &m3)?.unwrap().state, REMOTE);
            assert!(held(c, &absent)?.is_none());
            messages::apply_delete(c, &m3, "A", 6)?;
            assert!(servable(c, &other, &file)?.is_none());

            // Received Files: the row it was downloaded through, and only that one.
            assert!(received(c, 10)?.is_empty());
            set_received(
                c,
                &file,
                &m1,
                Some("D:/Docs/Received Files/B/Plan.pdf"),
                None,
                50,
            )?;
            set_received(c, &file, &m1, None, Some("disk full"), 99)?;
            let list = received(c, 10)?;
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].attachment.message_id, m1);
            assert_eq!(
                list[0].attachment.downloaded_ms,
                Some(50),
                "the first time stands"
            );
            assert_eq!(list[0].attachment.copy_error.as_deref(), Some("disk full"));
            assert_eq!(list[0].sender_employee, "A");
            assert_eq!(list[0].conversation_kind, "dm");
            assert!(list[0].message_visible);
            set_received(c, &file, &m1, Some("D:/x/Plan.pdf"), None, 120)?;
            assert_eq!(received_paths(c, &file)?, vec!["D:/x/Plan.pdf".to_string()]);

            // A deleted message no longer gives access to its file.
            messages::apply_delete(c, &m1, "A", 5)?;
            assert!(servable(c, &conv, &file)?.is_none());
            assert!(!referenced(c, &conv, &file)?);
            assert!(for_conversation(c, &conv, 10)?.is_empty());
            assert_eq!(for_conversation(c, &other, 10)?.len(), 1);
            assert!(received(c, 10)?.is_empty(), "nor is it listed as received");

            forget_local(c, &file)?;
            assert_eq!(get(c, &file, &m2)?.unwrap().state, REMOTE);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_latest_answer_of_each_recipient_stands() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            let conv = ConversationId::for_dm(&EmployeeId::new("A"), &EmployeeId::new("B"));
            conversations::ensure_dm(c, &conv, "A", "B", 1)?;
            let file = ContentHash::digest(b"file");
            let m = message(c, &conv, 1);
            insert(c, &new(&file, &m, &conv, &[]))?;
            let (e1, e2, e3) = (EventId::new(), EventId::new(), EventId::new());
            let answer = |who: &'static str, status: &'static str, lamport: u64, e: &EventId| {
                record_response(
                    c,
                    &NewResponse {
                        attachment_id: &file,
                        message_id: &m,
                        conversation_id: &conv,
                        employee_id: who,
                        status,
                        lamport,
                        created_ms: lamport * 10,
                        event_id: e,
                    },
                )
            };
            assert!(answer("B", "accepted", 2, &e1)?);
            assert!(answer("B", "completed", 4, &e3)?);
            // An older answer arriving late changes nothing, nor does the same again.
            assert!(!answer("B", "declined", 3, &e2)?);
            assert!(!answer("B", "completed", 4, &e3)?);
            assert!(answer("C", "declined", 3, &e2)?);
            let rows = get(c, &file, &m)?.unwrap().responses;
            assert_eq!(
                rows.iter()
                    .map(|r| (r.employee_id.as_str(), r.status.as_str()))
                    .collect::<Vec<_>>(),
                vec![("C", "declined"), ("B", "completed")]
            );
            assert_eq!(
                response_of(c, &file, &m, "B")?.as_deref(),
                Some("completed")
            );
            assert_eq!(response_of(c, &file, &m, "Z")?, None);
            // Deleted for everyone: the answers go with the message.
            messages::apply_delete(c, &m, "A", 9)?;
            assert!(responses(c, &file, &m)?.is_empty());
            Ok(())
        })
        .unwrap();
    }
}
