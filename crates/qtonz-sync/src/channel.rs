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
//!   its author created the channel or is an active administrator of the
//!   organization by this device's directory ([`may_manage`]); the author does not
//!   have to be in the department. From anybody else it is kept and waits, like a
//!   message of someone the directory does not list: the directory that makes its
//!   author an administrator may not have arrived yet. Such an event may carry no
//!   permissions (a channel has none). What the channel is called is the result of
//!   its creating event and every accepted change in canonical order, so two devices
//!   that accepted the same changes show the same name and picture.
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

/// May `employee` rename this channel, change its description and set its picture?
/// The channel's creator, and an active administrator of the organization. False
/// for a conversation that is not a channel.
pub fn may_manage(
    conn: &Connection,
    conv: &ConversationId,
    employee: &str,
) -> Result<bool, SyncError> {
    let Some(creator) = channels::created_by(conn, conv)? else {
        return Ok(false);
    };
    Ok(creator == employee || channels::is_org_admin(conn, employee)?)
}

/// What became of a `GroupUpdated` event in a channel.
#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Applied,
    /// Its author may not manage the channel by this device's directory.
    Waiting,
    Rejected(&'static str),
}

/// Is the body of a channel update well formed?
fn valid_update(e: &Event) -> Result<GroupUpdated, &'static str> {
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
    if !crate::group::avatar_change_ok(&b) {
        return Err("the picture is not a small JPEG");
    }
    Ok(b)
}

/// Apply a change of name, description or picture to a channel that exists here.
/// The stored result is recomputed from the creating event and every accepted
/// change in canonical order, so the order of arrival does not matter.
pub fn apply_update(
    conn: &Connection,
    conv: &ConversationId,
    e: &Event,
) -> Result<Update, SyncError> {
    if let Err(why) = valid_update(e) {
        return Ok(Update::Rejected(why));
    }
    if !may_manage(conn, conv, e.author_employee.as_str())? {
        return Ok(Update::Waiting);
    }
    let Some(created) = ev::get(conn, &EventId(conv.0))? else {
        return Ok(Update::Waiting);
    };
    let Ok(first) = cbor::decode::<ChannelCreated>(&created.body) else {
        return Ok(Update::Rejected("the channel has no valid creating event"));
    };
    let mut name = first.name;
    let mut description = first.description.trim().to_string();
    let mut avatar: Option<Vec<u8>> = None;
    for (x, applied) in ev::control(conn, conv)? {
        if x.kind != EventKind::GroupUpdated || !(applied == ev::APPLIED || x.id == e.id) {
            continue;
        }
        let Ok(b) = valid_update(&x) else {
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
    Ok(Update::Applied)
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
