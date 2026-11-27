//! `device_presence` — what this device last observed of each other device over an
//! authenticated connection.

use crate::error::StoreError;
use qtonz_proto::DeviceId;
use rusqlite::{params, Connection};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceRow {
    pub device_id: DeviceId,
    pub last_connected_ms: Option<i64>,
    pub last_seen_ms: i64,
    pub last_presence: String,
}

/// An authenticated connection to `device` was established.
pub fn connected(
    conn: &Connection,
    device: &DeviceId,
    presence: &str,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO device_presence (device_id, last_connected_ms, last_seen_ms, last_presence)
         VALUES (?1, ?2, ?2, ?3)
         ON CONFLICT(device_id) DO UPDATE SET last_connected_ms = excluded.last_connected_ms,
             last_seen_ms = excluded.last_seen_ms, last_presence = excluded.last_presence",
        params![device, now_ms, presence],
    )?;
    Ok(())
}

/// The connection to `device` was alive at `now_ms` (a presence change, the moment
/// it closed, or this application shutting down). Never moves the time backwards.
pub fn seen(
    conn: &Connection,
    device: &DeviceId,
    presence: Option<&str>,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO device_presence (device_id, last_seen_ms, last_presence)
         VALUES (?1, ?2, COALESCE(?3, 'online'))
         ON CONFLICT(device_id) DO UPDATE SET
             last_seen_ms = MAX(last_seen_ms, excluded.last_seen_ms),
             last_presence = COALESCE(?3, last_presence)",
        params![device, now_ms, presence],
    )?;
    Ok(())
}

pub fn list(conn: &Connection) -> Result<Vec<PresenceRow>, StoreError> {
    let mut st = conn.prepare(
        "SELECT device_id, last_connected_ms, last_seen_ms, last_presence FROM device_presence",
    )?;
    let rows = st.query_map([], |r| {
        Ok(PresenceRow {
            device_id: r.get(0)?,
            last_connected_ms: r.get(1)?,
            last_seen_ms: r.get(2)?,
            last_presence: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_then_seen_never_goes_backwards() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrate::run(&conn).unwrap();
        let d = DeviceId::from_bytes([4; 32]);

        // Seen before any recorded connection (an upgrade while connected).
        seen(&conn, &d, None, 500).unwrap();
        assert_eq!(list(&conn).unwrap()[0].last_connected_ms, None);

        connected(&conn, &d, "online", 1_000).unwrap();
        seen(&conn, &d, Some("away"), 2_000).unwrap();
        // A late write with an older time changes nothing about the time.
        seen(&conn, &d, None, 1_500).unwrap();
        let rows = list(&conn).unwrap();
        assert_eq!(
            rows,
            vec![PresenceRow {
                device_id: d,
                last_connected_ms: Some(1_000),
                last_seen_ms: 2_000,
                last_presence: "away".into(),
            }]
        );

        // A new connection replaces both times.
        connected(&conn, &d, "busy", 9_000).unwrap();
        let r = &list(&conn).unwrap()[0];
        assert_eq!((r.last_connected_ms, r.last_seen_ms), (Some(9_000), 9_000));
        assert_eq!(r.last_presence, "busy");
    }
}
