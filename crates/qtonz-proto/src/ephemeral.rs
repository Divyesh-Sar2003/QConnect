//! Non-persisted, non-acknowledged signals (typing, presence) — doc 02 §3.3.

use crate::hello::Presence;
use crate::ids::ConversationId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Ephemeral {
    TypingStart { conversation_id: ConversationId },
    TypingStop { conversation_id: ConversationId },
    Presence { presence: Presence },
}
