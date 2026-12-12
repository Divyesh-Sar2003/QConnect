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
