//! `devices` and `trusted_peers` — verified authorizations and the trust decision the
//! TLS verifier consults.

use crate::error::StoreError;
use qtonz_proto::DeviceId;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeviceRow {
    #[ts(type = "string")]
    pub device_id: DeviceId,
    #[ts(type = "number[]")]
    pub pubkey: Vec<u8>,
    pub employee_id: String,
    pub device_name: String,
    pub platform: Option<String>,
    #[ts(type = "number[]")]
    pub auth_cert: Vec<u8>,
    #[ts(type = "number")]
    pub auth_serial: i64,
    #[ts(type = "number")]
    pub auth_issued_ms: i64,
    #[ts(type = "number | null")]
    pub auth_expires_ms: Option<i64>,
    /// `active` | `revoked` | `expired`
    pub status: String,
    pub revoked_reason: Option<String>,
    #[ts(type = "number | null")]
    pub last_seen_ms: Option<i64>,
    /// `active` | `blocked_local` | `revoked_by_policy`
    pub trust: String,
}

pub fn upsert_device(conn: &Connection, d: &DeviceRow, now_ms: i64) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO devices (device_id, pubkey, employee_id, device_name, platform, auth_cert, auth_serial,
                              auth_issued_ms, auth_expires_ms, status, first_seen_ms, updated_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
         ON CONFLICT(device_id) DO UPDATE SET pubkey = excluded.pubkey, employee_id = excluded.employee_id,
           device_name = excluded.device_name, platform = excluded.platform, auth_cert = excluded.auth_cert,
           auth_serial = excluded.auth_serial, auth_issued_ms = excluded.auth_issued_ms,
           auth_expires_ms = excluded.auth_expires_ms, status = excluded.status, updated_ms = excluded.updated_ms",
        params![
            d.device_id,
            d.pubkey,
            d.employee_id,
            d.device_name,
            d.platform,
            d.auth_cert,
            d.auth_serial,
            d.auth_issued_ms,
            d.auth_expires_ms,
            d.status,
            now_ms
        ],
    )?;
    conn.execute(
        "INSERT INTO trusted_peers (device_id, trust, updated_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT(device_id) DO UPDATE SET trust = CASE WHEN trusted_peers.trust = 'blocked_local' THEN trusted_peers.trust ELSE excluded.trust END,
           updated_ms = excluded.updated_ms",
        params![d.device_id, d.trust, now_ms],
    )?;
    Ok(())
}

const COLS: &str =
    "d.device_id, d.pubkey, d.employee_id, d.device_name, d.platform, d.auth_cert, d.auth_serial,
                    d.auth_issued_ms, d.auth_expires_ms, d.status, d.revoked_reason, d.last_seen_ms,
                    COALESCE(t.trust, 'active')";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DeviceRow> {
    Ok(DeviceRow {
        device_id: r.get(0)?,
        pubkey: r.get(1)?,
        employee_id: r.get(2)?,
        device_name: r.get(3)?,
        platform: r.get(4)?,
        auth_cert: r.get(5)?,
        auth_serial: r.get(6)?,
        auth_issued_ms: r.get(7)?,
        auth_expires_ms: r.get(8)?,
        status: r.get(9)?,
        revoked_reason: r.get(10)?,
        last_seen_ms: r.get(11)?,
        trust: r.get(12)?,
    })
}

pub fn get_device(
    conn: &Connection,
    device_id: &DeviceId,
) -> Result<Option<DeviceRow>, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM devices d LEFT JOIN trusted_peers t ON t.device_id = d.device_id WHERE d.device_id = ?1"),
            params![device_id],
            row,
        )
        .optional()?)
}

pub fn list_devices(conn: &Connection) -> Result<Vec<DeviceRow>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM devices d LEFT JOIN trusted_peers t ON t.device_id = d.device_id ORDER BY d.employee_id, d.device_name"
    ))?;
    let rows = st.query_map([], row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn set_device_status(
    conn: &Connection,
    device_id: &DeviceId,
    status: &str,
    reason: Option<&str>,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE devices SET status = ?2, revoked_reason = ?3, revoked_ms = CASE WHEN ?2 = 'revoked' THEN ?4 ELSE revoked_ms END, updated_ms = ?4 WHERE device_id = ?1",
        params![device_id, status, reason, now_ms],
    )?;
    let trust = if status == "active" {
        "active"
    } else {
        "revoked_by_policy"
    };
    conn.execute(
        "INSERT INTO trusted_peers (device_id, trust, updated_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT(device_id) DO UPDATE SET trust = CASE WHEN trusted_peers.trust = 'blocked_local' THEN trusted_peers.trust ELSE excluded.trust END, updated_ms = excluded.updated_ms",
        params![device_id, trust, now_ms],
    )?;
    Ok(())
}

