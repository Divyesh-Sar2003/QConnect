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
    /// Where its messages come from, for the badge: `direct` | `group` | `channel` |
    /// `notes` | `department` | `everyone` | `selected` | `unknown` (see
    /// [`crate::source`]).
    pub source: String,
    /// For a DM: the other employee.
    pub peer_employee: Option<String>,
    /// Display name from the directory (falls back to the employee id).
    pub display_title: String,
    /// At least one device of the other party is connected right now.
    pub peer_connected: bool,
    /// The other side has read everything up to this Lamport value.
    #[ts(type = "number")]
    pub read_by_others: u64,
    /// False for a group this employee has left or been removed from, and for a
    /// department channel whose department they are no longer in: its history stays
    /// readable, nothing can be sent.
    pub i_am_member: bool,
    /// For a department channel: the name of its department.
    pub department_name: Option<String>,
    /// This employee may write here now: a member, and not in a group where only
    /// administrators post. What the interface offers follows it; the rule itself is
    /// applied to every message by every device.
    pub can_post: bool,
    /// This employee's Notes to Self: a conversation with nobody else in it. It is
    /// the first entry of the list, cannot be deleted, muted, pinned or marked as
    /// unread, has no unread count and never notifies.
    #[serde(default)]
    pub is_notes: bool,
}

/// A department channel to create.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateChannelRequest {
    pub department_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

pub use qtonz_store::repo::attachments::AttachmentRow;
pub use qtonz_store::repo::broadcasts::BroadcastRow;

/// A broadcast as shown in the Broadcast screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastView {
    #[serde(flatten)]
    #[ts(flatten)]
    pub row: BroadcastRow,
    /// `everyone` | `department` | `selected` (see [`crate::source`]).
    pub source: String,
    /// Display name of the sender from the directory (falls back to the id).
    pub sender_name: String,
    /// Sent by this employee.
    pub mine: bool,
    /// Names of the addressed departments (department broadcasts only).
    pub department_names: Vec<String>,
    pub reactions: Vec<ReactionRow>,
    /// Files sent with it (empty once it is deleted), with their state on this device.
    pub attachments: Vec<AttachmentRow>,
    /// For a broadcast this device deleted for everyone: the other devices the
    /// deletion was sent to, and how many have confirmed it.
    pub deletion_targets: u32,
    pub deletion_confirmed: u32,
}

/// What to broadcast and to whom.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[ts(export)]
pub struct SendBroadcastRequest {
    /// `everyone` | `departments` | `selected`
    pub audience: String,
    /// Department ids (audience `departments`).
    #[serde(default)]
    pub departments: Vec<String>,
    /// Employee ids (audience `selected`).
    #[serde(default)]
    pub recipients: Vec<String>,
    /// May be empty when files are sent.
    pub text: String,
    /// Paths of files on this computer to send with it (at most ten; no programs or
    /// scripts).
    #[serde(default)]
    pub files: Vec<String>,
}

/// One recipient of a broadcast and what this device knows about them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastRecipientView {
    pub employee_id: String,
    pub display_name: String,
    pub department: Option<String>,
    /// A device of theirs is connected to this device right now.
    pub connected: bool,
    /// When this device learned that one of their devices stores the broadcast.
    /// `None`: not known here (they may still have it through someone else).
    #[ts(type = "number | null")]
    pub delivered_ms: Option<i64>,
    /// When they first read it, by the clock of their device.
    #[ts(type = "number | null")]
    pub read_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BroadcastStatus {
    pub broadcast: BroadcastView,
    pub recipients: Vec<BroadcastRecipientView>,
}
pub use qtonz_store::repo::groups::GroupMember;

pub use qtonz_store::repo::attachments::FileResponseRow;

/// A file this device received, as the Received Files screen lists it (`docs/11` §6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReceivedFileView {
    #[serde(flatten)]
    #[ts(flatten)]
    pub attachment: AttachmentRow,
    /// Display name of who sent it.
    pub sender_name: String,
    /// The person, group or channel it came in; "Notes to Self"; "Broadcast".
    pub conversation_title: String,
    /// `direct` | `group` | … (see [`crate::source`]).
    pub source: String,
    /// The file is on this computer no longer: neither the copy in Received Files
    /// nor the application's own. It can be downloaded again.
    pub missing: bool,
    /// The copy in Received Files was made and has since been moved or deleted,
    /// while the application still holds the file: it can be put back.
    pub copy_missing: bool,
    /// Where "Show in folder" leads: the copy in Received Files, or the
    /// application's own copy when there is none. `None` when `missing`.
    pub location: Option<String>,
    /// The message is still shown in its conversation on this computer.
    pub can_jump: bool,
    /// A program or script: shown in its folder, never opened from here.
    pub is_program: bool,
}

