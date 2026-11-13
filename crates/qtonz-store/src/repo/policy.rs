//! `policy_documents`, `revocations`, `policy_acks`, `enrollment_requests`.

use crate::error::StoreError;
use qtonz_proto::DeviceId;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/* ------------------------------------------------------- policy_documents */

pub struct PolicyDoc {
    pub kind: String,
    pub version: i64,
    pub payload: Vec<u8>,
    pub issued_ms: i64,
    pub issued_by_device: DeviceId,
    pub received_from: Option<DeviceId>,
}

/// Store a document; returns `false` if that version is already present.
pub fn insert_document(conn: &Connection, d: &PolicyDoc, now_ms: i64) -> Result<bool, StoreError> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO policy_documents (kind, version, payload, issued_ms, issued_by_device, received_ms, received_from, applied)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)",
        params![d.kind, d.version, d.payload, d.issued_ms, d.issued_by_device, now_ms, d.received_from],
    )?;
    Ok(n > 0)
}

pub fn latest_version(conn: &Connection, kind: &str) -> Result<i64, StoreError> {
    Ok(conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM policy_documents WHERE kind = ?1",
            params![kind],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub fn latest_document(
    conn: &Connection,
    kind: &str,
) -> Result<Option<(i64, Vec<u8>)>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT version, payload FROM policy_documents WHERE kind = ?1 ORDER BY version DESC LIMIT 1",
            params![kind],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/* ----------------------------------------------------------- revocations */

pub struct RevocationRow {
    pub auth_serial: i64,
    pub device_id: DeviceId,
    pub employee_id: String,
    pub reason: Option<String>,
    pub revoked_ms: i64,
}

/// Replace the materialized revocation set with the entries of list `version`.
pub fn replace_revocations(
    conn: &Connection,
    version: i64,
    rows: &[RevocationRow],
) -> Result<(), StoreError> {
    conn.execute("DELETE FROM revocations", [])?;
    for r in rows {
        conn.execute(
            "INSERT INTO revocations (auth_serial, device_id, employee_id, reason, revoked_ms, list_version) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![r.auth_serial, r.device_id, r.employee_id, r.reason, r.revoked_ms, version],
        )?;
    }
    Ok(())
}

pub fn is_serial_revoked(conn: &Connection, serial: i64) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM revocations WHERE auth_serial = ?1",
            params![serial],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn revoked_serials(conn: &Connection) -> Result<Vec<i64>, StoreError> {
    let mut st = conn.prepare("SELECT auth_serial FROM revocations")?;
    let rows = st.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/* ----------------------------------------------------------- policy_acks */

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PolicyAckRow {
    #[ts(type = "string")]
    pub device_id: DeviceId,
    pub kind: String,
    #[ts(type = "number")]
    pub version: i64,
    #[ts(type = "number")]
    pub acked_ms: i64,
}

pub fn record_ack(
    conn: &Connection,
    device_id: &DeviceId,
    kind: &str,
    version: i64,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO policy_acks (device_id, kind, version, acked_ms) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(device_id, kind) DO UPDATE SET version = MAX(policy_acks.version, excluded.version), acked_ms = excluded.acked_ms",
        params![device_id, kind, version, now_ms],
    )?;
    Ok(())
}

pub fn list_acks(conn: &Connection) -> Result<Vec<PolicyAckRow>, StoreError> {
    let mut st = conn.prepare("SELECT device_id, kind, version, acked_ms FROM policy_acks")?;
    let rows = st.query_map([], |r| {
        Ok(PolicyAckRow {
            device_id: r.get(0)?,
            kind: r.get(1)?,
            version: r.get(2)?,
            acked_ms: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/* ---------------------------------------------------- enrollment_requests */

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EnrollmentRow {
    pub request_id: String,
    #[ts(type = "string")]
    pub device_id: DeviceId,
    #[ts(type = "number[]")]
    pub device_pubkey: Vec<u8>,
    pub requested_employee: Option<String>,
    pub requested_name: Option<String>,
    pub device_name: Option<String>,
    pub platform: Option<String>,
    pub remote_addr: Option<String>,
    pub sas_code: Option<String>,
    /// pending | approved | rejected | expired
    pub state: String,
    pub decided_by: Option<String>,
    #[ts(type = "number")]
    pub created_ms: i64,
}

pub fn upsert_enrollment(conn: &Connection, e: &EnrollmentRow) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO enrollment_requests (request_id, device_id, device_pubkey, requested_employee, requested_name, device_name,
                                          platform, remote_addr, sas_code, state, created_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(request_id) DO UPDATE SET sas_code = excluded.sas_code, state = excluded.state, remote_addr = excluded.remote_addr",
        params![
            e.request_id.as_bytes(),
            e.device_id,
            e.device_pubkey,
            e.requested_employee,
            e.requested_name,
            e.device_name,
            e.platform,
            e.remote_addr,
            e.sas_code,
            e.state,
            e.created_ms
        ],
    )?;
    Ok(())
}

pub fn decide_enrollment(
    conn: &Connection,
    request_id: &str,
    state: &str,
    decided_by: &str,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE enrollment_requests SET state = ?2, decided_by = ?3, decided_ms = ?4 WHERE request_id = ?1",
        params![request_id.as_bytes(), state, decided_by, now_ms],
    )?;
    Ok(())
}

pub fn list_enrollments(
    conn: &Connection,
    state: Option<&str>,
) -> Result<Vec<EnrollmentRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT request_id, device_id, device_pubkey, requested_employee, requested_name, device_name, platform, remote_addr,
                sas_code, state, decided_by, created_ms
         FROM enrollment_requests WHERE (?1 IS NULL OR state = ?1) ORDER BY created_ms DESC",
    )?;
    let rows = st.query_map(params![state], |r| {
        let id: Vec<u8> = r.get(0)?;
        Ok(EnrollmentRow {
            request_id: String::from_utf8_lossy(&id).to_string(),
            device_id: r.get(1)?,
            device_pubkey: r.get(2)?,
            requested_employee: r.get(3)?,
            requested_name: r.get(4)?,
            device_name: r.get(5)?,
            platform: r.get(6)?,
            remote_addr: r.get(7)?,
            sas_code: r.get(8)?,
            state: r.get(9)?,
            decided_by: r.get(10)?,
            created_ms: r.get(11)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn documents_revocations_acks_enrollments() {
        let s = Store::open_in_memory().unwrap();
        let d = DeviceId::from_bytes([3; 32]);
        s.with_conn(|c| {
            let doc = PolicyDoc {
                kind: "directory_snapshot".into(),
                version: 1,
                payload: vec![9],
                issued_ms: 1,
                issued_by_device: d,
                received_from: None,
            };
            assert!(insert_document(c, &doc, 1)?);
            assert!(!insert_document(c, &doc, 2)?);
            assert!(insert_document(
                c,
                &PolicyDoc {
                    version: 2,
                    payload: vec![8],
                    ..doc
                },
                3
            )?);
            assert_eq!(latest_version(c, "directory_snapshot")?, 2);
            assert_eq!(latest_version(c, "policy_bundle")?, 0);
            assert_eq!(
                latest_document(c, "directory_snapshot")?.unwrap().1,
                vec![8]
            );

            replace_revocations(
                c,
                1,
                &[RevocationRow {
                    auth_serial: 42,
                    device_id: d,
                    employee_id: "QT-3".into(),
                    reason: None,
                    revoked_ms: 1,
                }],
            )?;
            assert!(is_serial_revoked(c, 42)?);
            assert!(!is_serial_revoked(c, 43)?);
            assert_eq!(revoked_serials(c)?, vec![42]);

            record_ack(c, &d, "policy_bundle", 3, 10)?;
            record_ack(c, &d, "policy_bundle", 2, 11)?; // older ack never lowers
            assert_eq!(list_acks(c)?[0].version, 3);

            let e = EnrollmentRow {
                request_id: "req-1".into(),
                device_id: d,
                device_pubkey: vec![3; 32],
                requested_employee: Some("QT-9".into()),
                requested_name: Some("Nine".into()),
                device_name: Some("pc".into()),
                platform: Some("linux".into()),
                remote_addr: Some("10.0.0.9:5".into()),
                sas_code: Some("123456".into()),
                state: "pending".into(),
                decided_by: None,
                created_ms: 1,
            };
            upsert_enrollment(c, &e)?;
            assert_eq!(list_enrollments(c, Some("pending"))?.len(), 1);
            decide_enrollment(c, "req-1", "approved", "QT-1", 2)?;
            assert!(list_enrollments(c, Some("pending"))?.is_empty());
            assert_eq!(
                list_enrollments(c, None)?[0].decided_by.as_deref(),
                Some("QT-1")
            );
            Ok(())
        })
        .unwrap();
    }
}
