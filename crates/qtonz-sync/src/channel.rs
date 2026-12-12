//! Department channels: a standing conversation for one department, made by one
//! signed event (`ChannelCreated`, kind 31).
//!
//! What makes a channel different from a group is where its member list comes from.
//! A group's members are written by events. A channel's members are read from the
//! signed directory: the active employees of its department, on every device,
//! refreshed whenever a new directory arrives. Nobody is added to or removed from a
//! channel; people join and leave a department, and the channel follows.
//!
//! Rules:
//! * The creating event's id is the conversation id and it is the first event of the
//!   conversation. Its author must hold a channel grant in the signed directory that
//!   was in force at the time the event states
//!   ([`qtonz_store::repo::channels::may_create`]). Grants are never deleted, only
//!   marked revoked, so this verdict is the same on a device that sees the channel a
//!   year later.
//! * Everything else in the channel (messages, edits, deletions, reactions, read
//!   markers) counts only if its author is a member according to this device's
//!   directory. If they are not, the event is kept and waits: the directory that puts
//!   them in the department may simply not have arrived yet.
//! * There are no channel administrators: only the author can edit or delete a
//!   message (owner decision D3, no moderation).
//! * The name, the description and the picture of a channel are changed by a
//!   `GroupUpdated` event (kind 11) in the channel's conversation. It counts only if
//!   its author created the channel, or held a channel grant in the signed directory
//!   at the time the event states ([`may_manage_at`]): the same records, read the
//!   same way, as for creating a channel. Whether someone is an administrator of
//!   the organization plays no part: that is a fact about now on one device, not a
//!   record for a point in time. The author does not have to be in the department.
//!   From anybody else the event is refused on receipt (not stored, not
//!   acknowledged, so a device whose directory is only late is offered it again),
//!   and an event that is in the log all the same is rejected when it is applied.
//!   Authority is decided before the picture is looked at. Such an event may carry
//!   no permissions (a channel has none). What the channel is called is the result
//!   of its creating event and every accepted change in canonical order, judged
//!   again whenever the directory changes ([`recompute`]), so the order in which a
//!   change and a later revocation reach a device makes no difference.
//!
//! Consequences, stated rather than hidden: a newcomer to the department receives the
//! channel's whole history, except messages of people who have since left the
//! department, which stay pending on the newcomer's device. Someone who leaves the
//! department keeps what their device already has and receives nothing more.

use crate::error::SyncError;
use qtonz_proto::cbor;
use qtonz_proto::events::{ChannelCreated, Event, EventKind, GroupUpdated};
use qtonz_proto::{ConversationId, EventId};
use qtonz_store::repo::{channels, events as ev};
use rusqlite::{params, Connection, OptionalExtension};

pub const MAX_CHANNEL_NAME_CHARS: usize = 80;
pub const MAX_CHANNEL_DESCRIPTION_CHARS: usize = 500;

/// Is `e` a well-formed creating event for the conversation `conv`? The part of the
/// rules that needs nothing but the event itself.
pub fn valid_creation(conv: &ConversationId, e: &Event) -> Result<ChannelCreated, &'static str> {
    if e.kind != EventKind::ChannelCreated {
        return Err("not a channel");
    }
    if e.id.as_uuid() != conv.as_uuid() || e.conversation_id != *conv {
        return Err("a channel is created by the event that carries its id");
    }
    if conv.is_derived() {
        return Err("that id belongs to a direct conversation or to somebody's notes");
    }
    if e.lamport != 1 {
        return Err("a channel starts its conversation");
    }
    let Ok(body) = cbor::decode::<ChannelCreated>(&e.body) else {
        return Err("undecodable body");
    };
    let name = body.name.trim();
    if name.is_empty() || name != body.name || name.chars().count() > MAX_CHANNEL_NAME_CHARS {
        return Err("invalid channel name");
    }
    if body.description.chars().count() > MAX_CHANNEL_DESCRIPTION_CHARS {
        return Err("channel description too long");
    }
    let d = body.department_id.as_str();
    if d.trim().is_empty() || d != d.trim() || d.len() > 64 {
        return Err("invalid department");
    }
    Ok(body)
}

/// The complete creation rule: well formed, and the author held a grant then.
pub fn authorized_creation(
    conn: &Connection,
    conv: &ConversationId,
    e: &Event,
) -> Result<ChannelCreated, &'static str> {
    let body = valid_creation(conv, e)?;
    match channels::may_create(conn, e.author_employee.as_str(), e.created_ms) {
        Ok(true) => Ok(body),
        Ok(false) => Err("the author had no permission to create channels at that time"),
        Err(_) => Err("could not read the channel permissions"),
    }
}

