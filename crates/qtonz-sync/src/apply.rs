//! Materialization of events into the query tables, with the deterministic conflict
//! rules of `docs/02` §6.5. Every device applying the same set of events reaches the
//! same state, regardless of arrival order.
//!
//! In a group, a content event (message, edit, delete, reaction, read marker) counts
//! only if its author was a member at the event's Lamport value. Membership itself
//! comes from replaying the control events ([`crate::group`]). When a control event
//! arrives late and changes the membership history at a point where content events
//! already exist, the view of that conversation is rebuilt from the log, so the
//! outcome is the same as if the control event had been there from the start.

use crate::error::SyncError;
use crate::group::{self, PermissionHistory, ROLE_ADMIN};
use qtonz_proto::cbor;
use qtonz_proto::events::{
    Event, EventKind, MessageCreated, MessageDeleted, MessageEdited, Reaction, ReadMarker,
};
use qtonz_proto::ConversationId;
use qtonz_store::repo::{attachments, conversations, events as ev, groups, messages};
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
    /// Group name, members, roles or permissions were (re)computed.
    pub group_changed: bool,
    /// The conversation view was rebuilt from the log.
    pub rebuilt: bool,
}

/// What the content rules need to know about the conversation.
struct Ctx {
    group: bool,
    permissions: PermissionHistory,
}

fn message_count(conn: &Connection, conv: &ConversationId) -> Result<i64, SyncError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE conversation_id = ?1",
        rusqlite::params![conv],
        |r| r.get(0),
    )?)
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
    let is_group = groups::kind(conn, conv)?.as_deref() == Some("group");
    let mut local = None;
    let mut before = 0;
    if is_group {
        let c = group::apply_control(conn, conv, now_ms)?;
        stats.group_changed = c.processed;
        if c.rebuild {
            before = message_count(conn, conv)?;
            local = Some(messages::wipe_view(conn, conv)?);
            ev::reset_content(conn, conv)?;
            stats.rebuilt = true;
        }
    }
    let ctx = Ctx {
        group: is_group,
        permissions: if is_group {
            PermissionHistory::parse(&groups::permissions_json(conn, conv)?)
        } else {
            PermissionHistory::default()
        },
    };
    loop {
        let pending = if is_group {
            ev::unapplied_content(conn, conv)?
        } else {
            ev::unapplied(conn, conv)?
        };
        let mut progress = false;
        for e in &pending {
            match try_apply(conn, &ctx, e, now_ms)? {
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
    if let Some(local) = local {
        messages::restore_local(conn, &local)?;
        // A rebuild re-creates old messages; only the difference is new.
        stats.new_messages = (message_count(conn, conv)? - before).max(0) as usize;
    }
    if stats.applied > 0 || stats.rebuilt {
        messages::refresh_last_message(conn, conv)?;
        if let Some(me) = me {
            messages::recompute_unread(conn, conv, me)?;
        }
    }
    Ok(stats)
}

/// Limits on what a message may say about its files. The bytes themselves are checked
/// against the hash when they are fetched; this is about the metadata, which is
/// stored and shown as soon as the message arrives.
pub const MAX_ATTACHMENTS: usize = 10;
pub const MAX_THUMB_BYTES: usize = 32 * 1024;
pub const MAX_ATTACHMENT_NAME_CHARS: usize = 255;

fn attachments_ok(body: &MessageCreated) -> bool {
    body.attachments.len() <= MAX_ATTACHMENTS
        && body.attachments.iter().all(|a| {
            let name = a.name.trim();
            !name.is_empty()
                && name.chars().count() <= MAX_ATTACHMENT_NAME_CHARS
                && a.mime.len() <= 127
                && a.thumb.len() <= MAX_THUMB_BYTES
                // A preview is a JPEG or nothing: it is shown without a download.
                && (a.thumb.is_empty() || a.thumb.starts_with(&[0xFF, 0xD8, 0xFF]))
        })
}

fn mentions_json(mentions: &[qtonz_proto::EmployeeId]) -> String {
    serde_json::to_string(&mentions.iter().map(|m| m.as_str()).collect::<Vec<_>>())
        .unwrap_or_else(|_| "[]".into())
}

fn try_apply(conn: &Connection, ctx: &Ctx, e: &Event, now_ms: i64) -> Result<Step, SyncError> {
    let author = e.author_employee.as_str();
    // In a group, only someone who was a member at that point has a say.
    let role = if ctx.group {
        match groups::role_at(conn, &e.conversation_id, author, e.lamport)? {
            Some(r) => Some(r),
            None => {
                return Ok(Step::Rejected(
                    "author was not a member of the group at that point",
                ))
            }
        }
    } else {
        None
    };
    let is_admin = role.as_deref() == Some(ROLE_ADMIN);
    match e.kind {
        EventKind::MessageCreated => {
            let Ok(body) = cbor::decode::<MessageCreated>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            if ctx.group && !is_admin && !ctx.permissions.at(e.lamport).allow_member_post {
                return Ok(Step::Rejected("only administrators may post in this group"));
            }
            if !attachments_ok(&body) {
                return Ok(Step::Rejected("invalid attachment"));
            }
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
                    mentions_json: &mentions_json(&body.mentions),
                    reply_to: body.reply_to.as_ref(),
                    has_attachments: !body.attachments.is_empty(),
                    send_state: "stored",
                    received_ms: now_ms,
                },
            )?;
            for a in &body.attachments {
                attachments::insert(
                    conn,
                    &attachments::NewAttachment {
                        attachment_id: &a.id,
                        message_id: &e.id,
                        conversation_id: &e.conversation_id,
                        name: &a.name,
                        safe_name: &qtonz_files::safe::sanitize_name(&a.name),
                        size: a.size,
                        mime: &a.mime,
                        width: a.width,
                        height: a.height,
                        thumb: &a.thumb,
                    },
                )?;
            }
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
                messages::apply_edit(
                    conn,
                    &body.message_id,
                    &body.text,
                    &mentions_json(&body.mentions),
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
            // The author, or in a group an administrator.
            if m.sender_employee != author && !(ctx.group && is_admin) {
                return Ok(Step::Rejected(
                    "only the author or a group administrator may delete a message",
                ));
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
        // Group control events are handled by the replay; in a direct conversation
        // they have no meaning.
        EventKind::GroupCreated
        | EventKind::GroupUpdated
        | EventKind::MemberAdded
        | EventKind::MemberRemoved
        | EventKind::AdminGranted
        | EventKind::AdminRevoked => Ok(Step::Rejected("group event in a direct conversation")),
    }
}

/// Track the highest Lamport value seen in the conversation.
pub fn note_lamport(conn: &Connection, e: &Event, now_ms: i64) -> Result<(), SyncError> {
    conversations::bump_lamport(conn, &e.conversation_id, e.lamport, now_ms)?;
    Ok(())
}
