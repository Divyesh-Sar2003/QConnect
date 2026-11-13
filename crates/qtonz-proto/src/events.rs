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
    GroupCreated = 10,
    GroupUpdated = 11,
    MemberAdded = 12,
    MemberRemoved = 13,
    AdminGranted = 14,
    AdminRevoked = 15,
    ConversationMeta = 20,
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
            10 => GroupCreated,
            11 => GroupUpdated,
            12 => MemberAdded,
            13 => MemberRemoved,
            14 => AdminGranted,
            15 => AdminRevoked,
            20 => ConversationMeta,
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
}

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
}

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
