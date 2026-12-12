//! Forward-only embedded migrations tracked by `PRAGMA user_version`.

use crate::error::StoreError;
use rusqlite::Connection;
use tracing::info;

const MIGRATIONS: &[(&str, &str)] = &[
    (
        "0001_initial",
        include_str!("../migrations/0001_initial.sql"),
    ),
    (
        "0002_reaction_tombstones",
        include_str!("../migrations/0002_reaction_tombstones.sql"),
    ),
    (
        "0003_device_presence",
        include_str!("../migrations/0003_device_presence.sql"),
    ),
    (
        "0004_broadcasts",
        include_str!("../migrations/0004_broadcasts.sql"),
    ),
    (
        "0005_channels",
        include_str!("../migrations/0005_channels.sql"),
    ),
    (
        "0006_reaction_notifications",
        include_str!("../migrations/0006_reaction_notifications.sql"),
    ),
    (
        "0007_deletions",
        include_str!("../migrations/0007_deletions.sql"),
    ),
    (
        "0008_message_revisions",
        include_str!("../migrations/0008_message_revisions.sql"),
    ),
    (
        "0009_employee_registrations",
        include_str!("../migrations/0009_employee_registrations.sql"),
    ),
    (
        "0010_app_versions",
        include_str!("../migrations/0010_app_versions.sql"),
    ),
    (
        "0011_name_changes",
        include_str!("../migrations/0011_name_changes.sql"),
    ),
    (
        "0012_conversation_avatar",
        include_str!("../migrations/0012_conversation_avatar.sql"),
    ),
    (
        "0013_message_actions",
        include_str!("../migrations/0013_message_actions.sql"),
    ),
    (
        "0014_file_workflow",
        include_str!("../migrations/0014_file_workflow.sql"),
    ),
    (
        "0015_one_reaction",
        include_str!("../migrations/0015_one_reaction.sql"),
    ),
];

pub const LATEST_VERSION: u32 = MIGRATIONS.len() as u32;

pub fn user_version(conn: &Connection) -> rusqlite::Result<u32> {
    conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        .map(|v| v as u32)
}

/// Apply pending migrations. Returns how many were applied.
pub fn run(conn: &Connection) -> Result<u32, StoreError> {
    let current = user_version(conn)?;
    if current > LATEST_VERSION {
        return Err(StoreError::NewerSchema {
            found: current,
            supported: LATEST_VERSION,
        });
    }
    let mut applied = 0;
    for (idx, (name, sql)) in MIGRATIONS.iter().enumerate() {
        let version = idx as u32 + 1;
        if version <= current {
            continue;
        }
        info!(migration = name, "applying");
        conn.execute_batch("BEGIN")?;
        if let Err(e) = conn.execute_batch(sql) {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(e.into());
        }
        conn.pragma_update(None, "user_version", version)?;
        conn.execute_batch("COMMIT")?;
        applied += 1;
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::{conversations, messages, notifications};
    use qtonz_proto::{ConversationId, DeviceId, EmployeeId, EventId};
    use rusqlite::params;

    /// A database from before "one reaction per person" (schema 14) in which one
    /// person has several reactions on a message, each with its notification: after
    /// the update the message shows the winning one, and one notification is left.
    #[test]
    fn several_reactions_of_one_person_become_one_when_the_database_is_updated() {
        let conn = Connection::open_in_memory().unwrap();
        for (_, sql) in &MIGRATIONS[..14] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 14).unwrap();
        let conv = ConversationId::for_dm(&EmployeeId::new("A"), &EmployeeId::new("B"));
        conversations::ensure_dm(&conn, &conv, "A", "B", 1).unwrap();
        let dev = DeviceId::digest(b"d");
        let msg = EventId::new();
        messages::insert(
            &conn,
            &messages::NewMessage {
                message_id: &msg,
                conversation_id: &conv,
                sender_employee: "A",
                sender_device: &dev,
                lamport: 1,
                created_ms: 1000,
                text: "hello",
                mentions_json: "[]",
                reply_to: None,
                has_attachments: false,
                send_state: "stored",
                received_ms: 1,
                forwarded_from: None,
            },
        )
        .unwrap();
        // B gave three, of which the fire was taken back; C gave one; D gave two
        // and took both back.
        for (who, emoji, lamport, removed) in [
            ("B", "👍", 5, 0),
            ("B", "❤️", 7, 0),
            ("B", "🔥", 9, 1),
            ("C", "👍", 3, 0),
            ("D", "👍", 4, 1),
            ("D", "🎉", 6, 1),
        ] {
            conn.execute(
                "INSERT INTO reactions (message_id, employee_id, emoji, lamport, created_ms, removed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![msg, who, emoji, lamport, 1000 + lamport, removed],
            )
            .unwrap();
        }
        for (i, (who, emoji, ts, read)) in [
            ("B", "👍", 1005, 1),
            ("B", "❤️", 1007, 0),
            ("B", "🔥", 1009, 0),
            ("C", "👍", 1003, 1),
            ("D", "👍", 1004, 1),
            ("D", "🎉", 1006, 0),
        ]
        .into_iter()
        .enumerate()
        {
            conn.execute(
                "INSERT INTO notifications (ts_ms, kind, conversation_id, message_id, title, is_read, actor, emoji, dedupe_key)
                 VALUES (?1, 'reaction', ?2, ?3, '', ?4, ?5, ?6, ?7)",
                params![ts, conv, msg, read, who, emoji, format!("old-{i}")],
            )
            .unwrap();
        }

        assert_eq!(run(&conn).unwrap(), LATEST_VERSION - 14);

        // The message: one reaction per person, the latest that was not taken back.
        let shown: Vec<(String, String)> = messages::get(&conn, &msg)
            .unwrap()
            .unwrap()
            .reactions
            .into_iter()
            .map(|r| (r.employee_id, r.emoji))
            .collect();
        assert_eq!(
            shown,
            vec![("C".into(), "👍".into()), ("B".into(), "❤️".into())]
        );
        assert_eq!(
            messages::reaction_in_force(&conn, &msg, "B").unwrap(),
            Some(("❤️".into(), 1007))
        );
        assert_eq!(messages::reaction_in_force(&conn, &msg, "D").unwrap(), None);
        // Nothing was taken out of the table: an older build reads the same rows.
        assert_eq!(
            messages::reactions_given(&conn, &msg, "B").unwrap(),
            vec!["👍".to_string(), "❤️".to_string()]
        );

        // The notifications: one per person; B's is the one of the heart (unread,
        // as it was), D's the newest of the two, C's untouched.
        let mut left: Vec<(String, String, bool)> = notifications::list(&conn, 10)
            .unwrap()
            .into_iter()
            .map(|n| (n.actor.unwrap(), n.emoji.unwrap(), n.is_read))
            .collect();
        left.sort();
        assert_eq!(
            left,
            vec![
                ("B".into(), "❤️".into(), false),
                ("C".into(), "👍".into(), true),
                ("D".into(), "🎉".into(), false),
            ]
        );
        // Running again changes nothing.
        assert_eq!(run(&conn).unwrap(), 0);
        assert_eq!(notifications::total(&conn).unwrap(), 3);
    }
}
