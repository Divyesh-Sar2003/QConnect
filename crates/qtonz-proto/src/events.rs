//! Signed, immutable conversation events (doc 02 §4).

use crate::ids::{ContentHash, ConversationId, DeviceId, EmployeeId, EventId};
use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u16)]
pub enum EventKind {
    MessageCreated = 1,
    MessageEdited = 2,
    MessageDeleted = 3,
    ReactionAdded = 4,
    ReactionRemoved = 5,
    ReadMarker = 6,
    Starred = 7,
    Unstarred = 8,
    /// A recipient's answer to a file a message offers: accepted, declined,
    /// received, failed or cancelled. Added with protocol version 5.
    FileResponse = 9,
    GroupCreated = 10,
    GroupUpdated = 11,
    MemberAdded = 12,
    MemberRemoved = 13,
    AdminGranted = 14,
    AdminRevoked = 15,
    ConversationMeta = 20,
    /// A broadcast: creates its own conversation and carries its one message.
    /// Added with protocol version 2.
    BroadcastCreated = 30,
    /// A department channel: creates its own conversation. Added with protocol
    /// version 3.
    ChannelCreated = 31,
}

impl EventKind {
    pub fn from_u16(v: u16) -> Option<Self> {
        use EventKind::*;
        Some(match v {
            1 => MessageCreated,
            2 => MessageEdited,
            3 => MessageDeleted,
            4 => ReactionAdded,
            5 => ReactionRemoved,
            6 => ReadMarker,
            7 => Starred,
            8 => Unstarred,
            9 => FileResponse,
            10 => GroupCreated,
            11 => GroupUpdated,
            12 => MemberAdded,
            13 => MemberRemoved,
            14 => AdminGranted,
            15 => AdminRevoked,
            20 => ConversationMeta,
            30 => BroadcastCreated,
            31 => ChannelCreated,
            _ => return None,
        })
    }

    /// Local-only kinds are never synchronized to peers.
    pub fn is_local_only(self) -> bool {
        matches!(
            self,
            EventKind::Starred | EventKind::Unstarred | EventKind::ConversationMeta
        )
    }
}

/// Event envelope. `body` is the CBOR encoding of the kind-specific struct below.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub conversation_id: ConversationId,
    pub author_device: DeviceId,
    pub author_employee: EmployeeId,
    /// Per (conversation, author_device), strictly increasing from 1.
    pub seq: u64,
    /// Conversation-wide Lamport clock.
    pub lamport: u64,
    pub created_ms: u64,
    pub kind: EventKind,
    #[serde(with = "serde_bytes")]
    pub body: Vec<u8>,
    #[serde(with = "serde_bytes")]
    pub signature: Vec<u8>,
}