pub fn set_local_block(
    conn: &Connection,
    device_id: &DeviceId,
    blocked: bool,
    now_ms: i64,
) -> Result<(), StoreError> {
    let trust = if blocked {
        "blocked_local".to_string()
    } else {
        match get_device(conn, device_id)? {
            Some(d) if d.status == "active" => "active".to_string(),
            _ => "revoked_by_policy".to_string(),
        }
    };
    conn.execute(
        "INSERT INTO trusted_peers (device_id, trust, updated_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT(device_id) DO UPDATE SET trust = excluded.trust, updated_ms = excluded.updated_ms",
        params![device_id, trust, now_ms],
    )?;
    Ok(())
}

pub fn touch_last_seen(
    conn: &Connection,
    device_id: &DeviceId,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE devices SET last_seen_ms = ?2 WHERE device_id = ?1",
        params![device_id, now_ms],
    )?;
    Ok(())
}

/// Devices whose authorization serial is not in `keep` are no longer part of the
/// directory: mark them revoked (never delete history).
pub fn mark_missing_as_revoked(
    conn: &Connection,
    keep_serials: &[i64],
    now_ms: i64,
) -> Result<usize, StoreError> {
    let list = keep_serials
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let sql = if list.is_empty() {
        "SELECT device_id FROM devices WHERE status = 'active'".to_string()
    } else {
        format!(
            "SELECT device_id FROM devices WHERE status = 'active' AND auth_serial NOT IN ({list})"
        )
    };
    let ids: Vec<DeviceId> = {
        let mut st = conn.prepare(&sql)?;
        let rows = st.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for id in &ids {
        set_device_status(conn, id, "revoked", Some("removed from directory"), now_ms)?;
    }
    Ok(ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    fn dev(n: u8, serial: i64) -> DeviceRow {
        DeviceRow {
            device_id: DeviceId::from_bytes([n; 32]),
            pubkey: vec![n; 32],
            employee_id: format!("QT-{n}"),
            device_name: "pc".into(),
            platform: Some("windows".into()),
            auth_cert: vec![1, 2, 3],
            auth_serial: serial,
            auth_issued_ms: 1,
            auth_expires_ms: None,
            status: "active".into(),
            revoked_reason: None,
            last_seen_ms: None,
            trust: "active".into(),
        }
    }

    #[test]
    fn upsert_status_block_and_prune() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            crate::repo::directory::upsert_user(
                c,
                &crate::repo::directory::UserRow {
                    employee_id: "QT-1".into(),
                    display_name: "A".into(),
                    department_id: None,
                    designation: None,
                    email: None,
                    is_admin: false,
                    status: "active".into(),
                    directory_version: 1,
                },
                1,
            )?;
            crate::repo::directory::upsert_user(
                c,
                &crate::repo::directory::UserRow {
                    employee_id: "QT-2".into(),
                    display_name: "B".into(),
                    department_id: None,
                    designation: None,
                    email: None,
                    is_admin: false,
                    status: "active".into(),
                    directory_version: 1,
                },
                1,
            )?;
            upsert_device(c, &dev(1, 10), 5)?;
            upsert_device(c, &dev(2, 11), 5)?;
            assert_eq!(list_devices(c)?.len(), 2);
            assert_eq!(
                get_device(c, &DeviceId::from_bytes([1; 32]))?
                    .unwrap()
                    .trust,
                "active"
            );

            set_device_status(
                c,
                &DeviceId::from_bytes([2; 32]),
                "revoked",
                Some("lost"),
                6,
            )?;
            let d2 = get_device(c, &DeviceId::from_bytes([2; 32]))?.unwrap();
            assert_eq!(d2.status, "revoked");
            assert_eq!(d2.trust, "revoked_by_policy");

            set_local_block(c, &DeviceId::from_bytes([1; 32]), true, 7)?;
            assert_eq!(
                get_device(c, &DeviceId::from_bytes([1; 32]))?
                    .unwrap()
                    .trust,
                "blocked_local"
            );
            // A directory refresh does not lift a local block.
            upsert_device(c, &dev(1, 10), 8)?;
            assert_eq!(
                get_device(c, &DeviceId::from_bytes([1; 32]))?
                    .unwrap()
                    .trust,
                "blocked_local"
            );
            set_local_block(c, &DeviceId::from_bytes([1; 32]), false, 9)?;
            assert_eq!(
                get_device(c, &DeviceId::from_bytes([1; 32]))?
                    .unwrap()
                    .trust,
                "active"
            );

            // Serial 10 stays, nothing else active remains → 0 newly revoked.
            assert_eq!(mark_missing_as_revoked(c, &[10], 10)?, 0);
            assert_eq!(mark_missing_as_revoked(c, &[], 11)?, 1);
            Ok(())
        })
        .unwrap();
    }
}