/// What became of the creating event of a channel conversation.
#[derive(Debug, PartialEq, Eq)]
pub enum Creation {
    /// Applied earlier, or not stored yet: nothing to do.
    Unchanged,
    /// Applied now: the channel exists and has its members.
    Applied,
    /// Refused; the conversation stays empty.
    Rejected(&'static str),
}

/// Apply the creating event of `conv` if it is stored and not applied yet.
pub fn apply_creation(
    conn: &Connection,
    conv: &ConversationId,
    now_ms: i64,
) -> Result<Creation, SyncError> {
    let id = EventId(conv.0);
    let state: Option<i64> = conn
        .query_row(
            "SELECT applied FROM events WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    if state != Some(ev::UNAPPLIED) {
        return Ok(Creation::Unchanged);
    }
    let Some(e) = ev::get(conn, &id)? else {
        return Ok(Creation::Unchanged);
    };
    let body = match authorized_creation(conn, conv, &e) {
        Ok(b) => b,
        Err(why) => {
            ev::set_applied(conn, &id, ev::REJECTED)?;
            return Ok(Creation::Rejected(why));
        }
    };
    channels::create(
        conn,
        conv,
        &body.department_id,
        &body.name,
        body.description.trim(),
        e.author_employee.as_str(),
        e.created_ms,
    )?;
    channels::refresh_members(conn, conv, now_ms)?;
    ev::set_applied(conn, &id, ev::APPLIED)?;
    Ok(Creation::Applied)
}

/// Who created the channel: from the channel once it exists here, otherwise from
/// its creating event if that is already in the log (a batch brings the creation
/// and the changes after it together, and applies them at its end).
fn creator(conn: &Connection, conv: &ConversationId) -> Result<Option<String>, SyncError> {
    if let Some(c) = channels::created_by(conn, conv)? {
        return Ok(Some(c));
    }
    Ok(ev::get(conn, &EventId(conv.0))?
        .filter(|e| e.kind == EventKind::ChannelCreated && e.conversation_id == *conv)
        .map(|e| e.author_employee.as_str().to_string()))
}

/// Might `employee` rename this channel, change its description and set its
/// picture at `at_ms` (the time a change states)? The channel's creator always;
/// anyone else if a channel grant of theirs covered that moment
/// ([`channels::may_create`]: issued by then, not yet revoked then). Both are read
/// from signed records that every device ends up holding, and neither depends on
/// when the question is asked, so every device gives the same answer for the same
/// event. False for a conversation that is not a channel.
pub fn may_manage_at(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
    at_ms: u64,
) -> Result<bool, SyncError> {
    let Some(creator) = creator(conn, conv)? else {
        return Ok(false);
    };
    Ok(creator == employee || channels::may_create(conn, employee, at_ms)?)
}

/// [`may_manage_at`] for a change made now: what the interface offers.
pub fn may_manage(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
) -> Result<bool, SyncError> {
    may_manage_at(conn, conv, employee, qtonz_store::now_ms() as u64)
}

/// What became of a `GroupUpdated` event in a channel.
#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Applied,
    /// The channel's creating event is not here yet.
    Waiting,
    Rejected(&'static str),
}

/// Is the body of a channel update well formed? Everything but the picture's
/// content, which is decoded once, by [`apply_update`], and never again.
fn parse_update(e: &Event) -> Result<GroupUpdated, &'static str> {
    let Ok(b) = cbor::decode::<GroupUpdated>(&e.body) else {
        return Err("undecodable body");
    };
    if b.permissions.is_some() || b.image.is_some() {
        return Err("a channel has no permissions to change");
    }
    if b.name.is_none() && b.description.is_none() && b.avatar.is_none() {
        return Err("changes nothing");
    }
    if let Some(n) = &b.name {
        let n = n.trim();
        if n.is_empty() || n.chars().count() > MAX_CHANNEL_NAME_CHARS {
            return Err("invalid channel name");
        }
    }
    if let Some(d) = &b.description {
        if d.chars().count() > MAX_CHANNEL_DESCRIPTION_CHARS {
            return Err("channel description too long");
        }
    }
    Ok(b)
}

const NOT_A_MANAGER: &str =
    "its author neither created the channel nor held a channel grant at that time";

/// Apply a change of name, description or picture to a channel that exists here.
/// Authority first (two small queries), then the form, then the picture: nothing
/// of an event is decoded for somebody who had no say.
pub fn apply_update(
    conn: &Connection,
    conv: &ConversationId,
    e: &Event,
) -> Result<Update, SyncError> {
    if !may_manage_at(conn, conv, e.author_employee.as_str(), e.created_ms)? {
        return Ok(Update::Rejected(NOT_A_MANAGER));
    }
    let b = match parse_update(e) {
        Ok(b) => b,
        Err(why) => return Ok(Update::Rejected(why)),
    };
    if !crate::group::avatar_change_ok(&b) {
        return Ok(Update::Rejected("the picture is not a small JPEG"));
    }
    Ok(match recompute(conn, conv, Some(e))? {
        Some(_) => Update::Applied,
        None => Update::Waiting,
    })
}

