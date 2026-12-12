//! Broadcasts: a conversation made by one signed event (`BroadcastCreated`, kind 30)
//! that carries its recipient list and its one message.
//!
//! Rules, checked by every device that applies the event:
//! * The event's id is the conversation id, and it is the first event of the
//!   conversation (Lamport value 1). Nothing else can create "the same" broadcast.
//! * The author is an active employee of the directory. Any enrolled employee may
//!   broadcast to any audience (owner decision D1): there is no permission to check
//!   beyond that.
//! * The recipient list is not empty, has no duplicates, does not name the sender and
//!   is within the limits below. It is fixed: a broadcast has no member changes.
//! * In the conversation, only the creating event carries a message. The sender may
//!   edit or delete it; every member may react and mark it read.

use crate::apply::attachments_ok;
use crate::error::SyncError;
use qtonz_files::safe::{is_executable_content, is_executable_name};
use qtonz_proto::cbor;
use qtonz_proto::events::{BroadcastAudience, BroadcastCreated, Event, EventKind};
use qtonz_proto::{ConversationId, EventId};
use qtonz_store::repo::{attachments, broadcasts, events as ev, messages};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;

pub const MAX_BROADCAST_CHARS: usize = 8000;
pub const MAX_BROADCAST_RECIPIENTS: usize = 5000;
pub const MAX_BROADCAST_DEPARTMENTS: usize = 200;

/// The stored audience name.
pub fn audience_name(a: BroadcastAudience) -> &'static str {
    match a {
        BroadcastAudience::Everyone => broadcasts::AUDIENCE_EVERYONE,
        BroadcastAudience::Departments => broadcasts::AUDIENCE_DEPARTMENTS,
        BroadcastAudience::Selected => broadcasts::AUDIENCE_SELECTED,
    }
}

/// The conversation kind a broadcast of this audience is stored as.
pub fn kind_of(a: BroadcastAudience) -> &'static str {
    match a {
        BroadcastAudience::Everyone => broadcasts::KIND_ALL,
        BroadcastAudience::Departments => broadcasts::KIND_DEPT,
        BroadcastAudience::Selected => broadcasts::KIND_CUSTOM,
    }
}

/// Is `e` a well-formed creating event for the conversation `conv`? This is the part
/// of the rules that needs nothing but the event itself.
pub fn valid_creation(conv: &ConversationId, e: &Event) -> Result<BroadcastCreated, &'static str> {
    if e.kind != EventKind::BroadcastCreated {
        return Err("not a broadcast");
    }
    if e.id.as_uuid() != conv.as_uuid() || e.conversation_id != *conv {
        return Err("a broadcast is created by the event that carries its id");
    }
    if conv.is_derived() {
        return Err("that id belongs to a direct conversation or to somebody's notes");
    }
    if e.lamport != 1 {
        return Err("a broadcast starts its conversation");
    }
    let Ok(body) = cbor::decode::<BroadcastCreated>(&e.body) else {
        return Err("undecodable body");
    };
    let text = body.text.trim();
    if text.is_empty() && body.attachments.is_empty() {
        return Err("empty broadcast");
    }
    if text.chars().count() > MAX_BROADCAST_CHARS {
        return Err("broadcast text too long");
    }
    if !attachments_ok(&body.attachments) {
        return Err("invalid attachment");
    }
    // Allowed types: anything but programs and scripts, by the name and type the
    // sender states. (What the bytes really are is checked by each recipient once
    // they have them, and nothing is ever opened automatically.)
    if body
        .attachments
        .iter()
        .any(|a| is_executable_name(&a.name) || is_executable_content(&a.mime))
    {
        return Err("programs and scripts are not allowed in a broadcast");
    }
    for (i, a) in body.attachments.iter().enumerate() {
        if body.attachments[..i].iter().any(|b| b.id == a.id) {
            return Err("the same file twice");
        }
    }
    if body.recipients.is_empty() || body.recipients.len() > MAX_BROADCAST_RECIPIENTS {
        return Err("invalid number of recipients");
    }
    let mut seen = HashSet::new();
    for r in &body.recipients {
        let id = r.as_str();
        if id.trim().is_empty() || id != id.trim() || id.len() > 64 {
            return Err("invalid recipient");
        }
        if *r == e.author_employee {
            return Err("the sender is not a recipient");
        }
        if !seen.insert(id) {
            return Err("duplicate recipient");
        }
    }
    let departments_ok = match body.audience {
        BroadcastAudience::Departments => {
            !body.departments.is_empty()
                && body.departments.len() <= MAX_BROADCAST_DEPARTMENTS
                && body
                    .departments
                    .iter()
                    .all(|d| !d.trim().is_empty() && d.len() <= 64)
        }
        _ => body.departments.is_empty(),
    };
    if !departments_ok {
        return Err("department list does not match the audience");
    }
    Ok(body)
}

