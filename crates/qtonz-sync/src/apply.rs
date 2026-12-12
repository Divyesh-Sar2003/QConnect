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
    AttachmentMeta, Event, EventKind, FileResponse, ForwardedFrom, MessageCreated, MessageDeleted,
    MessageEdited, Reaction, ReadMarker, MAX_FORWARDED_NAME_CHARS,
};
use qtonz_proto::ConversationId;
use qtonz_proto::EventId;
use qtonz_store::repo::{
    attachments, broadcasts, channels, conversations, deletions, events as ev, groups, messages,
    notifications,
};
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
    /// Notifications created for this employee (somebody reacted to their message).
    pub new_notifications: usize,
    /// `FileResponse` events applied in this pass (also ones applied again by a
    /// rebuild; the caller knows which of them are new to this device).
    pub file_responses: Vec<EventId>,
}

/// A reaction older than this, arriving now (a device that was away for a long time,
/// a restore from an old backup), is recorded as already read: it is history, not news.
pub const REACTION_NEWS_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// What the content rules need to know about the conversation.
struct Ctx {
    group: bool,
    /// A broadcast: fixed members, and no message other than the one that made it.
    broadcast: bool,
    /// A department channel: its members are whoever the directory puts in the
    /// department. `channel_ready` is false until its creating event is applied.
    channel: bool,
    channel_ready: bool,
    /// Notes to Self: one member, who alone writes there.
    notes: bool,
    permissions: PermissionHistory,
    /// The employee of this device, if enrolled.
    me: Option<String>,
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
    let notifications_mark = notifications::last_id(conn)?;
    let kind = groups::kind(conn, conv)?;
    let is_group = kind.as_deref() == Some("group");
    let is_broadcast = kind.as_deref().is_some_and(broadcasts::is_kind);
    if is_broadcast {
        match crate::broadcast::apply_creation(conn, conv, me, now_ms)? {
            crate::broadcast::Creation::Applied => {
                stats.applied += 1;
                stats.new_messages += 1;
                // A recipient that stores it knows of one delivery for certain: its own.
                if let Some(me) = me {
                    broadcasts::mark_delivered(conn, conv, me, now_ms)?;
                }
            }
            crate::broadcast::Creation::Rejected(why) => {
                tracing::warn!(conversation = %conv, "broadcast rejected: {why}");
                stats.rejected += 1;
            }
            crate::broadcast::Creation::Unchanged => {}
        }
    }
    let is_channel = kind.as_deref() == Some(channels::KIND);
    if is_channel {
        match crate::channel::apply_creation(conn, conv, now_ms)? {
            crate::channel::Creation::Applied => {
                stats.applied += 1;
                stats.group_changed = true;
            }
            crate::channel::Creation::Rejected(why) => {
                tracing::warn!(conversation = %conv, "channel rejected: {why}");
                stats.rejected += 1;
            }
            crate::channel::Creation::Unchanged => {}
        }
    }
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
        broadcast: is_broadcast,
        channel: is_channel,
        channel_ready: is_channel && channels::exists(conn, conv)?,
        notes: kind.as_deref() == Some(conversations::KIND_NOTES),
        me: me.map(str::to_string),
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
                    if is_channel && e.kind == EventKind::GroupUpdated {
                        stats.group_changed = true;
                    }
                    if e.kind == EventKind::FileResponse {
                        stats.file_responses.push(e.id);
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
    // Counted, not tallied in the loop: a rebuild applies old reactions again, and
    // those find their notification already there. A reaction given and taken back
    // within what was applied just now leaves nothing to tell.
    stats.new_notifications = notifications::settle_since(conn, notifications_mark)?;
    // A chat deleted on this device comes back when something new is said in it,
    // showing only what is new: the earlier messages stay hidden here.
    if stats.new_messages > 0 {
        conversations::restore_chat(conn, conv)?;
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

pub(crate) fn attachments_ok(list: &[AttachmentMeta]) -> bool {
    list.len() <= MAX_ATTACHMENTS
        && list.iter().all(|a| {
            let name = a.name.trim();
            !name.is_empty()
                && name.chars().count() <= MAX_ATTACHMENT_NAME_CHARS
                && a.mime.len() <= 127
                && a.thumb.len() <= MAX_THUMB_BYTES
                // A preview is a JPEG or nothing: it is shown without a download.
                && (a.thumb.is_empty() || a.thumb.starts_with(&[0xFF, 0xD8, 0xFF]))
        })
}

/// A character that is not drawn itself but changes how the text around it is
/// shown: control characters, the bidirectional controls (marks, embeddings,
/// overrides, isolates), zero-width and other invisible format characters, the
/// line and paragraph separators, and the tag characters. A name carried in an
/// event contains none of them: with a right-to-left override "Carol" can be made
/// to read as somebody else, and a zero-width character makes two different names
/// look the same.
pub fn is_hidden_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// `name` as an event may carry it: without hidden characters
/// ([`is_hidden_char`]), trimmed, and no longer than a forward allows.
pub fn visible_name(name: &str) -> String {
    name.chars()
        .filter(|c| !is_hidden_char(*c))
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_FORWARDED_NAME_CHARS)
        .collect()
}

/// What a forward may say about the author of the original: an employee id and a
/// name of reasonable length with nothing hidden in it. It is shown as soon as the
/// message arrives.
pub(crate) fn forwarded_ok(f: &ForwardedFrom) -> bool {
    let id = f.employee_id.as_str();
    !id.trim().is_empty()
        && id.chars().count() <= 64
        && !id.chars().any(is_hidden_char)
        && f.display_name.chars().count() <= MAX_FORWARDED_NAME_CHARS
        && !f.display_name.chars().any(is_hidden_char)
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
    // A broadcast has a fixed member list: the sender and the recipients.
    if ctx.broadcast && !conversations::is_member(conn, &e.conversation_id, author)? {
        return Ok(Step::Rejected(
            "author is neither the sender nor a recipient of this broadcast",
        ));
    }
    // Notes to Self hold what their owner wrote and nothing else. Such an event is
    // already refused on receipt (`engine::validate`); this is the same rule where
    // the view is made, so nothing that reached the log another way can show.
    if ctx.notes && !conversations::is_member(conn, &e.conversation_id, author)? {
        return Ok(Step::Rejected(
            "only its owner writes in a notes conversation",
        ));
    }
    // A channel's name, description and picture: its creator, or somebody who held
    // a channel grant at that time; neither need be in the department
    // (`crate::channel`). From anybody else it is rejected, before anything of it
    // is decoded.
    if ctx.channel && e.kind == EventKind::GroupUpdated {
        if !ctx.channel_ready {
            return Ok(Step::Pending);
        }
        return Ok(
            match crate::channel::apply_update(conn, &e.conversation_id, e)? {
                crate::channel::Update::Applied => Step::Applied,
                crate::channel::Update::Waiting => Step::Pending,
                crate::channel::Update::Rejected(why) => Step::Rejected(why),
            },
        );
    }
    if ctx.channel && e.kind != EventKind::ChannelCreated {
        // Not rejected but left waiting: the channel itself, or the directory that
        // puts the author in the department, may not have arrived here yet.
        if !ctx.channel_ready || !conversations::is_member(conn, &e.conversation_id, author)? {
            return Ok(Step::Pending);
        }
    }
    match e.kind {
        EventKind::MessageCreated => {
            let Ok(body) = cbor::decode::<MessageCreated>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            if ctx.broadcast {
                // A reply goes to the sender as a direct message, never in here.
                return Ok(Step::Rejected("a broadcast holds only its own message"));
            }
            if ctx.group && !is_admin && !ctx.permissions.at(e.lamport).allow_member_post {
                return Ok(Step::Rejected("only administrators may post in this group"));
            }
            if !attachments_ok(&body.attachments) {
                return Ok(Step::Rejected("invalid attachment"));
            }
            if !body.forwarded_from.as_ref().is_none_or(forwarded_ok) {
                return Ok(Step::Rejected("invalid forward origin"));
            }
            let origin = body.forwarded_from.as_ref().map(|f| {
                (
                    f.employee_id.as_str().to_string(),
                    f.display_name.trim().to_string(),
                )
            });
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
                    forwarded_from: origin.as_ref().map(|(e, n)| (e.as_str(), n.as_str())),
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
                        // Only what this employee sent themselves is here from
                        // the start; anybody else's file waits for an answer.
                        own: ctx.me.as_deref() == Some(author),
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
            // Kept for the edit history whether or not it wins below.
            messages::record_revision(
                conn,
                &body.message_id,
                &e.id,
                e.lamport,
                e.created_ms,
                &body.text,
            )?;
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
            // Which deletion it was, and under which rule it was allowed.
            deletions::record(
                conn,
                &body.message_id,
                &e.conversation_id,
                &e.id,
                author,
                if m.sender_employee == author {
                    deletions::KIND_AUTHOR
                } else {
                    deletions::KIND_GROUP_ADMIN
                },
                e.created_ms,
            )?;
            // A deleted note is gone, on every device of its owner: there is nobody
            // to tell that something was deleted, so no "this message was deleted"
            // line is left behind.
            if ctx.notes {
                deletions::hide(conn, &body.message_id, now_ms)?;
            }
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
            let changed = messages::apply_reaction(
                conn,
                &body.message_id,
                author,
                &body.emoji,
                e.kind == EventKind::ReactionRemoved,
                e.lamport,
                e.created_ms,
            )?;
            // One reaction per person and message (`docs/11` §10). The event above
            // settled the row of its own emoji; which of the author's rows is in
            // force follows from the rows alone (`messages::REACTION_IN_FORCE`),
            // so it is the same whatever order the events came in, and the same
            // after the view is rebuilt from the log.
            //
            // Somebody else reacted to a message this employee wrote: that is worth
            // telling them, once per person and message. The notification shows the
            // reaction in force: another emoji in its place corrects the one there
            // is and announces nothing. Not for a reaction that lost against a later
            // removal, not for one's own, not on a deleted message.
            if !m.deleted
                && ctx.me.as_deref() == Some(m.sender_employee.as_str())
                && author != m.sender_employee
            {
                if let Some((emoji, given_ms)) =
                    messages::reaction_in_force(conn, &body.message_id, author)?
                {
                    notifications::record_reaction(
                        conn,
                        &e.conversation_id,
                        &body.message_id,
                        author,
                        &emoji,
                        given_ms,
                        now_ms - given_ms > REACTION_NEWS_MS,
                        changed && e.kind == EventKind::ReactionAdded,
                    )?;
                }
            }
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
            if ctx.broadcast && body.up_to_lamport >= 1 {
                broadcasts::mark_read(conn, &e.conversation_id, author, e.created_ms as i64)?;
            }
            Ok(Step::Applied)
        }
        EventKind::FileResponse => {
            let Ok(body) = cbor::decode::<FileResponse>(&e.body) else {
                return Ok(Step::Rejected("undecodable body"));
            };
            // A broadcast keeps its own account of who has it, and with a large
            // audience every answer would travel to every recipient.
            if ctx.broadcast {
                return Ok(Step::Rejected("a broadcast takes no file responses"));
            }
            // Only somebody in the conversation answers for a file of it. In a group
            // and in a channel this was decided above; here for the others, where
            // the receipt check (`engine::validate`) is the only one before this.
            if !ctx.group
                && !ctx.channel
                && !conversations::is_member(conn, &e.conversation_id, author)?
            {
                return Ok(Step::Rejected("author is not a member of the conversation"));
            }
            let Some(m) = messages::meta(conn, &body.message_id)? else {
                return Ok(Step::Pending);
            };
            if m.conversation_id != e.conversation_id {
                return Ok(Step::Rejected("message belongs to another conversation"));
            }
            if attachments::get(conn, &body.attachment_id, &body.message_id)?.is_none() {
                return Ok(Step::Rejected("the message does not carry that file"));
            }
            // The sender holds the file: there is nothing for them to accept.
            if m.sender_employee == author {
                return Ok(Step::Rejected(
                    "the sender of a file does not answer for it",
                ));
            }
            // Nobody answers any more for the files of a deleted message.
            if m.deleted {
                return Ok(Step::Applied);
            }
            attachments::record_response(
                conn,
                &attachments::NewResponse {
                    attachment_id: &body.attachment_id,
                    message_id: &body.message_id,
                    conversation_id: &e.conversation_id,
                    employee_id: author,
                    status: body.status.as_str(),
                    lamport: e.lamport,
                    created_ms: e.created_ms,
                    event_id: &e.id,
                },
            )?;
            Ok(Step::Applied)
        }
        EventKind::Starred | EventKind::Unstarred | EventKind::ConversationMeta => {
            Ok(Step::Rejected("local-only event kind"))
        }
        // The creating event of a broadcast is applied before this loop; any other
        // one is a second creation or sits in a conversation that is not a broadcast.
        EventKind::BroadcastCreated => Ok(Step::Rejected("misplaced broadcast event")),
        // Likewise for a channel.
        EventKind::ChannelCreated => Ok(Step::Rejected("misplaced channel event")),
        // Group control events are handled by the replay; in a direct conversation
        // they have no meaning.
        EventKind::GroupCreated
        | EventKind::GroupUpdated
        | EventKind::MemberAdded
        | EventKind::MemberRemoved
        | EventKind::AdminGranted
        | EventKind::AdminRevoked => Ok(Step::Rejected(
            "group event in a conversation that is not a group",
        )),
    }
}

/// Track the highest Lamport value seen in the conversation.
pub fn note_lamport(conn: &Connection, e: &Event, now_ms: i64) -> Result<(), SyncError> {
    conversations::bump_lamport(conn, &e.conversation_id, e.lamport, now_ms)?;
    Ok(())
}