/// Work out what the channel is called from its creating event and every accepted
/// change in canonical order `(lamport, time, id)`, and store it. `new` is a change
/// that has just passed [`apply_update`]'s checks and is counted although it is not
/// marked applied yet.
///
/// Every accepted change is judged again by [`may_manage_at`]: a device may have
/// accepted one while its directory did not yet show that the author's grant had
/// been revoked before the change was made. Such a change is marked rejected and
/// drops out, so that device ends where every other one is. No picture is decoded
/// here: the ones that count were checked when they were applied.
///
/// `None`: the creating event is not here. Otherwise whether a change dropped out.
pub fn recompute(
    conn: &Connection,
    conv: &ConversationId,
    new: Option<&Event>,
) -> Result<Option<bool>, SyncError> {
    let Some(created) = ev::get(conn, &EventId(conv.0))? else {
        return Ok(None);
    };
    let Ok(first) = cbor::decode::<ChannelCreated>(&created.body) else {
        return Ok(None);
    };
    let mut name = first.name;
    let mut description = first.description.trim().to_string();
    let mut avatar: Option<Vec<u8>> = None;
    let mut dropped = false;
    for (x, applied) in ev::control(conn, conv)? {
        if x.kind != EventKind::GroupUpdated {
            continue;
        }
        let is_new = new.is_some_and(|e| e.id == x.id);
        if applied != ev::APPLIED && !is_new {
            continue;
        }
        if !is_new && !may_manage_at(conn, conv, x.author_employee.as_str(), x.created_ms)? {
            tracing::warn!(event = %x.id, author = %x.author_employee, "channel change no longer counts: {NOT_A_MANAGER}");
            ev::set_applied(conn, &x.id, ev::REJECTED)?;
            dropped = true;
            continue;
        }
        let Ok(b) = parse_update(&x) else {
            continue;
        };
        if let Some(n) = b.name {
            name = n.trim().to_string();
        }
        if let Some(d) = b.description {
            description = d.trim().to_string();
        }
        if let Some(a) = b.avatar {
            avatar = Some(a.into_vec()).filter(|a| !a.is_empty());
        }
    }
    channels::set_meta(conn, conv, &name, &description, avatar.as_deref())?;
    Ok(Some(dropped))
}

/// Bring one channel's member list in line with the directory and stop sending to
/// those who left: whatever is still queued for their devices is dropped, because
/// they are no longer entitled to it.
pub fn follow_directory(
    conn: &Connection,
    conv: &ConversationId,
    now_ms: i64,
) -> Result<channels::MemberChange, SyncError> {
    let change = channels::refresh_members(conn, conv, now_ms)?;
    for gone in &change.removed {
        conn.execute(
            "DELETE FROM sync_queue
             WHERE target_device IN (SELECT device_id FROM devices WHERE employee_id = ?2)
               AND event_id IN (SELECT id FROM events WHERE conversation_id = ?1)",
            params![conv, gone],
        )?;
    }
    Ok(change)
}

#[cfg(test)]
mod tests {
    use super::*;
    use qtonz_proto::{DeviceId, EmployeeId};

    fn event(conv: ConversationId, b: &ChannelCreated) -> Event {
        Event {
            id: EventId(conv.0),
            conversation_id: conv,
            author_device: DeviceId::digest(b"a"),
            author_employee: EmployeeId::new("QT-A"),
            seq: 1,
            lamport: 1,
            created_ms: 1,
            kind: EventKind::ChannelCreated,
            body: cbor::encode(b).unwrap(),
            signature: vec![],
        }
    }

    #[test]
    fn creation_form() {
        let conv = ConversationId::new();
        let good = ChannelCreated {
            department_id: "DEV".into(),
            name: "Releases".into(),
            description: "Build and release talk".into(),
        };
        assert_eq!(valid_creation(&conv, &event(conv, &good)), Ok(good.clone()));
        let mut e = event(conv, &good);
        e.id = EventId::new();
        assert!(
            valid_creation(&conv, &e).is_err(),
            "not the conversation's id"
        );
        let mut e = event(conv, &good);
        e.lamport = 4;
        assert!(valid_creation(&conv, &e).is_err(), "not the first event");
        let mut e = event(conv, &good);
        e.kind = EventKind::GroupCreated;
        assert!(valid_creation(&conv, &e).is_err());
        let bad = |f: &dyn Fn(&mut ChannelCreated)| {
            let mut b = good.clone();
            f(&mut b);
            valid_creation(&conv, &event(conv, &b)).is_err()
        };
        assert!(bad(&|b| b.name = "  ".into()));
        assert!(bad(&|b| b.name = " padded ".into()));
        assert!(bad(&|b| b.name = "x".repeat(MAX_CHANNEL_NAME_CHARS + 1)));
        assert!(bad(
            &|b| b.description = "x".repeat(MAX_CHANNEL_DESCRIPTION_CHARS + 1)
        ));
        assert!(bad(&|b| b.department_id = String::new()));
        assert!(bad(&|b| b.department_id = " DEV".into()));
    }
}
