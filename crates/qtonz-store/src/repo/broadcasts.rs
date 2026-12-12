//! Broadcasts: `broadcasts`, `broadcast_recipients` (migration 0004).
//!
//! A broadcast is a conversation with a fixed member list: the sender (role `admin`)
//! and the recipients named by its creating event (role `member`). Its one message is
//! a row of `messages` whose id equals the conversation id.

use crate::error::StoreError;
use qtonz_proto::{ConversationId, DeviceId};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const KIND_ALL: &str = "broadcast_all";
pub const KIND_DEPT: &str = "broadcast_dept";
pub const KIND_CUSTOM: &str = "broadcast_custom";

pub const AUDIENCE_EVERYONE: &str = "everyone";
pub const AUDIENCE_DEPARTMENTS: &str = "departments";
pub const AUDIENCE_SELECTED: &str = "selected";

/// Is `kind` (a value of `conversations.kind`) one of the broadcast kinds?
pub fn is_kind(kind: &str) -> bool {
    matches!(kind, KIND_ALL | KIND_DEPT | KIND_CUSTOM)
}

/// The conversation kind stored for an audience.
pub fn kind_of_audience(audience: &str) -> Option<&'static str> {
    Some(match audience {
        AUDIENCE_EVERYONE => KIND_ALL,
        AUDIENCE_DEPARTMENTS => KIND_DEPT,
        AUDIENCE_SELECTED => KIND_CUSTOM,
        _ => return None,
    })
}

/// Create the conversation row of a broadcast before its creating event is applied.
pub fn create_shell(
    conn: &Connection,
    conv: &ConversationId,
    kind: &str,
    now_ms: i64,
) -> Result<(), StoreError> {
    debug_assert!(is_kind(kind));
    conn.execute(
        "INSERT OR IGNORE INTO conversations (conversation_id, kind, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?3)",
        params![conv, kind, now_ms],
    )?;
    Ok(())
}

/// Has the creating event of this broadcast been applied here?
pub fn exists(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM broadcasts WHERE conversation_id = ?1",
            params![conv],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub struct NewBroadcast<'a> {
    pub conversation_id: &'a ConversationId,
    pub audience: &'a str,
    pub departments_json: &'a str,
    pub sender_employee: &'a str,
    pub sender_device: &'a DeviceId,
    pub recipients: &'a [String],
    pub directory_version: u64,
    pub created_ms: u64,
    pub lamport: u64,
}

/// Store a broadcast and its fixed member list. The conversation row must exist.
pub fn create(conn: &Connection, b: &NewBroadcast<'_>) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE conversations SET created_by = ?2 WHERE conversation_id = ?1",
        params![b.conversation_id, b.sender_employee],
    )?;
    conn.execute(
        "INSERT INTO broadcasts (conversation_id, audience, departments, sender_employee, sender_device, recipient_count, directory_version, created_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            b.conversation_id,
            b.audience,
            b.departments_json,
            b.sender_employee,
            b.sender_device,
            b.recipients.len() as i64,
            b.directory_version as i64,
            b.created_ms as i64
        ],
    )?;
    let mut member = conn.prepare(
        "INSERT OR IGNORE INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    member.execute(params![
        b.conversation_id,
        b.sender_employee,
        "admin",
        b.lamport as i64,
        b.created_ms as i64
    ])?;
    let mut recipient = conn.prepare(
        "INSERT OR IGNORE INTO broadcast_recipients (conversation_id, employee_id) VALUES (?1, ?2)",
    )?;
    for r in b.recipients {
        member.execute(params![
            b.conversation_id,
            r,
            "member",
            b.lamport as i64,
            b.created_ms as i64
        ])?;
        recipient.execute(params![b.conversation_id, r])?;
    }
    Ok(())
}

/// The device that authored the broadcast.
pub fn sender_device(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Option<DeviceId>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT sender_device FROM broadcasts WHERE conversation_id = ?1",
            params![conv],
            |r| r.get(0),
        )
        .optional()?)
}

/// Note that a device of `employee` stores the broadcast. Keeps the first time.
/// Returns whether anything changed (false for the sender or a stranger).
pub fn mark_delivered(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
    at_ms: i64,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "UPDATE broadcast_recipients SET delivered_ms = ?3
         WHERE conversation_id = ?1 AND employee_id = ?2 AND delivered_ms IS NULL",
        params![conv, employee, at_ms],
    )? > 0)
}

/// Note that `employee` has read the broadcast. Someone who read it has it, so this
/// also counts as delivered. Keeps the first time.
pub fn mark_read(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
    at_ms: i64,
) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "UPDATE broadcast_recipients SET read_ms = ?3, delivered_ms = COALESCE(delivered_ms, ?3)
         WHERE conversation_id = ?1 AND employee_id = ?2 AND read_ms IS NULL",
        params![conv, employee, at_ms],
    )? > 0)
}

