//! Group conversations: the stored result of replaying a group's control events
//! (`qtonz-sync::group`) — membership history with roles, name, description and the
//! history of its permissions.
//!
//! `conversation_members` holds one row per period in which an employee had one
//! role: `[joined_lamport, left_lamport)`. A role change closes one row and opens
//! the next, so "who was a member, and with which role, at Lamport value L" is a
//! single lookup. Rows with `left_lamport IS NULL` are the current members.

use crate::error::StoreError;
use qtonz_proto::ConversationId;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberInterval {
    pub employee_id: String,
    /// `admin` | `member`
    pub role: String,
    pub joined_lamport: u64,
    pub joined_ms: u64,
    pub left_lamport: Option<u64>,
    pub left_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GroupMeta {
    pub name: String,
    pub description: String,
    pub created_by: String,
    pub created_ms: u64,
    /// The picture (a small JPEG), if one is set.
    pub avatar: Option<Vec<u8>>,
}

/// Create the conversation row of a group before any of its events are applied.
pub fn create_shell(
    conn: &Connection,
    conv: &ConversationId,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO conversations (conversation_id, kind, created_ms, updated_ms) VALUES (?1, 'group', ?2, ?2)",
        params![conv, now_ms],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO groups (conversation_id, permissions, version, updated_ms) VALUES (?1, '{}', 0, ?2)",
        params![conv, now_ms],
    )?;
    Ok(())
}

/// `dm`, `group` or one of the broadcast kinds; `None` if the conversation is unknown.
pub fn kind(conn: &Connection, conv: &ConversationId) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT kind FROM conversations WHERE conversation_id = ?1",
            params![conv],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn intervals(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Vec<MemberInterval>, StoreError> {
    let mut st = conn.prepare(
        "SELECT employee_id, role, joined_lamport, joined_ms, left_lamport, left_ms FROM conversation_members
         WHERE conversation_id = ?1 ORDER BY employee_id, joined_lamport",
    )?;
    let rows = st.query_map(params![conv], |r| {
        Ok(MemberInterval {
            employee_id: r.get(0)?,
            role: r.get(1)?,
            joined_lamport: r.get::<_, i64>(2)? as u64,
            joined_ms: r.get::<_, i64>(3)? as u64,
            left_lamport: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
            left_ms: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The stored permission history (JSON written by `qtonz-sync`), `{}` if none.
pub fn permissions_json(conn: &Connection, conv: &ConversationId) -> Result<String, StoreError> {
    Ok(conn
        .query_row(
            "SELECT permissions FROM groups WHERE conversation_id = ?1",
            params![conv],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_else(|| "{}".into()))
}

/// Replace the materialized state of a group with the result of a replay.
pub fn replace_state(
    conn: &Connection,
    conv: &ConversationId,
    meta: &GroupMeta,
    intervals: &[MemberInterval],
    permissions_json: &str,
    version: u64,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE conversations SET title = ?2, description = ?3, created_by = ?4, updated_ms = ?5, avatar = ?6 WHERE conversation_id = ?1",
        params![
            conv,
            meta.name,
            meta.description,
            meta.created_by,
            now_ms,
            meta.avatar
        ],
    )?;
    conn.execute(
        "INSERT INTO groups (conversation_id, permissions, version, updated_ms) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(conversation_id) DO UPDATE SET permissions = excluded.permissions, version = excluded.version, updated_ms = excluded.updated_ms",
        params![conv, permissions_json, version as i64, now_ms],
    )?;
    conn.execute(
        "DELETE FROM conversation_members WHERE conversation_id = ?1",
        params![conv],
    )?;
    let mut st = conn.prepare(
        "INSERT INTO conversation_members (conversation_id, employee_id, role, joined_lamport, joined_ms, left_lamport, left_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for i in intervals {
        st.execute(params![
            conv,
            i.employee_id,
            i.role,
            i.joined_lamport as i64,
            i.joined_ms as i64,
            i.left_lamport.map(|v| v as i64),
            i.left_ms.map(|v| v as i64)
        ])?;
    }
    Ok(())
}

/// The role `employee` held at Lamport value `lamport`, if they were a member then.
pub fn role_at(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
    lamport: u64,
) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT role FROM conversation_members WHERE conversation_id = ?1 AND employee_id = ?2
               AND joined_lamport <= ?3 AND (left_lamport IS NULL OR ?3 < left_lamport)
             ORDER BY joined_lamport DESC LIMIT 1",
            params![conv, employee, lamport as i64],
            |r| r.get(0),
        )
        .optional()?)
}

/// When the employee first joined, and when they left for good (`None` in the second
/// place: still a member). `None` overall: never a member.
pub fn member_bounds(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
) -> Result<Option<(u64, Option<u64>)>, StoreError> {
    let row: Option<(Option<i64>, i64, Option<i64>)> = conn
        .query_row(
            "SELECT MIN(joined_lamport), SUM(left_lamport IS NULL), MAX(left_lamport) FROM conversation_members
             WHERE conversation_id = ?1 AND employee_id = ?2",
            params![conv, employee],
            |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0), r.get(2)?)),
        )
        .optional()?;
    Ok(match row {
        Some((Some(first), current, last_left)) => Some((
            first as u64,
            if current > 0 {
                None
            } else {
                last_left.map(|v| v as u64)
            },
        )),
        _ => None,
    })
}

