//! Department channels: `channels`, `channel_grants` (migration 0005).
//!
//! A channel is a conversation of kind `channel` bound to one department. Unlike a
//! group, its member list is not the result of events: it is the set of active
//! employees of the department in this device's directory, written into
//! `conversation_members` by [`refresh_members`]. Rows of people who are no longer in
//! the department are removed, so "member" always means "member now".

use crate::error::StoreError;
use qtonz_proto::ConversationId;
use rusqlite::{params, Connection, OptionalExtension};

pub const KIND: &str = "channel";
/// A creation event may be this much older than the grant that allows it: the clocks
/// of the administrator's and the creator's computers are not the same clock.
pub const GRANT_CLOCK_TOLERANCE_MS: i64 = 10 * 60 * 1000;

/// Create the conversation row of a channel before its creating event is applied.
pub fn create_shell(
    conn: &Connection,
    conv: &ConversationId,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO conversations (conversation_id, kind, created_ms, updated_ms) VALUES (?1, 'channel', ?2, ?2)",
        params![conv, now_ms],
    )?;
    Ok(())
}

/// Has the creating event of this channel been applied here?
pub fn exists(conn: &Connection, conv: &ConversationId) -> Result<bool, StoreError> {
    Ok(department_of(conn, conv)?.is_some())
}

pub fn department_of(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT department_id FROM channels WHERE conversation_id = ?1",
            params![conv],
            |r| r.get(0),
        )
        .optional()?)
}

/// Store a channel. The conversation row must exist.
pub fn create(
    conn: &Connection,
    conv: &ConversationId,
    department_id: &str,
    name: &str,
    description: &str,
    created_by: &str,
    created_ms: u64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE conversations SET title = ?2, description = ?3, created_by = ?4 WHERE conversation_id = ?1",
        params![conv, name, description, created_by],
    )?;
    conn.execute(
        "INSERT INTO channels (conversation_id, department_id, created_by, created_ms) VALUES (?1, ?2, ?3, ?4)",
        params![conv, department_id, created_by, created_ms as i64],
    )?;
    Ok(())
}

/// Who created the channel, by its creating event.
pub fn created_by(conn: &Connection, conv: &ConversationId) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT created_by FROM channels WHERE conversation_id = ?1",
            params![conv],
            |r| r.get(0),
        )
        .optional()?)
}

/// When the channel was created, by the clock of the device that created it.
pub fn created_ms(conn: &Connection, conv: &ConversationId) -> Result<Option<u64>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT created_ms FROM channels WHERE conversation_id = ?1",
            params![conv],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .map(|v| v as u64))
}

/// Is `employee` an active administrator of the organization in this device's
/// directory?
pub fn is_org_admin(conn: &Connection, employee: &str) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM users WHERE employee_id = ?1 AND is_admin = 1 AND status = 'active'",
            params![employee],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Store the name, description and picture of a channel as its events define them.
pub fn set_meta(
    conn: &Connection,
    conv: &ConversationId,
    name: &str,
    description: &str,
    avatar: Option<&[u8]>,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE conversations SET title = ?2, description = ?3, avatar = ?4 WHERE conversation_id = ?1",
        params![conv, name, description, avatar],
    )?;
    Ok(())
}

