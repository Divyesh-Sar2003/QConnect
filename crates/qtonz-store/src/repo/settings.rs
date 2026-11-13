//! `local_settings` — small key/value store (JSON values).

use crate::error::StoreError;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};

pub fn get<T: DeserializeOwned>(conn: &Connection, key: &str) -> Result<Option<T>, StoreError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM local_settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match raw {
        Some(s) => Some(serde_json::from_str(&s)?),
        None => None,
    })
}

pub fn set<T: Serialize>(
    conn: &Connection,
    key: &str,
    value: &T,
    origin: &str,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO local_settings (key, value, origin, updated_ms) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, origin = excluded.origin, updated_ms = excluded.updated_ms",
        params![key, serde_json::to_string(value)?, origin, now_ms],
    )?;
    Ok(())
}

pub fn get_u64(conn: &Connection, key: &str) -> Result<u64, StoreError> {
    Ok(get::<u64>(conn, key)?.unwrap_or(0))
}
