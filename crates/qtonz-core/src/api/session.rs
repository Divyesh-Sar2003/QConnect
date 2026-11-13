//! Application / session information shown in Profile and About.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppInfo {
    pub app_version: String,
    pub protocol_version: u16,
    pub os: String,
    pub arch: String,
    pub hostname: String,
    pub device_name: String,
    /// Hex device id (SHA-256 of the device public key).
    pub device_id: String,
    /// Human-checkable fingerprint of the device id.
    pub fingerprint: String,
    pub data_dir: String,
    pub config_path: String,
    pub logs_dir: String,
    pub db_path: String,
    /// Enrollment state; `none` until Phase 5 implements identities.
    pub enrollment_state: String,
}
