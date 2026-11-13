//! Messaging DTOs (conversations, messages, backups).

use qtonz_store::repo::conversations::ConversationRow;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use qtonz_store::backup::BackupInfo;
pub use qtonz_store::repo::messages::{MessageRow, ReactionRow};

/// A conversation as shown in the list: the stored row plus what the directory and
/// the live connections say about the other party.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConversationView {
    #[serde(flatten)]
    #[ts(flatten)]
    pub row: ConversationRow,
    /// For a DM: the other employee.
    pub peer_employee: Option<String>,
    /// Display name from the directory (falls back to the employee id).
    pub display_title: String,
    /// At least one device of the other party is connected right now.
    pub peer_connected: bool,
    /// The other side has read everything up to this Lamport value.
    #[ts(type = "number")]
    pub read_by_others: u64,
}

pub use qtonz_store::repo::messages::SearchHit;

/// This device's presence. `manual` is what the user chose; `effective` is what
/// peers see (an idle device that is set to "online" shows as "away").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OwnPresence {
    /// `online` | `away` | `busy` | `dnd`
    pub manual: String,
    pub effective: String,
    pub idle: bool,
}

/// What the desktop shell shows as a native notification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationContent {
    pub conversation_id: String,
    pub title: String,
    pub body: String,
}

/// Counters for the sync engine (diagnostics).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SyncStatus {
    /// Distinct events waiting for at least one device.
    pub pending_events: u32,
    #[ts(type = "number")]
    pub events_total: u64,
    pub conversations: u32,
}

/// One line of `qtonz-cli dump`: the raw event log, for comparing two devices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDump {
    pub id: String,
    pub author_device: String,
    pub author_employee: String,
    pub seq: u64,
    pub lamport: u64,
    pub created_ms: u64,
    pub kind: String,
    pub body_len: usize,
}