/// One broadcast as stored on this device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastRow {
    #[ts(type = "string")]
    pub conversation_id: ConversationId,
    /// `broadcast_all` | `broadcast_dept` | `broadcast_custom`
    pub kind: String,
    /// `everyone` | `departments` | `selected`
    pub audience: String,
    pub departments: Vec<String>,
    pub sender_employee: String,
    #[ts(type = "number")]
    pub created_ms: u64,
    /// `None` once the sender deleted it.
    pub text: Option<String>,
    #[ts(type = "number | null")]
    pub edited_ms: Option<u64>,
    #[ts(type = "number | null")]
    pub deleted_ms: Option<u64>,
    /// stored | pending | delivered_some | delivered_all (meaningful on the sending device)
    pub send_state: String,
    pub recipient_count: u32,
    /// Recipients known by this device to store the broadcast.
    pub delivered_count: u32,
    /// Recipients whose read marker has arrived here.
    pub read_count: u32,
    /// Not yet read by this employee (always 0 for the sender).
    pub unread_count: u32,
}

const ROW_SQL: &str = "SELECT b.conversation_id, c.kind, b.audience, b.departments, b.sender_employee, b.created_ms,
        m.text, m.edited_ms, m.deleted_ms, COALESCE(m.send_state, 'stored'), b.recipient_count,
        (SELECT COUNT(*) FROM broadcast_recipients r WHERE r.conversation_id = b.conversation_id AND r.delivered_ms IS NOT NULL),
        (SELECT COUNT(*) FROM broadcast_recipients r WHERE r.conversation_id = b.conversation_id AND r.read_ms IS NOT NULL),
        c.unread_count
     FROM broadcasts b
     JOIN conversations c ON c.conversation_id = b.conversation_id
     LEFT JOIN messages m ON m.message_id = b.conversation_id";

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BroadcastRow> {
    Ok(BroadcastRow {
        conversation_id: r.get(0)?,
        kind: r.get(1)?,
        audience: r.get(2)?,
        departments: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
        sender_employee: r.get(4)?,
        created_ms: r.get::<_, i64>(5)? as u64,
        text: r.get(6)?,
        edited_ms: r.get::<_, Option<i64>>(7)?.map(|v| v as u64),
        deleted_ms: r.get::<_, Option<i64>>(8)?.map(|v| v as u64),
        send_state: r.get(9)?,
        recipient_count: r.get::<_, i64>(10)? as u32,
        delivered_count: r.get::<_, i64>(11)? as u32,
        read_count: r.get::<_, i64>(12)? as u32,
        unread_count: r.get::<_, i64>(13)? as u32,
    })
}

/// Broadcasts sent and received, newest first.
pub fn list(conn: &Connection, limit: u32) -> Result<Vec<BroadcastRow>, StoreError> {
    // Without the ones this employee removed from their own list.
    let mut st = conn.prepare(&format!(
        "{ROW_SQL} WHERE NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = b.conversation_id)
         ORDER BY b.created_ms DESC, b.conversation_id LIMIT ?1"
    ))?;
    let rows = st.query_map(params![limit], map_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, conv: &ConversationId) -> Result<Option<BroadcastRow>, StoreError> {
    Ok(conn
        .query_row(
            &format!("{ROW_SQL} WHERE b.conversation_id = ?1"),
            params![conv],
            map_row,
        )
        .optional()?)
}

/* ------------------------------------------------- removing from this device */

/// A broadcast is removed from this computer automatically once it is older than
/// this, if the user asked for that and has read it (`docs/11` §10).
pub const AUTO_CLEAR_AFTER_MS: i64 = 12 * 60 * 60 * 1000;

/// What the automatic clearing needs to know about a broadcast in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClearCandidate {
    pub conversation_id: ConversationId,
    /// Since when it is on this computer: when it was received here, or for one
    /// this employee sent, when it was sent.
    pub since_ms: i64,
    /// Received and not read yet.
    pub unread: bool,
}

/// Which of `list` the automatic clearing removes at `now_ms`: nothing while the
/// switch is off; otherwise every broadcast that has been here for more than twelve
/// hours and is not unread. An unread broadcast is never removed by itself,
/// however old it is, so nothing disappears unseen.
pub fn auto_clear_due(enabled: bool, now_ms: i64, list: &[ClearCandidate]) -> Vec<ConversationId> {
    if !enabled {
        return vec![];
    }
    list.iter()
        .filter(|b| !b.unread && now_ms.saturating_sub(b.since_ms) > AUTO_CLEAR_AFTER_MS)
        .map(|b| b.conversation_id)
        .collect()
}