/// Where received files are placed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReceivedDirInfo {
    /// The folder in use now.
    pub path: String,
    /// `Received Files` in the operating system's Documents folder.
    pub default_path: String,
    /// The user chose a folder of their own.
    pub custom: bool,
}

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
    /// Measured rate, smoothed over the last samples so that the time remaining
    /// does not jump; 0 until the first sample. Transfers are not throttled: this
    /// is what the network and the two disks allow.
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
    /// In a channel everybody of the department is a `member`.
    pub my_role: Option<String>,
    /// `group` | `channel`. A channel has no permissions, roles or member
    /// management: `permissions` holds the defaults and means nothing there.
    pub kind: String,
    /// Display name of `created_by` from the directory.
    pub created_by_name: String,
    /// The picture as a `data:` URL (a small JPEG), if one is set.
    pub avatar: Option<String>,
    /// For a channel: the department its members are taken from.
    pub department_name: Option<String>,
    /// This employee may change the name, the description and the picture: an
    /// administrator of the group; for a channel its creator or a holder of a
    /// channel grant (`qtonz_sync::channel::may_manage`).
    pub can_edit: bool,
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
    /// `created` | `renamed` | `description` | `permissions` | `picture` |
    /// `picture_removed` | `added` | `removed` | `left` | `admin_granted` |
    /// `admin_revoked`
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

pub use qtonz_store::repo::notifications::NotificationRow;

/// A notification as the history shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NotificationView {
    #[serde(flatten)]
    #[ts(flatten)]
    pub row: NotificationRow,
    /// Display name of who did it (falls back to the employee id).
    pub actor_name: String,
    /// Where the message is, for the badge (see [`crate::source`]).
    pub source: String,
    /// The group or channel name, the other person of a direct conversation, or
    /// "Broadcast". Empty if the conversation is no longer on this device.
    pub place: String,
    /// The beginning of the message, as it reads now; `None` if it was deleted.
    pub excerpt: Option<String>,
}

/// One device a deletion for everyone was sent to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeletionTargetView {
    pub device_id: String,
    pub employee_id: String,
    pub display_name: String,
    pub device_name: String,
    /// Connected to this device right now.
    pub connected: bool,
    /// When that device confirmed the deletion. `None`: this device has not been
    /// told, which is all that is known about a computer that is off.
    #[ts(type = "number | null")]
    pub confirmed_ms: Option<i64>,
}

/// How far a deletion for everyone has got, as known to this device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeletionStatus {
    pub message_id: String,
    pub conversation_id: String,
    pub deleted_by: String,
    pub deleted_by_name: String,
    /// `author`: the sender deleted their own message. `group_admin`: an
    /// administrator of the group deleted it.
    pub kind: String,
    #[ts(type = "number")]
    pub deleted_ms: i64,
    /// The deletion was issued on this device, so `targets` is its list of the
    /// other devices. False elsewhere, where the list is empty.
    pub issued_here: bool,
    pub confirmed: u32,
    pub targets: Vec<DeletionTargetView>,
}

pub use qtonz_store::repo::saved::{SavedAttachment, SavedRow};

/// One conversation a message was forwarded into.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForwardSent {
    pub conversation_id: String,
    /// The new message there.
    pub message_id: String,
}

/// One conversation a message could not be forwarded into, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForwardFailure {
    pub conversation_id: String,
    pub reason: String,
}

/// What became of a forward (`docs/11` §4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ForwardOutcome {
    pub sent: Vec<ForwardSent>,
    pub failed: Vec<ForwardFailure>,
    /// Names of the files that were left out because they are not on this computer
    /// (not downloaded, or removed since): only a file this device holds can be
    /// passed on.
    pub skipped_files: Vec<String>,
}

/// What the desktop shell shows as a notification popup (`docs/11` §2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NotificationContent {
    pub conversation_id: String,
    /// `direct` | `group` | … (see [`crate::source`]); the title is worded from it.
    pub source: String,
    pub title: String,
    pub body: String,
    /// What kind of news this is, as the popup labels it and as the sound is
    /// chosen: `direct` | `group` | `channel` | `broadcast` | `mention` | `reply` |
    /// `reaction` | `file`.
    pub category: String,
    /// The label for the category: "Direct message", "Group message", …
    pub category_label: String,
    /// Who it is from.
    pub sender: String,
    /// The group, channel or department it is in; empty for a direct message.
    pub place: String,
    /// The message to open and scroll to.
    pub message_id: Option<String>,
    /// A sound is due (sounds on, not Do not disturb).
    pub sound: bool,
    /// Names this news: one popup is shown per key, however often it is reported.
    pub key: String,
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

/// One text a message has had (module F4). The revision number is the position in
/// the order the conflict rule uses, so every device holding the same edits shows
/// the same number for the same text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MessageRevision {
    pub revision: u32,
    /// The text the message was first sent with.
    pub original: bool,
    /// The text the message shows now.
    pub current: bool,
    pub text: String,
    /// When this text was written (the sending time for the original).
    #[ts(type = "number")]
    pub edited_ms: u64,
}
