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
    /// False for a group this employee has left or been removed from: its history
    /// stays readable, nothing can be sent.
    pub i_am_member: bool,
}

pub use qtonz_store::repo::attachments::AttachmentRow;
pub use qtonz_store::repo::groups::GroupMember;

/// A download in progress (or waiting for a free slot).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransferView {
    /// SHA-256 of the file, hex.
    pub attachment_id: String,
    pub message_id: String,
    pub conversation_id: String,
    pub name: String,
    #[ts(type = "number")]
    pub total_bytes: u64,
    #[ts(type = "number")]
    pub done_bytes: u64,
    /// `queued` | `active`
    pub state: String,
    /// Measured rate of the last half second. Transfers are not throttled: this is
    /// what the network and the two disks allow.
    #[ts(type = "number")]
    pub bytes_per_sec: u64,
}

/// What members may do in a group (administrators may always do everything).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[ts(export)]
pub struct GroupPermissionsView {
    /// Members (not only administrators) may add people.
    pub allow_member_invite: bool,
    /// Members may post; when false only administrators can.
    pub allow_member_post: bool,
    /// People who join receive what was said before they joined.
    pub share_history_on_join: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GroupMemberView {
    pub employee_id: String,
    pub display_name: String,
    /// `admin` | `member`
    pub role: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GroupInfo {
    pub conversation_id: String,
    pub name: String,
    pub description: String,
    pub created_by: String,
    #[ts(type = "number")]
    pub created_ms: u64,
    pub permissions: GroupPermissionsView,
    pub members: Vec<GroupMemberView>,
    /// `admin` | `member`, or `None` if this employee is no longer in the group.
    pub my_role: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateGroupRequest {
    pub name: String,
    pub description: String,
    /// Employee ids; the creator is added automatically.
    pub members: Vec<String>,
    /// `None`: defaults, with history sharing taken from the organization policy.
    pub permissions: Option<GroupPermissionsView>,
}

/// A change to a group, shown as a line in the conversation ("Asha added Bob").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GroupNotice {
    pub id: String,
    #[ts(type = "number")]
    pub lamport: u64,
    #[ts(type = "number")]
    pub created_ms: u64,
    /// `created` | `renamed` | `description` | `permissions` | `added` | `removed` |
    /// `left` | `admin_granted` | `admin_revoked`
    pub kind: String,
    pub actor: String,
    /// The employee the change is about, if any.
    pub target: Option<String>,
    /// The new name, for `renamed` and `created`.
    pub text: Option<String>,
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