/// Every channel stored here with its department.
pub fn all(conn: &Connection) -> Result<Vec<(ConversationId, String)>, StoreError> {
    let mut st = conn.prepare("SELECT conversation_id, department_id FROM channels")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Is `employee` an active member of `department` in this device's directory?
pub fn in_department(
    conn: &Connection,
    employee: &str,
    department: &str,
) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM users WHERE employee_id = ?1 AND department_id = ?2 AND status = 'active'",
            params![employee, department],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// What a refresh of a channel's member list changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MemberChange {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

impl MemberChange {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

/// Make the member list of a channel equal to the active employees of its department.
pub fn refresh_members(
    conn: &Connection,
    conv: &ConversationId,
    now_ms: i64,
) -> Result<MemberChange, StoreError> {
    let mut out = MemberChange::default();
    let Some(department) = department_of(conn, conv)? else {
        return Ok(out);
    };
    let wanted: Vec<String> = {
        let mut st = conn.prepare(
            "SELECT employee_id FROM users WHERE department_id = ?1 AND status = 'active' ORDER BY employee_id",
        )?;
        let rows = st.query_map(params![department], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let current = super::conversations::members(conn, conv)?;
    for gone in current.iter().filter(|m| !wanted.contains(m)) {
        conn.execute(
            "DELETE FROM conversation_members WHERE conversation_id = ?1 AND employee_id = ?2",
            params![conv, gone],
        )?;
        out.removed.push(gone.clone());
    }
    for new in wanted.iter().filter(|m| !current.contains(m)) {
        conn.execute(
            "INSERT OR IGNORE INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms)
             VALUES (?1, ?2, 'member', 0, ?3)",
            params![conv, new, now_ms],
        )?;
        out.added.push(new.clone());
    }
    Ok(out)
}

/// Replace the stored grants with those of a directory snapshot.
pub fn replace_grants(
    conn: &Connection,
    grants: &[(String, u64, Option<u64>)],
) -> Result<(), StoreError> {
    conn.execute("DELETE FROM channel_grants", [])?;
    let mut st = conn.prepare(
        "INSERT OR REPLACE INTO channel_grants (employee_id, granted_ms, revoked_ms) VALUES (?1, ?2, ?3)",
    )?;
    for (employee, granted, revoked) in grants {
        st.execute(params![
            employee,
            *granted as i64,
            revoked.map(|v| v as i64)
        ])?;
    }
    Ok(())
}

/// Was `employee` allowed to create a channel at `at_ms` (the creation time the event
/// states)? True if a grant covers that moment: issued before it (within the clock
/// tolerance) and not revoked by then. The answer for a given event does not change
/// when the grant is revoked later.
pub fn may_create(conn: &Connection, employee: &str, at_ms: u64) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM channel_grants WHERE employee_id = ?1 AND granted_ms - ?3 <= ?2
               AND (revoked_ms IS NULL OR ?2 < revoked_ms) LIMIT 1",
            params![employee, at_ms as i64, GRANT_CLOCK_TOLERANCE_MS],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::{conversations, directory};
    use crate::Store;

    fn user(c: &Connection, id: &str, dept: &str, status: &str) {
        directory::upsert_user(
            c,
            &directory::UserRow {
                employee_id: id.into(),
                display_name: id.into(),
                department_id: Some(dept.into()),
                designation: None,
                email: None,
                is_admin: false,
                status: status.into(),
                directory_version: 1,
            },
            1,
        )
        .unwrap();
    }

    #[test]
    fn members_follow_the_directory() {
        let s = Store::open_in_memory().unwrap();
        s.with_tx(|c| {
            user(c, "QT-A", "DEV", "active");
            user(c, "QT-B", "DEV", "active");
            user(c, "QT-C", "QA", "active");
            let conv = ConversationId::new();
            create_shell(c, &conv, 1)?;
            assert!(!exists(c, &conv)?);
            assert!(refresh_members(c, &conv, 1)?.is_empty(), "no channel yet");
            create(c, &conv, "DEV", "Releases", "", "QT-A", 5)?;
            assert_eq!(department_of(c, &conv)?.as_deref(), Some("DEV"));
            let ch = refresh_members(c, &conv, 2)?;
            assert_eq!(ch.added, vec!["QT-A", "QT-B"]);
            assert!(ch.removed.is_empty());
            assert!(refresh_members(c, &conv, 3)?.is_empty(), "nothing changed");

            // C moves in, B is deactivated, A moves out.
            user(c, "QT-C", "DEV", "active");
            user(c, "QT-B", "DEV", "deactivated");
            user(c, "QT-A", "QA", "active");
            let ch = refresh_members(c, &conv, 4)?;
            assert_eq!(ch.added, vec!["QT-C"]);
            assert_eq!(ch.removed, vec!["QT-A", "QT-B"]);
            assert_eq!(conversations::members(c, &conv)?, vec!["QT-C"]);
            assert!(in_department(c, "QT-C", "DEV")?);
            assert!(!in_department(c, "QT-B", "DEV")?, "deactivated");
            assert!(!in_department(c, "QT-A", "DEV")?);
            assert_eq!(all(c)?, vec![(conv, "DEV".to_string())]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_grant_covers_the_time_it_was_in_force() {
        let s = Store::open_in_memory().unwrap();
        s.with_tx(|c| {
            let t = 1_000_000_000u64;
            let tol = GRANT_CLOCK_TOLERANCE_MS as u64;
            assert!(!may_create(c, "QT-A", t)?);
            replace_grants(
                c,
                &[
                    ("QT-A".into(), t, None),
                    ("QT-B".into(), t, Some(t + 5_000)),
                ],
            )?;
            assert!(may_create(c, "QT-A", t)?);
            assert!(may_create(c, "QT-A", t + 999_999)?);
            assert!(may_create(c, "QT-A", t - tol)?, "clock a little behind");
            assert!(
                !may_create(c, "QT-A", t - tol - 1)?,
                "long before the grant"
            );
            assert!(!may_create(c, "QT-C", t)?, "never granted");
            // Revoked: valid before the revocation, not from it on.
            assert!(may_create(c, "QT-B", t + 4_999)?);
            assert!(!may_create(c, "QT-B", t + 5_000)?);
            // Granted again later: both periods count, the gap does not.
            replace_grants(
                c,
                &[
                    ("QT-B".into(), t, Some(t + 5_000)),
                    ("QT-B".into(), t + tol + 60_000, None),
                ],
            )?;
            assert!(may_create(c, "QT-B", t + 1)?);
            assert!(!may_create(c, "QT-B", t + 30_000)?);
            assert!(may_create(c, "QT-B", t + tol + 60_000)?);
            // A new directory replaces the list.
            replace_grants(c, &[])?;
            assert!(!may_create(c, "QT-B", t + 1)?);
            Ok(())
        })
        .unwrap();
    }
}