impl Event {
    pub fn signing_bytes(&self) -> Result<Vec<u8>, crate::ProtoError> {
        let mut c = self.clone();
        c.signature.clear();
        crate::cbor::encode(&c)
    }
    /// Total order used for display and conflict resolution.
    pub fn order_key(&self) -> (u64, u64, EventId) {
        (self.lamport, self.created_ms, self.id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMeta {
    pub id: ContentHash,
    pub name: String,
    pub size: u64,
    pub mime: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Small JPEG preview (≤ 32 KiB), optional.
    #[serde(default, with = "serde_bytes")]
    pub thumb: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageCreated {
    pub text: String,
    #[serde(default)]
    pub mentions: Vec<EmployeeId>,
    #[serde(default)]
    pub reply_to: Option<EventId>,
    #[serde(default)]
    pub attachments: Vec<AttachmentMeta>,
    /// Set on a forwarded message: who wrote the original. Absent on every other
    /// message, and in events written before forwarding existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarded_from: Option<ForwardedFrom>,
}

/// The author of the message a forward was made from. A forward of a forward keeps
/// the first author. This is what the forwarding device says: the original message
/// is not part of the event, so nobody else can check it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardedFrom {
    pub employee_id: EmployeeId,
    /// Their name as the forwarding device knew it, for a reader whose directory
    /// does not list them.
    #[serde(default)]
    pub display_name: String,
}

/// Longest name a forward may carry for the original author (characters).
pub const MAX_FORWARDED_NAME_CHARS: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageEdited {
    pub message_id: EventId,
    pub text: String,
    #[serde(default)]
    pub mentions: Vec<EmployeeId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageDeleted {
    pub message_id: EventId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub message_id: EventId,
    pub emoji: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMarker {
    pub up_to_lamport: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupPermissions {
    #[serde(default)]
    pub allow_member_invite: bool,
    #[serde(default = "default_true")]
    pub allow_member_post: bool,
    #[serde(default)]
    pub share_history_on_join: bool,
}
impl Default for GroupPermissions {
    fn default() -> Self {
        Self {
            allow_member_invite: false,
            allow_member_post: true,
            share_history_on_join: false,
        }
    }
}
fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupCreated {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub image: Option<ContentHash>,
    pub members: Vec<EmployeeId>,
    pub admins: Vec<EmployeeId>,
    #[serde(default)]
    pub permissions: GroupPermissions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GroupUpdated {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub image: Option<Option<ContentHash>>,
    #[serde(default)]
    pub permissions: Option<GroupPermissions>,
    /// The picture of the group or channel: a small JPEG carried in the event itself
    /// (at most [`MAX_AVATAR_BYTES`]), so it needs no file transfer. Absent: the
    /// picture is not changed. Present and empty: the picture is removed.
    #[serde(default)]
    pub avatar: Option<serde_bytes::ByteBuf>,
}

/// The bytes of a picture as an event carries them.
pub type AvatarBytes = serde_bytes::ByteBuf;

/// Largest picture a `GroupUpdated` event may carry.
pub const MAX_AVATAR_BYTES: usize = 24 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberChange {
    pub employee_id: EmployeeId,
    pub by: EmployeeId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminChange {
    pub employee_id: EmployeeId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ConversationMeta {
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub pinned: Option<bool>,
}

/// Who a broadcast is addressed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum BroadcastAudience {
    /// Every active employee of the organization at the time of sending.
    Everyone = 1,
    /// The employees of the named departments at the time of sending.
    Departments = 2,
    /// People chosen one by one.
    Selected = 3,
}

/// The one event that makes a broadcast (kind 30). Its id is the id of the
/// conversation it creates. `recipients` is the audience as the sender's device
/// resolved it when sending; it never changes afterwards, so everybody who holds the
/// broadcast agrees on who received it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastCreated {
    pub audience: BroadcastAudience,
    /// Department ids, for [`BroadcastAudience::Departments`] only.
    #[serde(default)]
    pub departments: Vec<String>,
    /// Everyone addressed, without the sender.
    pub recipients: Vec<EmployeeId>,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentMeta>,
    /// Version of the directory the recipient list was taken from (informational).
    #[serde(default)]
    pub directory_version: u64,
}

/// The one event that makes a department channel (kind 31). Its id is the id of the
/// conversation it creates. It names a department, not people: who is in the channel
/// is whoever the signed directory lists in that department, now and later.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelCreated {
    pub department_id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

/// What a recipient says about a file a message offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum FileResponseStatus {
    /// They pressed Accept: the transfer starts, or waits for a holder.
    Accepted = 1,
    /// They do not want it (they may still accept it later).
    Declined = 2,
    /// Their device holds the whole file and has checked it against its SHA-256.
    Completed = 3,
    /// Their device could not get a copy that matches.
    Failed = 4,
    /// They stopped the transfer and discarded what had arrived.
    Cancelled = 5,
}

impl FileResponseStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// A recipient's answer about one file of one message (kind 9), written by the
/// recipient in the conversation of that message. A later answer of the same
/// employee about the same file replaces their earlier one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileResponse {
    pub message_id: EventId,
    pub attachment_id: ContentHash,
    pub status: FileResponseStatus,
}
