//! `attachments` — the files named by messages. One row per (file, message); the
//! bytes live in the content-addressed attachment directory, not in the database.
//!
//! States: `remote` (only the metadata is here), `downloading`, `local` (the file is
//! on this device and verified), `failed` (the last attempt did not succeed).

use crate::error::StoreError;
use base64::Engine;
use qtonz_proto::{ContentHash, ConversationId, EventId};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const REMOTE: &str = "remote";
pub const DOWNLOADING: &str = "downloading";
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
    // The same file may already be on this device from another message.
    conn.execute(
        "UPDATE attachments SET state = 'local',
             local_path = (SELECT local_path FROM attachments o WHERE o.attachment_id = ?1 AND o.state = 'local' LIMIT 1),
             mime_sniffed = (SELECT mime_sniffed FROM attachments o WHERE o.attachment_id = ?1 AND o.state = 'local' LIMIT 1)
         WHERE attachment_id = ?1 AND message_id = ?2
           AND EXISTS (SELECT 1 FROM attachments o WHERE o.attachment_id = ?1 AND o.state = 'local')",
        params![a.attachment_id, a.message_id],
    )?;
    Ok(())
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
    /// `remote` | `downloading` | `local` | `failed`
    pub state: String,
    pub local_path: Option<String>,
}

const COLS: &str = "attachment_id, message_id, conversation_id, name, size, mime, mime_sniffed, width, height, thumb, state, local_path";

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
    })
}

pub fn for_message(conn: &Connection, message: &EventId) -> Result<Vec<AttachmentRow>, StoreError> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {COLS} FROM attachments WHERE message_id = ?1 ORDER BY rowid"
    ))?;
    let rows = st.query_map(params![message], map)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(
    conn: &Connection,
    attachment: &ContentHash,
    message: &EventId,
) -> Result<Option<AttachmentRow>, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM attachments WHERE attachment_id = ?1 AND message_id = ?2"),
            params![attachment, message],
            map,
        )
        .optional()?)
}

/// What a holder needs to answer a request: the file must be named by a message of
/// that conversation that has not been deleted, and be on this device.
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
               AND a.state = 'local' AND a.local_path IS NOT NULL LIMIT 1",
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

/// The file is on this device and verified: every message naming it now has it.
pub fn set_local(
    conn: &Connection,
    attachment: &ContentHash,
    path: &str,
    mime_sniffed: Option<&str>,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET state = 'local', local_path = ?2, mime_sniffed = ?3, verified_ms = ?4 WHERE attachment_id = ?1",
        params![attachment, path, mime_sniffed, now_ms],
    )?;
    Ok(())
}

/// Change the state of a file that is not on this device (`local` rows are left alone).
pub fn set_state(
    conn: &Connection,
    attachment: &ContentHash,
    state: &str,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET state = ?2 WHERE attachment_id = ?1 AND state != 'local'",
        params![attachment, state],
    )?;
    Ok(())
}

/// After a restart nothing is downloading any more; partial files stay for a resume.
pub fn reset_interrupted(conn: &Connection) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "UPDATE attachments SET state = 'remote' WHERE state = 'downloading'",
        [],
    )?)
}

/// Rows whose stored file has disappeared or been found damaged go back to `remote`.
pub fn forget_local(conn: &Connection, attachment: &ContentHash) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE attachments SET state = 'remote', local_path = NULL, verified_ms = NULL WHERE attachment_id = ?1",
        params![attachment],
    )?;
    Ok(())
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
    let mut st = conn.prepare_cached(
        "SELECT a.attachment_id, a.message_id, a.conversation_id, a.name, a.size, a.mime, a.mime_sniffed, a.width, a.height, a.thumb, a.state, a.local_path
         FROM attachments a JOIN messages m ON m.message_id = a.message_id
         WHERE a.conversation_id = ?1 AND m.deleted_ms IS NULL
           AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = m.message_id)
         ORDER BY m.lamport DESC, a.rowid LIMIT ?2",
    )?;
    let rows = st.query_map(params![conv, limit], map)?;
    Ok(rows.collect::<Result<_, _>>()?)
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

            set_state(c, &file, DOWNLOADING)?;
            assert_eq!(reset_interrupted(c)?, 1);
            set_state(c, &file, FAILED)?;
            assert_eq!(for_message(c, &m1)?[0].state, FAILED);

            set_local(c, &file, "C:/a/Plan _v2_.pdf", Some("application/pdf"), 9)?;
            set_state(c, &file, FAILED)?; // a local file is not downgraded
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

            // The same file in a second message is local at once.
            let m2 = message(c, &other, 1);
            insert(c, &new(&file, &m2, &other, &[]))?;
            let row = get(c, &file, &m2)?.unwrap();
            assert_eq!(row.state, LOCAL);
            assert_eq!(row.local_path.as_deref(), Some("C:/a/Plan _v2_.pdf"));
            assert!(servable(c, &other, &file)?.is_some());

            // A deleted message no longer gives access to its file.
            messages::apply_delete(c, &m1, "A", 5)?;
            assert!(servable(c, &conv, &file)?.is_none());
            assert!(!referenced(c, &conv, &file)?);
            assert!(for_conversation(c, &conv, 10)?.is_empty());
            assert_eq!(for_conversation(c, &other, 10)?.len(), 1);

            forget_local(c, &file)?;
            assert_eq!(get(c, &file, &m2)?.unwrap().state, REMOTE);
            Ok(())
        })
        .unwrap();
    }
}
