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
    /// Only the listed conversations are covered; say nothing about the others.
    /// (A full offer means "for any shared conversation not listed, I hold nothing".)
    #[serde(default)]
    pub partial: bool,
    /// Sent in answer to an offer that showed the peer is missing something we hold.
    /// A reply is never answered with another offer.
    #[serde(default)]
    pub reply: bool,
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

impl EventsBatch {
    /// How many events an encoded batch carries, without decoding the events
    /// themselves. 0 if the payload is not a batch. Used to rate-limit intake.
    pub fn count(payload: &[u8]) -> u32 {
        #[derive(Deserialize)]
        struct Count {
            events: Vec<serde::de::IgnoredAny>,
        }
        crate::cbor::decode::<Count>(payload)
            .map(|c| c.events.len().min(u32::MAX as usize) as u32)
            .unwrap_or(0)
    }
}

/// Sent only after the events are committed to the local database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    pub event_ids: Vec<EventId>,
}
