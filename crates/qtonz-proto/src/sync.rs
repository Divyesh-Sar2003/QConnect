//! Synchronization frames (doc 02 §6).

use crate::events::Event;
use crate::ids::{ConversationId, DeviceId, EventId};
use serde::{Deserialize, Serialize};

/// Inclusive range of missing sequence numbers for one author device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingRange {
    pub author_device: DeviceId,
    pub from: u64,
    pub to: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierEntry {
    pub author_device: DeviceId,
    pub max_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationFrontier {
    pub conversation_id: ConversationId,
    pub frontier: Vec<FrontierEntry>,
    #[serde(default)]
    pub missing: Vec<MissingRange>,
}

/// "Here is what I hold for the conversations we share."
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncOffer {
    pub conversations: Vec<ConversationFrontier>,
}

/// Explicit request for a range (used for gap filling).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRequest {
    pub conversation_id: ConversationId,
    pub ranges: Vec<MissingRange>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDone {
    pub conversation_id: ConversationId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsBatch {
    pub events: Vec<Event>,
}

/// Sent only after the events are committed to the local database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    pub event_ids: Vec<EventId>,
}
