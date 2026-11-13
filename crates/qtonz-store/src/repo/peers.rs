//! `peer_addresses`, `unknown_devices`, `connection_log`.

use crate::error::StoreError;
use qtonz_proto::DeviceId;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Where an address was learned (`docs/03` §7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AddressSource {
    Discovery,
    Relay,
    Pex,
    Manual,
    Inbound,
}

impl AddressSource {
    pub fn as_str(self) -> &'static str {
        match self {
            AddressSource::Discovery => "discovery",
            AddressSource::Relay => "relay",
            AddressSource::Pex => "pex",
            AddressSource::Manual => "manual",
            AddressSource::Inbound => "inbound",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "relay" => AddressSource::Relay,
            "pex" => AddressSource::Pex,
            "manual" => AddressSource::Manual,
            "inbound" => AddressSource::Inbound,
            _ => AddressSource::Discovery,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeerAddress {
    #[ts(type = "string")]
    pub device_id: DeviceId,
    pub ip: String,
    pub msg_port: u16,
    pub file_port: u16,
    pub source: AddressSource,
    #[ts(type = "number")]
    pub first_seen_ms: i64,
    #[ts(type = "number")]
    pub last_seen_ms: i64,
    #[ts(type = "number | null")]
    pub last_connected_ms: Option<i64>,
    pub success_count: u32,
    pub fail_count: u32,
    pub last_error: Option<String>,
}

pub fn upsert_address(
    conn: &Connection,
    device_id: &DeviceId,
    ip: &str,
    msg_port: u16,
    file_port: u16,
    source: AddressSource,
    now_ms: i64,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO peer_addresses (device_id, ip, msg_port, file_port, source, first_seen_ms, last_seen_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
         ON CONFLICT(device_id, ip, msg_port) DO UPDATE SET
           file_port = excluded.file_port,
           source = CASE WHEN peer_addresses.source = 'manual' THEN peer_addresses.source ELSE excluded.source END,
           last_seen_ms = excluded.last_seen_ms",
        params![device_id, ip, msg_port, file_port, source.as_str(), now_ms],
    )?;
    Ok(())
}

fn row_to_address(r: &rusqlite::Row<'_>) -> rusqlite::Result<PeerAddress> {
    Ok(PeerAddress {
        device_id: r.get(0)?,
        ip: r.get(1)?,
        msg_port: r.get::<_, i64>(2)? as u16,
        file_port: r.get::<_, i64>(3)? as u16,
        source: AddressSource::parse(&r.get::<_, String>(4)?),
        first_seen_ms: r.get(5)?,
        last_seen_ms: r.get(6)?,
        last_connected_ms: r.get(7)?,
        success_count: r.get::<_, i64>(8)? as u32,
        fail_count: r.get::<_, i64>(9)? as u32,
        last_error: r.get(10)?,
    })
}

const ADDR_COLS: &str = "device_id, ip, msg_port, file_port, source, first_seen_ms, last_seen_ms, last_connected_ms, success_count, fail_count, last_error";

/// Addresses for one device, best first (`docs/03` §7 dial order).
pub fn addresses_for(
    conn: &Connection,
    device_id: &DeviceId,
) -> Result<Vec<PeerAddress>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {ADDR_COLS} FROM peer_addresses WHERE device_id = ?1
         ORDER BY last_connected_ms DESC NULLS LAST, last_seen_ms DESC"
    ))?;
    let rows = st.query_map(params![device_id], row_to_address)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn all_addresses(conn: &Connection) -> Result<Vec<PeerAddress>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {ADDR_COLS} FROM peer_addresses ORDER BY device_id, last_seen_ms DESC"
    ))?;
    let rows = st.query_map([], row_to_address)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Record a connection attempt outcome for an address.
pub fn record_attempt(
    conn: &Connection,
    device_id: &DeviceId,
    ip: &str,
    msg_port: u16,
    success: bool,
    error: Option<&str>,
    now_ms: i64,
) -> Result<(), StoreError> {
    if success {
        conn.execute(
            "UPDATE peer_addresses SET last_connected_ms = ?4, success_count = success_count + 1, last_error = NULL
             WHERE device_id = ?1 AND ip = ?2 AND msg_port = ?3",
            params![device_id, ip, msg_port, now_ms],
        )?;
    } else {
        conn.execute(
            "UPDATE peer_addresses SET fail_count = fail_count + 1, last_error = ?4
             WHERE device_id = ?1 AND ip = ?2 AND msg_port = ?3",
            params![device_id, ip, msg_port, error],
        )?;
    }
    Ok(())
}

