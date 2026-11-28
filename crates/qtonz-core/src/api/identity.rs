//! Identity / enrollment / administration DTOs.

use qtonz_identity::authorization::AuthorizationSummary;
use qtonz_identity::documents::{ChannelGrant, DepartmentRecord, EmployeeRecord};
use qtonz_identity::keystore::Protection;
use qtonz_net::transport::PeerInfo;
use qtonz_store::repo::policy::{EnrollmentRow, PolicyAckRow};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One device of an employee, as this device knows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EmployeeDevice {
    pub device_id: String,
    pub fingerprint: String,
    pub device_name: String,
    pub platform: Option<String>,
    /// This is the device the application is running on.
    pub this_device: bool,
    /// An authenticated connection to it exists right now.
    pub connected: bool,
    /// `online` | `away` | `busy` | `dnd` while connected, otherwise `offline`.
    pub presence: String,
    /// When this device last had a live connection to it; `None` if never.
    #[ts(type = "number | null")]
    pub last_seen_ms: Option<i64>,
    #[ts(type = "number | null")]
    pub connected_since_ms: Option<i64>,
}

/// One row of the Active Employees screen. Every active employee of the directory
/// has one, whether or not any of their devices is reachable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EmployeeStatus {
    pub employee_id: String,
    pub display_name: String,
    pub department_id: String,
    pub department_name: String,
    pub designation: String,
    pub email: String,
    pub is_admin: bool,
    pub is_self: bool,
    /// The best presence among the employee's connected devices, else `offline`.
    /// Never taken from a stored value: a status other than `offline` means a live
    /// authenticated connection exists at this moment.
    pub presence: String,
    /// Latest `last_seen_ms` of their devices; `None` if never seen by this device.
    #[ts(type = "number | null")]
    pub last_seen_ms: Option<i64>,
    pub devices: Vec<EmployeeDevice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DocumentVersions {
    #[ts(type = "number")]
    pub directory: u64,
    #[ts(type = "number")]
    pub revocation: u64,
    #[ts(type = "number")]
    pub policy: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PendingSas {
    pub code: String,
    pub admin_fingerprint: String,
    pub admin_addr: String,
}

/// Profile ▸ Identity and the first-run wizard read this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct IdentityStatus {
    /// `none` | `pending` | `enrolled`
    pub state: String,
    pub is_admin: bool,
    pub org_id: Option<String>,
    pub org_name: Option<String>,
    pub employee_id: Option<String>,
    pub display_name: Option<String>,
    pub department_id: Option<String>,
    pub designation: Option<String>,
    pub device_id: String,
    pub fingerprint: String,
    pub key_protection: Protection,
    pub accept_enrollment: bool,
    /// This administrator device registers new employees by itself (`docs/10` §4).
    pub auto_register: bool,
    pub versions: DocumentVersions,
    pub pending_sas: Option<PendingSas>,
    pub pending_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateOrgRequest {
    pub org_name: String,
    pub display_name: String,
    pub department_id: String,
    pub department_name: String,
    pub designation: String,
    /// Protects the exported organization key file.
    pub export_passphrase: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateOrgResult {
    pub org_id: String,
    /// The ID allocated to the creator: always the first one.
    pub employee_id: String,
    pub export_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct JoinRequest {
    /// The name the person asks for. The employee ID is not asked for: the
    /// registration authority allocates it on approval.
    pub display_name: String,
    /// Administrator host/IP (optional: discovered devices are tried otherwise).
    pub admin_host: Option<String>,
    pub admin_port: Option<u16>,
    /// Pre-authorization token, if IT gave one.
    pub token: Option<String>,
    /// The designation the person gives for themself (sign-up, `docs/10` §3).
    #[serde(default)]
    pub designation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ImportOrgKeyRequest {
    pub path: String,
    pub passphrase: String,
    /// Required when this device is not enrolled yet (recovery on a fresh machine).
    pub employee_id: Option<String>,
    pub display_name: Option<String>,
    pub department_id: Option<String>,
    pub designation: Option<String>,
}

/// Admin ▸ Pending devices row: the stored request plus live-session info.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PendingEnrollment {
    pub row: EnrollmentRow,
    /// The designation the person typed when signing up; empty if none.
    pub requested_designation: String,
    /// Why this request was not registered automatically; empty if automatic
    /// registration is off.
    pub held_reason: String,
    /// The joining device is still connected and waiting.
    pub live: bool,
    #[ts(type = "number")]
    pub seconds_left: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeviceView {
    pub device_id: String,
    pub fingerprint: String,
    pub employee_id: String,
    pub display_name: String,
    pub device_name: String,
    pub platform: Option<String>,
    pub is_admin: bool,
    /// `active` | `revoked` | `expired`
    pub status: String,
    /// `active` | `blocked_local` | `revoked_by_policy`
    pub trust: String,
    pub connected: bool,
    pub revoked_reason: Option<String>,
    #[ts(type = "number | null")]
    pub last_seen_ms: Option<i64>,
    pub authorization: Option<AuthorizationSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DirectoryView {
    pub org_name: String,
    pub employees: Vec<EmployeeRecord>,
    pub departments: Vec<DepartmentRecord>,
    /// Who may create department channels, with the history of each grant. A grant
    /// without `revoked_ms` is in force.
    pub channel_grants: Vec<ChannelGrant>,
    pub devices: Vec<DeviceView>,
    pub versions: DocumentVersions,
    /// The administrator device (hex id) that allocates employee IDs, if any.
    pub registration_authority: Option<String>,
    /// This device is that authority.
    pub is_registration_authority: bool,
    /// The ID the next new employee will get.
    pub next_employee_id: String,
    /// Every ID ever allocated, including those of deactivated employees.
    pub registrations: Vec<qtonz_identity::documents::RegistrationRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConnectedPeer {
    pub info: PeerInfo,
    pub direction: String,
    pub remote: String,
    pub rtt_ms: u32,
    #[ts(type = "number")]
    pub connected_secs: u64,
}

/// Admin ▸ Propagation: which device acknowledged which version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PropagationRow {
    pub device_id: String,
    pub fingerprint: String,
    pub employee_id: String,
    pub device_name: String,
    pub connected: bool,
    pub acked: DocumentVersions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PropagationView {
    pub current: DocumentVersions,
    pub rows: Vec<PropagationRow>,
    pub acks_raw: Vec<PolicyAckRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PreAuthResult {
    pub employee_id: String,
    pub token: String,
    #[ts(type = "number")]
    pub expires_ms: u64,
}
