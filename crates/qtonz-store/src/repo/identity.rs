//! `local_identity` — the single row describing this installation.

use crate::error::StoreError;
use qtonz_proto::{DeviceId, OrgId};
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalIdentity {
    pub device_id: DeviceId,
    pub device_pubkey: Vec<u8>,
    pub device_name: String,
    pub org_id: Option<OrgId>,
    pub org_pubkey: Option<Vec<u8>>,
    pub employee_id: Option<String>,
    pub auth_cert: Option<Vec<u8>>,
    pub enrollment_state: String,
    pub is_org_key_holder: bool,
    pub created_ms: i64,
    pub updated_ms: i64,
}

pub fn get(conn: &Connection) -> Result<Option<LocalIdentity>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT device_id, device_pubkey, device_name, org_id, org_pubkey, employee_id, auth_cert,
                    enrollment_state, is_org_key_holder, created_ms, updated_ms
             FROM local_identity WHERE id = 1",
            [],
            |r| {
                Ok(LocalIdentity {
                    device_id: r.get(0)?,
                    device_pubkey: r.get(1)?,
                    device_name: r.get(2)?,
                    org_id: r.get(3)?,
                    org_pubkey: r.get(4)?,
                    employee_id: r.get(5)?,
                    auth_cert: r.get(6)?,
                    enrollment_state: r.get(7)?,
                    is_org_key_holder: r.get::<_, i64>(8)? != 0,
                    created_ms: r.get(9)?,
                    updated_ms: r.get(10)?,
                })
            },
        )
        .optional()?)
}

/// Create the row if missing, otherwise refresh the device name. The key material is
/// never changed here: a different `device_id` on disk is a hard error.
pub fn ensure(
    conn: &Connection,
    device_id: &DeviceId,
    device_pubkey: &[u8],
    device_name: &str,
    now_ms: i64,
) -> Result<LocalIdentity, StoreError> {
    match get(conn)? {
        Some(existing) => {
            if existing.device_id != *device_id {
                return Err(StoreError::Internal(format!(
                    "database belongs to device {} but this installation's key is {}",
                    existing.device_id.short(),
                    device_id.short()
                )));
            }
            if existing.device_name != device_name {
                conn.execute(
                    "UPDATE local_identity SET device_name = ?1, updated_ms = ?2 WHERE id = 1",
                    params![device_name, now_ms],
                )?;
            }
            Ok(LocalIdentity {
                device_name: device_name.to_string(),
                ..existing
            })
        }
        None => {
            conn.execute(
                "INSERT INTO local_identity (id, device_id, device_pubkey, device_name, created_ms, updated_ms)
                 VALUES (1, ?1, ?2, ?3, ?4, ?4)",
                params![device_id, device_pubkey, device_name, now_ms],
            )?;
            Ok(get(conn)?.expect("row just inserted"))
        }
    }
}

/// Record the organization this device belongs to and its authorization.
#[allow(clippy::too_many_arguments)]
pub fn set_membership(
    conn: &Connection,
    org_id: &OrgId,
    org_pubkey: &[u8],
    employee_id: Option<&str>,
    auth_cert: Option<&[u8]>,
    enrollment_state: &str,
    is_org_key_holder: bool,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE local_identity SET org_id = ?1, org_pubkey = ?2, employee_id = ?3, auth_cert = ?4,
                enrollment_state = ?5, is_org_key_holder = ?6, updated_ms = ?7 WHERE id = 1",
        params![
            org_id,
            org_pubkey,
            employee_id,
            auth_cert,
            enrollment_state,
            is_org_key_holder as i64,
            now_ms
        ],
    )?;
    Ok(())
}

pub fn set_enrollment_state(conn: &Connection, state: &str, now_ms: i64) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE local_identity SET enrollment_state = ?1, updated_ms = ?2 WHERE id = 1",
        params![state, now_ms],
    )?;
    Ok(())
}

/// Forget the organization (leave / reset). Keys are handled by the caller.
pub fn clear_membership(conn: &Connection, now_ms: i64) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE local_identity SET org_id = NULL, org_pubkey = NULL, employee_id = NULL, auth_cert = NULL,
                enrollment_state = 'none', is_org_key_holder = 0, updated_ms = ?1 WHERE id = 1",
        params![now_ms],
    )?;
    Ok(())
}

/* ------------------------------------------------------- version history */

/// Record that `version` has started on this computer. Only its first start counts.
pub fn note_version(
    conn: &Connection,
    version: &str,
    build: &str,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT OR IGNORE INTO app_versions (version, build, first_run_ms) VALUES (?1, ?2, ?3)",
        params![version, build, now_ms],
    )?;
    Ok(())
}

/// The versions that have run here with the time each first started, oldest first.
pub fn version_history(conn: &Connection) -> Result<Vec<(String, i64)>, StoreError> {
    let mut st = conn
        .prepare("SELECT version, first_run_ms FROM app_versions ORDER BY first_run_ms, version")?;
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn ensure_creates_then_updates_name_and_rejects_other_key() {
        let s = Store::open_in_memory().unwrap();
        let id = DeviceId::from_bytes([1; 32]);
        s.with_conn(|c| {
            let a = ensure(c, &id, &[2u8; 32], "pc-a", 10)?;
            assert_eq!(a.enrollment_state, "none");
            let b = ensure(c, &id, &[2u8; 32], "pc-b", 20)?;
            assert_eq!(b.device_name, "pc-b");
            assert_eq!(get(c)?.unwrap().device_name, "pc-b");
            assert!(ensure(c, &DeviceId::from_bytes([9; 32]), &[2u8; 32], "x", 30).is_err());
            set_membership(
                c,
                &OrgId::from_bytes([5; 32]),
                &[6u8; 32],
                Some("QT-1"),
                Some(&[7u8; 4]),
                "enrolled",
                true,
                40,
            )?;
            let m = get(c)?.unwrap();
            assert_eq!(m.org_id, Some(OrgId::from_bytes([5; 32])));
            assert_eq!(m.employee_id.as_deref(), Some("QT-1"));
            assert!(m.is_org_key_holder);
            clear_membership(c, 50)?;
            assert_eq!(get(c)?.unwrap().enrollment_state, "none");
            Ok(())
        })
        .unwrap();
    }
}
