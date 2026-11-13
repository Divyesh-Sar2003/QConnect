//! Materialization of events into the query tables, with the deterministic conflict
//! rules of `docs/02` §6.5. Every device applying the same set of events reaches the
//! same state, regardless of arrival order.

use crate::error::SyncError;
use qtonz_proto::cbor;
use qtonz_proto::events::{
    Event, EventKind, MessageCreated, MessageDeleted, MessageEdited, Reaction, ReadMarker,
};
use qtonz_proto::ConversationId;
use qtonz_store::repo::{conversations, events as ev, messages};
use rusqlite::Connection;

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Applied,
    /// Depends on something not here yet (e.g. the message an edit refers to).
    Pending,
    /// Violates an authorization rule; kept in the log, never applied.
    Rejected(&'static str),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ApplyStats {
    pub applied: usize,
    pub rejected: usize,
    pub new_messages: usize,
}

/// Apply every applicable unapplied event of `conv`. Repeats until no progress, so an
/// edit that arrived before its message is applied as soon as the message is.
pub fn apply_pending(
    conn: &Connection,
    conv: &ConversationId,
    me: Option<&str>,
    now_ms: i64,
) -> Result<ApplyStats, SyncError> {
    let mut stats = ApplyStats::default();
    loop {
        let pending = ev::unapplied(conn, conv)?;
        let mut progress = false;
        for e in &pending {
            match try_apply(conn, e, now_ms)? {
                Step::Applied => {
                    ev::set_applied(conn, &e.id, ev::APPLIED)?;
                    stats.applied += 1;
                    if e.kind == EventKind::MessageCreated {
                        stats.new_messages += 1;
                    }
                    progress = true;
                }
                Step::Rejected(why) => {
                    tracing::warn!(event = %e.id, author = %e.author_employee, "event rejected: {why}");
                    ev::set_applied(conn, &e.id, ev::REJECTED)?;
                    stats.rejected += 1;
                    progress = true;
                }
                Step::Pending => {}
            }
        }
        if !progress {
            break;
        }
    }
    if stats.applied > 0 {
        messages::refresh_last_message(conn, conv)?;
        if let Some(me) = me {
            messages::recompute_unread(conn, conv, me)?;
        }
    }
    Ok(stats)
}

fn try_apply(conn: &Connection, e: &Event, now_ms: i64) -> Result<Step, SyncError> {
    let author = e.author_employee.as_str();
    match e.kind {
        EventKind::MessageCreated => {
            let Ok(body) = cbor::decode::<MessageCreated>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            let mentions = serde_json::to_string(
                &body.mentions.iter().map(|m| m.as_str()).collect::<Vec<_>>(),
            )
            .unwrap_or_else(|_| "[]".into());
            messages::insert(
                conn,
                &messages::NewMessage {
                    message_id: &e.id,
                    conversation_id: &e.conversation_id,
                    sender_employee: author,
                    sender_device: &e.author_device,
                    lamport: e.lamport,
                    created_ms: e.created_ms,
                    text: &body.text,
                    mentions_json: &mentions,
                    reply_to: body.reply_to.as_ref(),
                    has_attachments: !body.attachments.is_empty(),
                    send_state: "stored",
                    received_ms: now_ms,
                },
            )?;
            Ok(Step::Applied)
        }
        EventKind::MessageEdited => {
            let Ok(body) = cbor::decode::<MessageEdited>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            let Some(m) = messages::meta(conn, &body.message_id)? else {
                return Ok(Step::Pending);
            };
            if m.conversation_id != e.conversation_id {
                return Ok(Step::Rejected("message belongs to another conversation"));
            }
            if m.sender_employee != author {
                return Ok(Step::Rejected("only the author may edit a message"));
            }
            if m.deleted {
                return Ok(Step::Applied); // delete wins
            }
            let new = (e.lamport, e.created_ms);
            let wins = match (m.edited_lamport, m.edited_ms) {
                (Some(l), Some(t)) => {
                    new > (l, t)
                        || (new == (l, t) && body.text.as_str() > m.text.as_deref().unwrap_or(""))
                }
                _ => true,
            };
            if wins {
                let mentions = serde_json::to_string(
                    &body.mentions.iter().map(|m| m.as_str()).collect::<Vec<_>>(),
                )
                .unwrap_or_else(|_| "[]".into());
                messages::apply_edit(
                    conn,
                    &body.message_id,
                    &body.text,
                    &mentions,
                    e.lamport,
                    e.created_ms,
                )?;
            }
            Ok(Step::Applied)
        }
        EventKind::MessageDeleted => {
            let Ok(body) = cbor::decode::<MessageDeleted>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            let Some(m) = messages::meta(conn, &body.message_id)? else {
                return Ok(Step::Pending);
            };
            if m.conversation_id != e.conversation_id {
                return Ok(Step::Rejected("message belongs to another conversation"));
            }
            if m.sender_employee != author {
                return Ok(Step::Rejected("only the author may delete a message"));
            }
            messages::apply_delete(conn, &body.message_id, author, e.created_ms)?;
            Ok(Step::Applied)
        }
        EventKind::ReactionAdded | EventKind::ReactionRemoved => {
            let Ok(body) = cbor::decode::<Reaction>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            let Some(m) = messages::meta(conn, &body.message_id)? else {
                return Ok(Step::Pending);
            };
            if m.conversation_id != e.conversation_id {
                return Ok(Step::Rejected("message belongs to another conversation"));
            }
            if body.emoji.is_empty() || body.emoji.chars().count() > 16 {
                return Ok(Step::Rejected("invalid emoji"));
            }
            messages::apply_reaction(
                conn,
                &body.message_id,
                author,
                &body.emoji,
                e.kind == EventKind::ReactionRemoved,
                e.lamport,
                e.created_ms,
            )?;
            Ok(Step::Applied)
        }
        EventKind::ReadMarker => {
            let Ok(body) = cbor::decode::<ReadMarker>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            messages::apply_read_marker(
                conn,
                &e.conversation_id,
                author,
                body.up_to_lamport,
                now_ms,
            )?;
            Ok(Step::Applied)
        }
        EventKind::Starred | EventKind::Unstarred | EventKind::ConversationMeta => {
            Ok(Step::Rejected("local-only event kind"))
        }
        // Group membership state machine arrives in Phase 8.
        EventKind::GroupCreated
        | EventKind::GroupUpdated
        | EventKind::MemberAdded
        | EventKind::MemberRemoved
        | EventKind::AdminGranted
        | EventKind::AdminRevoked => Ok(Step::Pending),
    }
}

/// Track the highest Lamport value seen in the conversation.
pub fn note_lamport(conn: &Connection, e: &Event, now_ms: i64) -> Result<(), SyncError> {
    conversations::bump_lamport(conn, &e.conversation_id, e.lamport, now_ms)?;
    Ok(())
}
