//! `audit_log` — security and administrative events (`docs/05` §10).

use crate::error::StoreError;
use qtonz_proto::DeviceId;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AuditRow {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub ts_ms: i64,
    pub category: String,
    pub action: String,
    #[ts(type = "string | null")]
    pub actor_device: Option<DeviceId>,
    pub actor_employee: Option<String>,
    pub subject: Option<String>,
    pub detail: Option<String>,
    pub severity: String,
}

#[allow(clippy::too_many_arguments)]
pub fn log(
    conn: &Connection,
    ts_ms: i64,
    category: &str,
    action: &str,
    actor_device: Option<&DeviceId>,
    actor_employee: Option<&str>,
    subject: Option<&str>,
    detail: Option<&str>,
    severity: &str,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO audit_log (ts_ms, category, action, actor_device, actor_employee, subject, detail, severity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![ts_ms, category, action, actor_device, actor_employee, subject, detail, severity],
    )?;
    Ok(())
}

pub fn recent(
    conn: &Connection,
    category: Option<&str>,
    limit: u32,
) -> Result<Vec<AuditRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT id, ts_ms, category, action, actor_device, actor_employee, subject, detail, severity
         FROM audit_log WHERE (?1 IS NULL OR category = ?1) ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = st.query_map(params![category, limit], |r| {
        Ok(AuditRow {
            id: r.get(0)?,
            ts_ms: r.get(1)?,
            category: r.get(2)?,
            action: r.get(3)?,
            actor_device: r.get(4)?,
            actor_employee: r.get(5)?,
            subject: r.get(6)?,
            detail: r.get(7)?,
            severity: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn log_and_filter() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            log(
                c,
                1,
                "security",
                "peer_auth_failed",
                None,
                None,
                Some("10.0.0.1"),
                None,
                "warn",
            )?;
            log(
                c,
                2,
                "admin",
                "device_revoked",
                Some(&DeviceId::from_bytes([1; 32])),
                Some("QT-1"),
                None,
                None,
                "info",
            )?;
            assert_eq!(recent(c, None, 10)?.len(), 2);
            let sec = recent(c, Some("security"), 10)?;
            assert_eq!(sec.len(), 1);
            assert_eq!(sec[0].action, "peer_auth_failed");
            Ok(())
        })
        .unwrap();
    }
}