/// What became of the creating event of a broadcast conversation.
#[derive(Debug, PartialEq, Eq)]
pub enum Creation {
    /// Applied earlier, or not stored yet: nothing to do.
    Unchanged,
    /// Applied now: the broadcast and its message exist.
    Applied,
    /// Refused; the conversation stays empty.
    Rejected(&'static str),
}

/// Apply the creating event of `conv` if it is stored and not applied yet.
pub fn apply_creation(
    conn: &Connection,
    conv: &ConversationId,
    me: Option<&str>,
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
    let verdict = match valid_creation(conv, &e) {
        Err(why) => Err(why),
        Ok(body) => {
            let status: Option<String> = conn
                .query_row(
                    "SELECT status FROM users WHERE employee_id = ?1",
                    params![e.author_employee.as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            if status.as_deref() == Some("active") {
                Ok(body)
            } else {
                Err("the sender is not an active employee of the organization")
            }
        }
    };
    let body = match verdict {
        Ok(b) => b,
        Err(why) => {
            ev::set_applied(conn, &id, ev::REJECTED)?;
            return Ok(Creation::Rejected(why));
        }
    };
    let recipients: Vec<String> = body.recipients.iter().map(|r| r.to_string()).collect();
    broadcasts::create(
        conn,
        &broadcasts::NewBroadcast {
            conversation_id: conv,
            audience: audience_name(body.audience),
            departments_json: &serde_json::to_string(&body.departments)
                .unwrap_or_else(|_| "[]".into()),
            sender_employee: e.author_employee.as_str(),
            sender_device: &e.author_device,
            recipients: &recipients,
            directory_version: body.directory_version,
            created_ms: e.created_ms,
            lamport: e.lamport,
        },
    )?;
    messages::insert(
        conn,
        &messages::NewMessage {
            message_id: &e.id,
            conversation_id: conv,
            sender_employee: e.author_employee.as_str(),
            sender_device: &e.author_device,
            lamport: e.lamport,
            created_ms: e.created_ms,
            text: body.text.trim(),
            mentions_json: "[]",
            reply_to: None,
            has_attachments: !body.attachments.is_empty(),
            send_state: "stored",
            received_ms: now_ms,
            forwarded_from: None,
        },
    )?;
    for a in &body.attachments {
        attachments::insert(
            conn,
            &attachments::NewAttachment {
                attachment_id: &a.id,
                message_id: &e.id,
                conversation_id: conv,
                name: &a.name,
                safe_name: &qtonz_files::safe::sanitize_name(&a.name),
                size: a.size,
                mime: &a.mime,
                width: a.width,
                height: a.height,
                thumb: &a.thumb,
                own: me == Some(e.author_employee.as_str()),
            },
        )?;
    }
    ev::set_applied(conn, &id, ev::APPLIED)?;
    Ok(Creation::Applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use qtonz_proto::{DeviceId, EmployeeId};

    fn body(recipients: &[&str]) -> BroadcastCreated {
        BroadcastCreated {
            audience: BroadcastAudience::Everyone,
            departments: vec![],
            recipients: recipients.iter().map(|r| EmployeeId::new(*r)).collect(),
            text: "Office closed on Friday".into(),
            attachments: vec![],
            directory_version: 3,
        }
    }

    fn event(conv: ConversationId, author: &str, b: &BroadcastCreated) -> Event {
        Event {
            id: EventId(conv.0),
            conversation_id: conv,
            author_device: DeviceId::digest(author.as_bytes()),
            author_employee: EmployeeId::new(author),
            seq: 1,
            lamport: 1,
            created_ms: 1,
            kind: EventKind::BroadcastCreated,
            body: cbor::encode(b).unwrap(),
            signature: vec![],
        }
    }

    #[test]
    fn creation_rules() {
        let conv = ConversationId::new();
        let good = body(&["QT-B", "QT-C"]);
        assert_eq!(
            valid_creation(&conv, &event(conv, "QT-A", &good)),
            Ok(good.clone())
        );

        // Somebody else's id, or not the first event of the conversation.
        let mut e = event(conv, "QT-A", &good);
        e.id = EventId::new();
        assert!(valid_creation(&conv, &e).is_err());
        let mut e = event(conv, "QT-A", &good);
        e.lamport = 2;
        assert!(valid_creation(&conv, &e).is_err());
        // Another kind of event with the right id.
        let mut e = event(conv, "QT-A", &good);
        e.kind = EventKind::GroupCreated;
        assert!(valid_creation(&conv, &e).is_err());

        let bad = |b: BroadcastCreated| valid_creation(&conv, &event(conv, "QT-A", &b)).is_err();
        assert!(bad(body(&[])), "nobody addressed");
        assert!(bad(body(&["QT-B", "QT-B"])), "duplicate");
        assert!(bad(body(&["QT-A", "QT-B"])), "sender named as recipient");
        assert!(bad(body(&["QT-B", " "])), "blank recipient");
        let mut b = body(&["QT-B"]);
        b.text = "   ".into();
        assert!(bad(b), "empty text and no file");
        let mut b = body(&["QT-B"]);
        b.text = "x".repeat(MAX_BROADCAST_CHARS + 1);
        assert!(bad(b), "too long");
        // Departments go with the department audience and with nothing else.
        let mut b = body(&["QT-B"]);
        b.departments = vec!["DEV".into()];
        assert!(bad(b.clone()), "departments on a company broadcast");
        b.audience = BroadcastAudience::Departments;
        assert!(!bad(b.clone()));
        b.departments.clear();
        assert!(bad(b), "department broadcast without departments");
        // Files: up to ten, no programs or scripts, none twice; text may then be empty.
        let file = |name: &str, mime: &str, seed: u8| qtonz_proto::events::AttachmentMeta {
            id: qtonz_proto::ContentHash::digest(&[seed]),
            name: name.into(),
            size: 10,
            mime: mime.into(),
            width: None,
            height: None,
            thumb: vec![],
        };
        let mut b = body(&["QT-B"]);
        b.text = String::new();
        b.attachments = (0..4)
            .map(|i| file(&format!("f{i}.pdf"), "application/pdf", i))
            .collect();
        assert!(!bad(b.clone()), "four files and no text");
        b.attachments
            .push(file("f0-again.pdf", "application/pdf", 0));
        assert!(bad(b.clone()), "the same content twice");
        b.attachments = (0..11)
            .map(|i| file(&format!("f{i}.pdf"), "application/pdf", i))
            .collect();
        assert!(bad(b.clone()), "eleven files");
        for (name, mime) in [
            ("setup.exe", "application/octet-stream"),
            ("holiday.jpg.EXE", "image/jpeg"),
            ("run.ps1", "text/plain"),
            ("notes.txt", "application/x-msdownload"),
        ] {
            b.attachments = vec![file(name, mime, 1)];
            assert!(bad(b.clone()), "{name} ({mime}) must be refused");
        }
        let many: Vec<String> = (0..=MAX_BROADCAST_RECIPIENTS)
            .map(|i| format!("E{i}"))
            .collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(bad(body(&refs)), "too many recipients");
    }

    #[test]
    fn kinds_and_audiences_line_up_with_the_store() {
        for a in [
            BroadcastAudience::Everyone,
            BroadcastAudience::Departments,
            BroadcastAudience::Selected,
        ] {
            assert_eq!(
                broadcasts::kind_of_audience(audience_name(a)),
                Some(kind_of(a))
            );
            assert!(broadcasts::is_kind(kind_of(a)));
        }
    }
}
