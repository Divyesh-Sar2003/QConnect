//! `users` and `departments` — the employee directory as distributed by administrators.

use crate::error::StoreError;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UserRow {
    pub employee_id: String,
    pub display_name: String,
    pub department_id: Option<String>,
    pub designation: Option<String>,
    pub email: Option<String>,
    pub is_admin: bool,
    pub status: String,
    #[ts(type = "number")]
    pub directory_version: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DepartmentRow {
    pub department_id: String,
    pub name: String,
    pub description: Option<String>,
}

pub fn upsert_user(conn: &Connection, u: &UserRow, now_ms: i64) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO users (employee_id, display_name, department_id, designation, email, is_admin, status, directory_version, updated_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(employee_id) DO UPDATE SET display_name = excluded.display_name, department_id = excluded.department_id,
           designation = excluded.designation, email = excluded.email, is_admin = excluded.is_admin, status = excluded.status,
           directory_version = excluded.directory_version, updated_ms = excluded.updated_ms",
        params![
            u.employee_id,
            u.display_name,
            u.department_id,
            u.designation,
            u.email,
            u.is_admin as i64,
            u.status,
            u.directory_version,
            now_ms
        ],
    )?;
    Ok(())
}

pub fn list_users(conn: &Connection) -> Result<Vec<UserRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT employee_id, display_name, department_id, designation, email, is_admin, status, directory_version
         FROM users ORDER BY display_name",
    )?;
    let rows = st.query_map([], |r| {
        Ok(UserRow {
            employee_id: r.get(0)?,
            display_name: r.get(1)?,
            department_id: r.get(2)?,
            designation: r.get(3)?,
            email: r.get(4)?,
            is_admin: r.get::<_, i64>(5)? != 0,
            status: r.get(6)?,
            directory_version: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn upsert_department(
    conn: &Connection,
    d: &DepartmentRow,
    version: i64,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO departments (department_id, name, description, directory_version, updated_ms)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(department_id) DO UPDATE SET name = excluded.name, description = excluded.description,
           directory_version = excluded.directory_version, updated_ms = excluded.updated_ms",
        params![d.department_id, d.name, d.description, version, now_ms],
    )?;
    Ok(())
}

pub fn list_departments(conn: &Connection) -> Result<Vec<DepartmentRow>, StoreError> {
    let mut st =
        conn.prepare("SELECT department_id, name, description FROM departments ORDER BY name")?;
    let rows = st.query_map([], |r| {
        Ok(DepartmentRow {
            department_id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Remove rows that were not part of directory `version` (the snapshot is complete).
pub fn prune_older_than(conn: &Connection, version: i64) -> Result<(), StoreError> {
    conn.execute(
        "DELETE FROM users WHERE directory_version < ?1",
        params![version],
    )?;
    conn.execute(
        "DELETE FROM departments WHERE directory_version < ?1",
        params![version],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn users_and_departments_roundtrip_and_prune() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| {
            let u = UserRow {
                employee_id: "QT-1".into(),
                display_name: "A".into(),
                department_id: Some("DEV".into()),
                designation: None,
                email: None,
                is_admin: true,
                status: "active".into(),
                directory_version: 1,
            };
            upsert_user(c, &u, 1)?;
            upsert_user(
                c,
                &UserRow {
                    employee_id: "QT-2".into(),
                    display_name: "B".into(),
                    is_admin: false,
                    ..u.clone()
                },
                1,
            )?;
            upsert_department(
                c,
                &DepartmentRow {
                    department_id: "DEV".into(),
                    name: "Development".into(),
                    description: None,
                },
                1,
                1,
            )?;
            assert_eq!(list_users(c)?.len(), 2);
            // Version 2 only carries QT-1.
            upsert_user(
                c,
                &UserRow {
                    directory_version: 2,
                    ..u.clone()
                },
                2,
            )?;
            upsert_department(
                c,
                &DepartmentRow {
                    department_id: "DEV".into(),
                    name: "Dev".into(),
                    description: None,
                },
                2,
                2,
            )?;
            prune_older_than(c, 2)?;
            let users = list_users(c)?;
            assert_eq!(users.len(), 1);
            assert_eq!(users[0].employee_id, "QT-1");
            assert_eq!(list_departments(c)?[0].name, "Dev");
            Ok(())
        })
        .unwrap();
    }
}