/// Drop addresses not seen for `max_age_ms` that never connected.
pub fn prune_addresses(
    conn: &Connection,
    now_ms: i64,
    max_age_ms: i64,
) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "DELETE FROM peer_addresses WHERE last_connected_ms IS NULL AND last_seen_ms < ?1",
        params![now_ms - max_age_ms],
    )?)
}

/* ------------------------------- unknown_devices ------------------------------ */

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UnknownDevice {
    #[ts(type = "string")]
    pub device_id: DeviceId,
    #[ts(type = "number[] | null")]
    pub pubkey: Option<Vec<u8>>,
    pub claimed_employee: Option<String>,
    pub claimed_name: Option<String>,
    pub last_ip: Option<String>,
    pub last_msg_port: Option<u16>,
    pub last_file_port: Option<u16>,
    #[ts(type = "number")]
    pub first_seen_ms: i64,
    #[ts(type = "number")]
    pub last_seen_ms: i64,
    pub seen_count: u32,
}

#[derive(Serialize, Deserialize)]
struct PortsJson {
    msg: u16,
    file: u16,
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_unknown_device(
    conn: &Connection,
    device_id: &DeviceId,
    pubkey: Option<&[u8]>,
    claimed_employee: Option<&str>,
    claimed_name: Option<&str>,
    ip: &str,
    msg_port: u16,
    file_port: u16,
    now_ms: i64,
) -> Result<(), StoreError> {
    let ports = serde_json::to_string(&PortsJson {
        msg: msg_port,
        file: file_port,
    })?;
    conn.execute(
        "INSERT INTO unknown_devices (device_id, pubkey, claimed_employee, claimed_name, last_ip, last_ports, first_seen_ms, last_seen_ms, seen_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, 1)
         ON CONFLICT(device_id) DO UPDATE SET
           pubkey = COALESCE(excluded.pubkey, unknown_devices.pubkey),
           claimed_employee = COALESCE(excluded.claimed_employee, unknown_devices.claimed_employee),
           claimed_name = COALESCE(excluded.claimed_name, unknown_devices.claimed_name),
           last_ip = excluded.last_ip,
           last_ports = excluded.last_ports,
           last_seen_ms = excluded.last_seen_ms,
           seen_count = unknown_devices.seen_count + 1",
        params![device_id, pubkey, claimed_employee, claimed_name, ip, ports, now_ms],
    )?;
    Ok(())
}

pub fn list_unknown_devices(conn: &Connection) -> Result<Vec<UnknownDevice>, StoreError> {
    let mut st = conn.prepare(
        "SELECT device_id, pubkey, claimed_employee, claimed_name, last_ip, last_ports, first_seen_ms, last_seen_ms, seen_count
         FROM unknown_devices ORDER BY last_seen_ms DESC",
    )?;
    let rows = st.query_map([], |r| {
        let ports: Option<String> = r.get(5)?;
        let parsed = ports.and_then(|p| serde_json::from_str::<PortsJson>(&p).ok());
        Ok(UnknownDevice {
            device_id: r.get(0)?,
            pubkey: r.get(1)?,
            claimed_employee: r.get(2)?,
            claimed_name: r.get(3)?,
            last_ip: r.get(4)?,
            last_msg_port: parsed.as_ref().map(|p| p.msg),
            last_file_port: parsed.as_ref().map(|p| p.file),
            first_seen_ms: r.get(6)?,
            last_seen_ms: r.get(7)?,
            seen_count: r.get::<_, i64>(8)? as u32,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn remove_unknown_device(conn: &Connection, device_id: &DeviceId) -> Result<bool, StoreError> {
    Ok(conn.execute(
        "DELETE FROM unknown_devices WHERE device_id = ?1",
        params![device_id],
    )? > 0)
}

/* -------------------------------- connection_log ------------------------------ */

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConnectionLogEntry {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub ts_ms: i64,
    #[ts(type = "string | null")]
    pub device_id: Option<DeviceId>,
    pub remote_addr: Option<String>,
    pub direction: String,
    pub phase: String,
    pub outcome: String,
    pub detail: Option<String>,
    pub duration_ms: Option<u32>,
}

#[allow(clippy::too_many_arguments)]
pub fn log_connection(
    conn: &Connection,
    ts_ms: i64,
    device_id: Option<&DeviceId>,
    remote_addr: Option<&str>,
    direction: &str,
    phase: &str,
    outcome: &str,
    detail: Option<&str>,
    duration_ms: Option<u32>,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO connection_log (ts_ms, device_id, remote_addr, direction, phase, outcome, detail, duration_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![ts_ms, device_id, remote_addr, direction, phase, outcome, detail, duration_ms],
    )?;
    Ok(())
}

pub fn recent_connections(
    conn: &Connection,
    limit: u32,
) -> Result<Vec<ConnectionLogEntry>, StoreError> {
    let mut st = conn.prepare(
        "SELECT id, ts_ms, device_id, remote_addr, direction, phase, outcome, detail, duration_ms
         FROM connection_log ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = st.query_map(params![limit], |r| {
        Ok(ConnectionLogEntry {
            id: r.get(0)?,
            ts_ms: r.get(1)?,
            device_id: r.get(2)?,
            remote_addr: r.get(3)?,
            direction: r.get(4)?,
            phase: r.get(5)?,
            outcome: r.get(6)?,
            detail: r.get(7)?,
            duration_ms: r.get::<_, Option<i64>>(8)?.map(|v| v as u32),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Keep only the newest `keep` rows.
pub fn trim_connection_log(conn: &Connection, keep: u32) -> Result<usize, StoreError> {
    Ok(conn.execute(
        "DELETE FROM connection_log WHERE id NOT IN (SELECT id FROM connection_log ORDER BY id DESC LIMIT ?1)",
        params![keep],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn addresses_upsert_order_and_prune() {
        let s = Store::open_in_memory().unwrap();
        let d = DeviceId::from_bytes([1; 32]);
        s.with_conn(|c| {
            upsert_address(
                c,
                &d,
                "10.0.0.5",
                37021,
                37022,
                AddressSource::Discovery,
                100,
            )?;
            upsert_address(c, &d, "10.0.1.5", 37021, 37022, AddressSource::Pex, 200)?;
            upsert_address(c, &d, "10.0.0.5", 37021, 37022, AddressSource::Relay, 300)?; // same key → update
            let all = addresses_for(c, &d)?;
            assert_eq!(all.len(), 2);
            assert_eq!(all[0].ip, "10.0.0.5"); // most recently seen first
            assert_eq!(all[0].source, AddressSource::Relay);
            assert_eq!(all[0].first_seen_ms, 100);
            record_attempt(c, &d, "10.0.1.5", 37021, true, None, 400)?;
            let all = addresses_for(c, &d)?;
            assert_eq!(all[0].ip, "10.0.1.5"); // connected wins
            assert_eq!(all[0].success_count, 1);
            record_attempt(c, &d, "10.0.0.5", 37021, false, Some("refused"), 500)?;
            assert_eq!(
                addresses_for(c, &d)?[1].last_error.as_deref(),
                Some("refused")
            );
            // prune: 10.0.0.5 never connected and is old
            assert_eq!(prune_addresses(c, 1_000_000, 1000)?, 1);
            assert_eq!(addresses_for(c, &d)?.len(), 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn unknown_devices_and_connection_log() {
        let s = Store::open_in_memory().unwrap();
        let d = DeviceId::from_bytes([7; 32]);
        s.with_conn(|c| {
            upsert_unknown_device(
                c,
                &d,
                Some(&[1u8; 32]),
                None,
                Some("Laptop"),
                "10.0.0.9",
                37021,
                37022,
                1,
            )?;
            upsert_unknown_device(
                c,
                &d,
                None,
                Some("QT-1"),
                None,
                "10.0.0.10",
                47021,
                47022,
                2,
            )?;
            let list = list_unknown_devices(c)?;
            assert_eq!(list.len(), 1);
            let u = &list[0];
            assert_eq!(u.seen_count, 2);
            assert_eq!(u.claimed_name.as_deref(), Some("Laptop"));
            assert_eq!(u.claimed_employee.as_deref(), Some("QT-1"));
            assert_eq!(u.last_ip.as_deref(), Some("10.0.0.10"));
            assert_eq!(u.last_msg_port, Some(47021));
            assert_eq!(u.pubkey.as_deref(), Some(&[1u8; 32][..]));
            assert!(remove_unknown_device(c, &d)?);
            assert!(list_unknown_devices(c)?.is_empty());

            for i in 0..10 {
                log_connection(
                    c,
                    i,
                    Some(&d),
                    Some("10.0.0.9:37021"),
                    "dial",
                    "tcp",
                    "fail",
                    Some("timeout"),
                    Some(3000),
                )?;
            }
            assert_eq!(recent_connections(c, 5)?.len(), 5);
            assert_eq!(trim_connection_log(c, 3)?, 7);
            assert_eq!(recent_connections(c, 100)?.len(), 3);
            Ok(())
        })
        .unwrap();
    }
}
