//! Active Employees: everyone in the signed directory with what this device knows
//! about them right now.
//!
//! Presence is never guessed and never remembered: an employee is shown as online,
//! away or busy only while an authenticated connection to one of their devices is
//! open, and the value is the one that device reported on it. Everything else is
//! "offline" with the time this device last had such a connection. That time is this
//! device's own observation; a colleague whose computer this one cannot reach shows
//! as offline here even if others can see them.

use crate::api::identity::{EmployeeDevice, EmployeeStatus};
use crate::app::AppCore;
use crate::chat::presence_name;
use qtonz_proto::hello::Presence;
use qtonz_proto::DeviceId;
use qtonz_store::repo::{devices as devices_repo, presence as presence_repo};
use std::collections::HashMap;
use tracing::warn;

pub const OFFLINE: &str = "offline";

/// Which presence represents an employee who has several devices connected: the
/// most available one wins (someone at their desk on one computer is reachable).
fn rank(p: Presence) -> u8 {
    match p {
        Presence::Online => 0,
        Presence::Busy => 1,
        Presence::DoNotDisturb => 2,
        Presence::Away => 3,
    }
}

impl AppCore {
    pub(crate) async fn note_connected(&self, device: DeviceId, presence: Presence) {
        let now = qtonz_store::now_ms();
        let name = presence_name(presence);
        if let Err(e) = self
            .store
            .run(move |c| presence_repo::connected(c, &device, name, now))
            .await
        {
            warn!("could not record the connection time: {e}");
        }
    }

    pub(crate) async fn note_seen(&self, device: DeviceId, presence: Option<Presence>) {
        let now = qtonz_store::now_ms();
        let name = presence.map(presence_name);
        if let Err(e) = self
            .store
            .run(move |c| presence_repo::seen(c, &device, name, now))
            .await
        {
            warn!("could not record last seen: {e}");
        }
    }

    /// Every active employee of the directory, sorted by name.
    pub async fn employees_active(&self) -> Vec<EmployeeStatus> {
        let snap = self.current_directory().await;
        let me = self.key.device_id();
        let my_employee = self.trust.local().employee_id.map(|e| e.to_string());
        let my_presence = self.presence.lock().unwrap().effective();
        let now = qtonz_store::now_ms();

        // Live state: the connection list and what each connection last reported.
        let reported = self.peer_presence.lock().unwrap().clone();
        let live: HashMap<DeviceId, Presence> = self
            .peers
            .connected()
            .await
            .into_iter()
            .map(|c| {
                let id = c.device_id();
                (
                    id,
                    reported.get(&id).copied().unwrap_or_else(|| c.presence()),
                )
            })
            .collect();

        let devices = self
            .store
            .run(devices_repo::list_devices)
            .await
            .unwrap_or_default();
        let seen: HashMap<DeviceId, presence_repo::PresenceRow> = self
            .store
            .run(presence_repo::list)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.device_id, r))
            .collect();

        let mut out: Vec<EmployeeStatus> = snap
            .employees
            .iter()
            .filter(|e| e.status == "active")
            .map(|e| {
                let is_self = my_employee.as_deref() == Some(e.employee_id.as_str());
                let mut best: Option<Presence> = None;
                let mut last_seen: Option<i64> = None;
                let mut devs: Vec<EmployeeDevice> = devices
                    .iter()
                    .filter(|d| d.employee_id == e.employee_id && d.status == "active")
                    .map(|d| {
                        let this_device = d.device_id == me;
                        let now_presence = if this_device {
                            Some(my_presence)
                        } else {
                            live.get(&d.device_id).copied()
                        };
                        let row = seen.get(&d.device_id);
                        let device_seen = match now_presence {
                            Some(_) => Some(now),
                            None => row.map(|r| r.last_seen_ms),
                        };
                        if let Some(p) = now_presence {
                            if best.is_none_or(|b| rank(p) < rank(b)) {
                                best = Some(p);
                            }
                        }
                        last_seen = last_seen.max(device_seen);
                        EmployeeDevice {
                            device_id: d.device_id.to_hex(),
                            fingerprint: d.device_id.fingerprint(),
                            device_name: d.device_name.clone(),
                            platform: d.platform.clone(),
                            this_device,
                            connected: now_presence.is_some(),
                            presence: now_presence.map_or(OFFLINE, presence_name).to_string(),
                            last_seen_ms: device_seen,
                            connected_since_ms: match (this_device, now_presence) {
                                (false, Some(_)) => row.and_then(|r| r.last_connected_ms),
                                _ => None,
                            },
                        }
                    })
                    .collect();
                // Connected devices first, then the most recently seen.
                devs.sort_by(|a, b| {
                    b.connected
                        .cmp(&a.connected)
                        .then(b.last_seen_ms.cmp(&a.last_seen_ms))
                });
                EmployeeStatus {
                    employee_id: e.employee_id.clone(),
                    display_name: e.display_name.clone(),
                    department_id: e.department_id.clone(),
                    department_name: snap
                        .departments
                        .iter()
                        .find(|d| d.department_id == e.department_id)
                        .map(|d| d.name.clone())
                        .unwrap_or_default(),
                    designation: e.designation.clone(),
                    email: e.email.clone(),
                    is_admin: e.is_admin,
                    is_self,
                    presence: best.map_or(OFFLINE, presence_name).to_string(),
                    last_seen_ms: last_seen,
                    devices: devs,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });
        out
    }
}