/// Conversations in which `employee` is or ever was a member.
pub fn with_member_ever(
    conn: &Connection,
    employee: &str,
) -> Result<Vec<ConversationId>, StoreError> {
    let mut st = conn.prepare(
        "SELECT DISTINCT conversation_id FROM conversation_members WHERE employee_id = ?1",
    )?;
    let rows = st.query_map(params![employee], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GroupMember {
    pub employee_id: String,
    /// `admin` | `member`
    pub role: String,
}

pub fn current_members(
    conn: &Connection,
    conv: &ConversationId,
) -> Result<Vec<GroupMember>, StoreError> {
    let mut st = conn.prepare(
        "SELECT employee_id, role FROM conversation_members WHERE conversation_id = ?1 AND left_lamport IS NULL
         ORDER BY (role = 'admin') DESC, employee_id",
    )?;
    let rows = st.query_map(params![conv], |r| {
        Ok(GroupMember {
            employee_id: r.get(0)?,
            role: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Name, description, creator and picture as stored by the last replay.
pub fn meta(conn: &Connection, conv: &ConversationId) -> Result<Option<GroupMeta>, StoreError> {
    meta_of_kind(conn, conv, "group")
}

/// The same for a conversation of `kind` (`group` or `channel`): both keep their
/// name, description, creator and picture in the conversation row.
pub fn meta_of_kind(
    conn: &Connection,
    conv: &ConversationId,
    kind: &str,
) -> Result<Option<GroupMeta>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT title, description, created_by, created_ms, avatar FROM conversations WHERE conversation_id = ?1 AND kind = ?2",
            params![conv, kind],
            |r| {
                Ok(GroupMeta {
                    name: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    description: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    created_by: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    created_ms: r.get::<_, i64>(3)? as u64,
                    avatar: r.get(4)?,
                })
            },
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    fn iv(e: &str, role: &str, j: u64, l: Option<u64>) -> MemberInterval {
        MemberInterval {
            employee_id: e.into(),
            role: role.into(),
            joined_lamport: j,
            joined_ms: j,
            left_lamport: l,
            left_ms: l,
        }
    }

    #[test]
    fn state_roles_and_bounds() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            let conv = ConversationId::new();
            assert_eq!(kind(c, &conv)?, None);
            create_shell(c, &conv, 1)?;
            create_shell(c, &conv, 2)?;
            assert_eq!(kind(c, &conv)?.as_deref(), Some("group"));
            let meta_in = GroupMeta {
                name: "Design".into(),
                description: "d".into(),
                created_by: "A".into(),
                created_ms: 1,
                avatar: Some(vec![0xFF, 0xD8, 0xFF, 1]),
            };
            // A: admin from 1. B: member 1..5, admin 5..9, gone. C: member 3..4, back at 7.
            let ivs = vec![
                iv("A", "admin", 1, None),
                iv("B", "member", 1, Some(5)),
                iv("B", "admin", 5, Some(9)),
                iv("C", "member", 3, Some(4)),
                iv("C", "member", 7, None),
            ];
            replace_state(c, &conv, &meta_in, &ivs, "{\"x\":1}", 6, 10)?;
            assert_eq!(intervals(c, &conv)?, ivs);
            assert_eq!(permissions_json(c, &conv)?, "{\"x\":1}");
            assert_eq!(meta(c, &conv)?.unwrap().name, "Design");
            assert_eq!(meta(c, &conv)?.unwrap().avatar, meta_in.avatar);
            assert_eq!(meta_of_kind(c, &conv, "channel")?, None);
            let listed = super::super::conversations::list(c)?;
            assert_eq!(
                listed[0].avatar.as_deref(),
                Some("data:image/jpeg;base64,/9j/AQ==")
            );

            assert_eq!(role_at(c, &conv, "B", 4)?.as_deref(), Some("member"));
            assert_eq!(role_at(c, &conv, "B", 5)?.as_deref(), Some("admin"));
            assert_eq!(role_at(c, &conv, "B", 9)?, None);
            assert_eq!(role_at(c, &conv, "C", 5)?, None);
            assert_eq!(role_at(c, &conv, "C", 8)?.as_deref(), Some("member"));
            assert_eq!(role_at(c, &conv, "Z", 8)?, None);

            assert_eq!(member_bounds(c, &conv, "A")?, Some((1, None)));
            assert_eq!(member_bounds(c, &conv, "B")?, Some((1, Some(9))));
            assert_eq!(member_bounds(c, &conv, "C")?, Some((3, None)));
            assert_eq!(member_bounds(c, &conv, "Z")?, None);

            let cur = current_members(c, &conv)?;
            assert_eq!(cur.len(), 2);
            assert_eq!(cur[0].employee_id, "A");
            assert_eq!(with_member_ever(c, "B")?, vec![conv]);
            assert!(super::super::conversations::is_member(c, &conv, "C")?);
            assert!(!super::super::conversations::is_member(c, &conv, "B")?);
            Ok(())
        })
        .unwrap();
    }
}