/// Every broadcast still in this device's list, as the automatic clearing sees it.
pub fn clear_candidates(
    conn: &Connection,
    me: Option<&str>,
) -> Result<Vec<ClearCandidate>, StoreError> {
    let mut st = conn.prepare(
        "SELECT b.conversation_id, b.sender_employee, b.created_ms, m.received_ms, c.unread_count
         FROM broadcasts b
         JOIN conversations c ON c.conversation_id = b.conversation_id
         LEFT JOIN messages m ON m.message_id = b.conversation_id
         WHERE NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = b.conversation_id)",
    )?;
    let rows = st.query_map([], |r| {
        let sender: String = r.get(1)?;
        let created: i64 = r.get(2)?;
        let received: Option<i64> = r.get(3)?;
        let mine = me == Some(sender.as_str());
        Ok(ClearCandidate {
            conversation_id: r.get(0)?,
            since_ms: if mine {
                created
            } else {
                received.unwrap_or(created)
            },
            unread: !mine && r.get::<_, i64>(4)? > 0,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Remove a broadcast from this device's list. It is hidden here, as a message
/// deleted "for me" is: its event stays in the log, so synchronization goes on and
/// receiving it again changes nothing, and nobody is told. Returns whether it was
/// in the list (false for something that is not a broadcast or is already removed).
pub fn remove(conn: &Connection, conv: &ConversationId, now_ms: i64) -> Result<bool, StoreError> {
    if !exists(conn, conv)? {
        return Ok(false);
    }
    Ok(conn.execute(
        "INSERT OR IGNORE INTO hidden_messages (message_id, conversation_id, hidden_ms) VALUES (?1, ?1, ?2)",
        params![conv, now_ms],
    )? > 0)
}

/// Every broadcast still in this device's list, sent or received.
pub fn listed(conn: &Connection) -> Result<Vec<ConversationId>, StoreError> {
    let mut st = conn.prepare(
        "SELECT b.conversation_id FROM broadcasts b
         WHERE NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = b.conversation_id)",
    )?;
    let rows = st.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Whether this broadcast was removed from this device's list.
pub fn is_removed(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM hidden_messages WHERE message_id = ?1",
            params![conv],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Broadcasts this employee has not read yet.
pub fn unread_total(conn: &Connection) -> Result<u32, StoreError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM broadcasts b JOIN conversations c ON c.conversation_id = b.conversation_id WHERE c.unread_count > 0
           AND NOT EXISTS (SELECT 1 FROM hidden_messages h WHERE h.message_id = b.conversation_id)",
        [],
        |r| r.get::<_, i64>(0),
    )? as u32)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastRecipientRow {
    pub employee_id: String,
    #[ts(type = "number | null")]
    pub delivered_ms: Option<i64>,
    #[ts(type = "number | null")]
    pub read_ms: Option<i64>,
}

pub fn recipients(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Vec<BroadcastRecipientRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT employee_id, delivered_ms, read_ms FROM broadcast_recipients WHERE conversation_id = ?1 ORDER BY employee_id",
    )?;
    let rows = st.query_map(params![conv], |r| {
        Ok(BroadcastRecipientRow {
            employee_id: r.get(0)?,
            delivered_ms: r.get(1)?,
            read_ms: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn create_status_and_first_time_wins() {
        let s = Store::open_in_memory().unwrap();
        s.with_tx(|c| {
            let conv = ConversationId::new();
            let dev = DeviceId::digest(b"sender");
            create_shell(c, &conv, KIND_ALL, 10)?;
            assert!(!exists(c, &conv)?);
            create(
                c,
                &NewBroadcast {
                    conversation_id: &conv,
                    audience: AUDIENCE_EVERYONE,
                    departments_json: "[]",
                    sender_employee: "QT-A",
                    sender_device: &dev,
                    recipients: &["QT-B".to_string(), "QT-C".to_string()],
                    directory_version: 7,
                    created_ms: 100,
                    lamport: 1,
                },
            )?;
            assert!(exists(c, &conv)?);
            assert_eq!(sender_device(c, &conv)?, Some(dev));
            assert_eq!(
                crate::repo::conversations::members(c, &conv)?,
                vec!["QT-A", "QT-B", "QT-C"]
            );
            // The sender is not a recipient; a stranger changes nothing.
            assert!(!mark_delivered(c, &conv, "QT-A", 200)?);
            assert!(!mark_read(c, &conv, "QT-Z", 200)?);
            assert!(mark_delivered(c, &conv, "QT-B", 200)?);
            assert!(!mark_delivered(c, &conv, "QT-B", 300)?);
            // Reading implies delivery, and keeps an earlier delivery time.
            assert!(mark_read(c, &conv, "QT-B", 400)?);
            assert!(mark_read(c, &conv, "QT-C", 500)?);
            assert!(!mark_read(c, &conv, "QT-C", 600)?);
            let r = recipients(c, &conv)?;
            assert_eq!(r[0].delivered_ms, Some(200));
            assert_eq!(r[0].read_ms, Some(400));
            assert_eq!(r[1].delivered_ms, Some(500));
            assert_eq!(r[1].read_ms, Some(500));
            let row = get(c, &conv)?.unwrap();
            assert_eq!(row.kind, KIND_ALL);
            assert_eq!(
                (row.recipient_count, row.delivered_count, row.read_count),
                (2, 2, 2)
            );
            assert_eq!(row.text, None); // the message row is written by the sync engine
            assert_eq!(list(c, 10)?.len(), 1);
            // Removing the conversation removes everything that hangs on it.
            c.execute(
                "DELETE FROM conversations WHERE conversation_id = ?1",
                params![conv],
            )?;
            assert!(!exists(c, &conv)?);
            let left: i64 = c.query_row("SELECT COUNT(*) FROM broadcast_recipients", [], |r| {
                r.get(0)
            })?;
            assert_eq!(left, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn automatic_clearing_takes_read_broadcasts_older_than_twelve_hours() {
        let h = 60 * 60 * 1000;
        let now = 1_000 * h;
        let b = |since_ms: i64, unread: bool| ClearCandidate {
            conversation_id: ConversationId::new(),
            since_ms,
            unread,
        };
        let list = vec![
            b(now - 12 * h - 1, false), // just past twelve hours, read: goes
            b(now - 12 * h, false),     // exactly twelve hours: stays
            b(now - 12 * h + 1, false), // just short of it: stays
            b(now - 48 * h, true),      // two days old but unread: stays
            b(now - 48 * h, false),     // two days old, read (or sent): goes
            b(now + h, false),          // a clock set back: stays
            b(now, false),              // just arrived: stays
        ];
        assert_eq!(
            auto_clear_due(true, now, &list),
            vec![list[0].conversation_id, list[4].conversation_id]
        );
        // Switched off: nothing, whatever is in the list.
        assert!(auto_clear_due(false, now, &list).is_empty());
        assert!(auto_clear_due(true, now, &[]).is_empty());
        // Later the ones that were too young have their turn; the unread one never.
        let later = auto_clear_due(true, now + 14 * h, &list);
        assert_eq!(later.len(), 6);
        assert!(!later.contains(&list[3].conversation_id));
    }

    #[test]
    fn a_removed_broadcast_leaves_the_list_and_nothing_else() {
        let s = Store::open_in_memory().unwrap();
        s.with_tx(|c| {
            let dev = DeviceId::digest(b"sender");
            let mut ids = vec![];
            for (i, sender) in ["QT-A", "QT-B"].into_iter().enumerate() {
                let conv = ConversationId::new();
                create_shell(c, &conv, KIND_ALL, 10)?;
                create(
                    c,
                    &NewBroadcast {
                        conversation_id: &conv,
                        audience: AUDIENCE_EVERYONE,
                        departments_json: "[]",
                        sender_employee: sender,
                        sender_device: &dev,
                        recipients: &["QT-C".to_string()],
                        directory_version: 1,
                        created_ms: 100 + i as u64,
                        lamport: 1,
                    },
                )?;
                ids.push(conv);
            }
            // The second one was received by QT-A and is unread.
            c.execute(
                "UPDATE conversations SET unread_count = 1 WHERE conversation_id = ?1",
                params![ids[1]],
            )?;
            let seen = clear_candidates(c, Some("QT-A"))?;
            assert_eq!(seen.len(), 2);
            let of = |id: &ConversationId| seen.iter().find(|x| &x.conversation_id == id).unwrap();
            assert!(!of(&ids[0]).unread, "one's own is never unread");
            assert_eq!(of(&ids[0]).since_ms, 100, "sent: the time it was sent");
            assert!(of(&ids[1]).unread);
            assert_eq!(unread_total(c)?, 1);

            // Not a broadcast: nothing happens.
            assert!(!remove(c, &ConversationId::new(), 5)?);
            assert!(remove(c, &ids[1], 5)?);
            assert!(!remove(c, &ids[1], 6)?, "already removed");
            assert!(is_removed(c, &ids[1])? && !is_removed(c, &ids[0])?);
            assert_eq!(listed(c)?, vec![ids[0]]);
            assert_eq!(list(c, 10)?.len(), 1);
            assert_eq!(clear_candidates(c, Some("QT-A"))?.len(), 1);
            assert_eq!(unread_total(c)?, 0);
            // The broadcast itself, its recipients and its members are still stored.
            assert!(exists(c, &ids[1])? && get(c, &ids[1])?.is_some());
            assert_eq!(recipients(c, &ids[1])?.len(), 1);
            Ok(())
        })
        .unwrap();
    }
}
