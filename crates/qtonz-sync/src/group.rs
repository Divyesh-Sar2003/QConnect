//! Group membership as a deterministic function of the group's control events.
//!
//! A group is defined by events of kinds 10–15 (`GroupCreated`, `GroupUpdated`,
//! `MemberAdded`, `MemberRemoved`, `AdminGranted`, `AdminRevoked`). Devices receive
//! them in different orders, so the state is never updated incrementally: every time
//! a control event arrives, **all** control events of the group are replayed in
//! canonical order `(lamport, created_ms, id)`. An event that is not allowed in the
//! state it meets is rejected; everything after it is evaluated without it. Two
//! devices holding the same set of control events therefore compute the same
//! membership history, name and permissions (`docs/02` §5.2, §6.5).
//!
//! Rules:
//! * The group exists from the `GroupCreated` event whose id equals the conversation
//!   id. Its author must be among its admins. Any other `GroupCreated` is rejected.
//! * Only someone who is a member at that point may author a control event.
//! * `GroupUpdated` (name, description, permissions, picture), `AdminGranted`,
//!   `AdminRevoked`: administrators only.
//! * A picture is a JPEG of at most [`MAX_AVATAR_BYTES`] that decodes
//!   ([`avatar_ok`]); an event carrying anything else is rejected as a whole.
//! * `MemberAdded`: administrators, or any member while `allow_member_invite` is set.
//! * `MemberRemoved`: administrators, or a member removing themselves.
//! * A change that would leave a non-empty group without an administrator is rejected.

use crate::error::SyncError;
use qtonz_proto::cbor;
use qtonz_proto::events::{
    AdminChange, Event, EventKind, GroupCreated, GroupPermissions, GroupUpdated, MemberChange,
};
use qtonz_proto::{ConversationId, EventId};
use qtonz_store::repo::events as ev;
use qtonz_store::repo::groups::{self, GroupMeta, MemberInterval};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

pub const ROLE_ADMIN: &str = "admin";
pub const ROLE_MEMBER: &str = "member";
/// Limits checked when a group is created or renamed.
pub const MAX_GROUP_NAME_CHARS: usize = 80;
pub const MAX_GROUP_DESCRIPTION_CHARS: usize = 500;
pub const MAX_GROUP_MEMBERS: usize = 500;
pub use qtonz_proto::events::MAX_AVATAR_BYTES;
/// A picture is made 128 pixels square; nothing larger than this is taken.
pub const MAX_AVATAR_EDGE: u32 = 512;

/// May these bytes be stored as the picture of a group or channel? They must be a
/// JPEG no larger than [`MAX_AVATAR_BYTES`] and [`MAX_AVATAR_EDGE`] that decodes
/// completely. Checked by every device before it stores a picture, whoever sent it.
///
/// The bytes come from another computer. The size and signature are checked first,
/// then the dimensions the header states, and only then is the picture decoded; a
/// decoder that panics on them counts as "not a picture" ([`without_panic`]), so
/// such an event is rejected like any other bad one instead of aborting the
/// transaction it arrived in, again and again.
pub fn avatar_ok(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_AVATAR_BYTES || !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return false;
    }
    let reader = || {
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_AVATAR_EDGE);
        limits.max_image_height = Some(MAX_AVATAR_EDGE);
        limits.max_alloc = Some(8 * 1024 * 1024);
        reader.limits(limits);
        reader
    };
    without_panic(|| {
        let Ok((w, h)) = reader().into_dimensions() else {
            return false;
        };
        if w == 0 || h == 0 || w > MAX_AVATAR_EDGE || h > MAX_AVATAR_EDGE {
            return false;
        }
        #[cfg(test)]
        AVATAR_DECODES.with(|n| n.set(n.get() + 1));
        reader().decode().is_ok()
    })
}

/// Run a check on bytes from elsewhere; a panic inside it is the answer "no".
/// (The panic hook still logs it once.)
pub(crate) fn without_panic(check: impl FnOnce() -> bool) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(check)).unwrap_or(false)
}

#[cfg(test)]
thread_local! {
    /// How many pictures this thread has decoded: the tests of `docs/11` §8 count
    /// with it that nothing is decoded before authority is known, and nothing twice.
    pub(crate) static AVATAR_DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The picture a `GroupUpdated` event asks for is acceptable (or it asks for none).
pub(crate) fn avatar_change_ok(b: &GroupUpdated) -> bool {
    b.avatar
        .as_ref()
        .is_none_or(|a| a.is_empty() || avatar_ok(a))
}

/// Permissions together with the Lamport value from which they apply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PermissionHistory {
    #[serde(default)]
    pub history: Vec<(u64, GroupPermissions)>,
}

impl PermissionHistory {
    pub fn parse(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_default()
    }
    /// Permissions in force at `lamport`.
    pub fn at(&self, lamport: u64) -> GroupPermissions {
        self.history
            .iter()
            .rev()
            .find(|(from, _)| *from <= lamport)
            .map(|(_, p)| p.clone())
            .unwrap_or_default()
    }
    pub fn current(&self) -> GroupPermissions {
        self.history
            .last()
            .map(|(_, p)| p.clone())
            .unwrap_or_default()
    }
}

/// Result of replaying a group's control events.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Replay {
    /// False while the creating event has not arrived; nothing else is meaningful then.
    pub created: bool,
    pub meta: GroupMeta,
    pub intervals: Vec<MemberInterval>,
    pub permissions: PermissionHistory,
    /// Per control event: accepted (`true`) or rejected.
    pub verdicts: Vec<(EventId, bool)>,
}

struct State {
    intervals: Vec<MemberInterval>,
}

impl State {
    fn open(&self, emp: &str) -> Option<usize> {
        self.intervals
            .iter()
            .position(|i| i.employee_id == emp && i.left_lamport.is_none())
    }
    fn role(&self, emp: &str) -> Option<&str> {
        self.open(emp).map(|i| self.intervals[i].role.as_str())
    }
    fn is_admin(&self, emp: &str) -> bool {
        self.role(emp) == Some(ROLE_ADMIN)
    }
    fn members(&self) -> usize {
        self.intervals
            .iter()
            .filter(|i| i.left_lamport.is_none())
            .count()
    }
    fn admins(&self) -> usize {
        self.intervals
            .iter()
            .filter(|i| i.left_lamport.is_none() && i.role == ROLE_ADMIN)
            .count()
    }
    fn join(&mut self, emp: &str, role: &str, e: &Event) {
        self.intervals.push(MemberInterval {
            employee_id: emp.to_string(),
            role: role.to_string(),
            joined_lamport: e.lamport,
            joined_ms: e.created_ms,
            left_lamport: None,
            left_ms: None,
        });
    }
    /// End the open period of `emp`. A period that would be empty is dropped.
    fn leave(&mut self, emp: &str, e: &Event) {
        if let Some(i) = self.open(emp) {
            if self.intervals[i].joined_lamport >= e.lamport {
                self.intervals.remove(i);
            } else {
                self.intervals[i].left_lamport = Some(e.lamport);
                self.intervals[i].left_ms = Some(e.created_ms);
            }
        }
    }
    fn set_role(&mut self, emp: &str, role: &str, e: &Event) {
        let Some(i) = self.open(emp) else { return };
        if self.intervals[i].role == role {
            return;
        }
        if self.intervals[i].joined_lamport >= e.lamport {
            self.intervals[i].role = role.to_string();
        } else {
            self.leave(emp, e);
            self.join(emp, role, e);
        }
    }
}

fn valid_creation(conv: &ConversationId, e: &Event) -> Option<GroupCreated> {
    if e.kind != EventKind::GroupCreated
        || e.id.as_uuid() != conv.as_uuid()
        || e.conversation_id != *conv
    {
        return None;
    }
    // The id of a direct conversation or of somebody's Notes to Self can be
    // computed by anyone: no group is ever created on one.
    if conv.is_derived() {
        return None;
    }
    let body: GroupCreated = cbor::decode(&e.body).ok()?;
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > MAX_GROUP_NAME_CHARS {
        return None;
    }
    if body.description.chars().count() > MAX_GROUP_DESCRIPTION_CHARS
        || body.members.len() > MAX_GROUP_MEMBERS
    {
        return None;
    }
    if !body.admins.contains(&e.author_employee) {
        return None;
    }
    Some(body)
}

/// Replay `events` (the control events of `conv`, in canonical order).
pub fn replay(conv: &ConversationId, events: &[Event]) -> Replay {
    let mut out = Replay::default();
    let Some((created_at, creation)) = events
        .iter()
        .enumerate()
        .find_map(|(i, e)| valid_creation(conv, e).map(|b| (i, b)))
    else {
        return out;
    };
    let first = &events[created_at];
    out.created = true;
    out.meta = GroupMeta {
        name: creation.name.trim().to_string(),
        description: creation.description.clone(),
        created_by: first.author_employee.to_string(),
        created_ms: first.created_ms,
        avatar: None,
    };
    out.permissions
        .history
        .push((first.lamport, creation.permissions.clone()));
    let mut st = State { intervals: vec![] };
    for a in &creation.admins {
        if st.open(a.as_str()).is_none() {
            st.join(a.as_str(), ROLE_ADMIN, first);
        }
    }
    for m in &creation.members {
        if st.open(m.as_str()).is_none() {
            st.join(m.as_str(), ROLE_MEMBER, first);
        }
    }

    for (i, e) in events.iter().enumerate() {
        if i == created_at {
            out.verdicts.push((e.id, true));
            continue;
        }
        // Nothing can precede the creation, and there is only one creation.
        let ok = i > created_at && step(&mut st, &mut out, e);
        out.verdicts.push((e.id, ok));
    }
    st.intervals.sort_by(|a, b| {
        (a.employee_id.as_str(), a.joined_lamport).cmp(&(b.employee_id.as_str(), b.joined_lamport))
    });
    out.intervals = st.intervals;
    out
}

fn step(st: &mut State, out: &mut Replay, e: &Event) -> bool {
    let actor = e.author_employee.as_str();
    let Some(actor_role) = st.role(actor).map(str::to_string) else {
        return false;
    };
    let admin = actor_role == ROLE_ADMIN;
    match e.kind {
        EventKind::GroupUpdated => {
            let Ok(b) = cbor::decode::<GroupUpdated>(&e.body) else {
                return false;
            };
            if !admin {
                return false;
            }
            if let Some(n) = &b.name {
                let n = n.trim();
                if n.is_empty() || n.chars().count() > MAX_GROUP_NAME_CHARS {
                    return false;
                }
            }
            if let Some(d) = &b.description {
                if d.chars().count() > MAX_GROUP_DESCRIPTION_CHARS {
                    return false;
                }
            }
            if !avatar_change_ok(&b) {
                return false;
            }
            if let Some(n) = b.name {
                out.meta.name = n.trim().to_string();
            }
            if let Some(a) = b.avatar {
                // Empty: the picture is removed.
                out.meta.avatar = Some(a.into_vec()).filter(|a| !a.is_empty());
            }
            if let Some(d) = b.description {
                out.meta.description = d;
            }
            if let Some(p) = b.permissions {
                out.permissions.history.push((e.lamport, p));
            }
            true
        }
        EventKind::MemberAdded => {
            let Ok(b) = cbor::decode::<MemberChange>(&e.body) else {
                return false;
            };
            if b.by.as_str() != actor {
                return false;
            }
            if !admin && !out.permissions.at(e.lamport).allow_member_invite {
                return false;
            }
            let target = b.employee_id.as_str();
            if target.is_empty() || st.members() >= MAX_GROUP_MEMBERS {
                return false;
            }
            if st.open(target).is_none() {
                st.join(target, ROLE_MEMBER, e);
            }
            true
        }
        EventKind::MemberRemoved => {
            let Ok(b) = cbor::decode::<MemberChange>(&e.body) else {
                return false;
            };
            let target = b.employee_id.as_str();
            if b.by.as_str() != actor || (!admin && target != actor) {
                return false;
            }
            if st.open(target).is_none() {
                return true; // already gone: nothing to do
            }
            // Never leave the remaining members without an administrator.
            if st.is_admin(target) && st.admins() == 1 && st.members() > 1 {
                return false;
            }
            st.leave(target, e);
            true
        }
        EventKind::AdminGranted => {
            let Ok(b) = cbor::decode::<AdminChange>(&e.body) else {
                return false;
            };
            let target = b.employee_id.as_str();
            if !admin || st.open(target).is_none() {
                return false;
            }
            st.set_role(target, ROLE_ADMIN, e);
            true
        }
        EventKind::AdminRevoked => {
            let Ok(b) = cbor::decode::<AdminChange>(&e.body) else {
                return false;
            };
            let target = b.employee_id.as_str();
            if !admin || st.open(target).is_none() {
                return false;
            }
            if !st.is_admin(target) {
                return true;
            }
            if st.admins() == 1 {
                return false;
            }
            st.set_role(target, ROLE_MEMBER, e);
            true
        }
        // A second GroupCreated, or anything that is not a control event.
        _ => false,
    }
}

/// What a control replay did to the stored state.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ControlOutcome {
    /// New control events were processed.
    pub processed: bool,
    /// Membership or permission history differs from what was stored, and content
    /// events at or after the first new control event exist: the materialized view
    /// of the conversation must be rebuilt.
    pub rebuild: bool,
}

/// Replay the control events of `conv` if any is unapplied, and store the result.
pub fn apply_control(
    conn: &Connection,
    conv: &ConversationId,
    now_ms: i64,
) -> Result<ControlOutcome, SyncError> {
    let stored = ev::control(conn, conv)?;
    let Some(first_new) = stored
        .iter()
        .filter(|(_, applied)| *applied == ev::UNAPPLIED)
        .map(|(e, _)| e.lamport)
        .min()
    else {
        return Ok(ControlOutcome::default());
    };
    let events: Vec<Event> = stored.iter().map(|(e, _)| e.clone()).collect();
    let r = replay(conv, &events);
    if !r.created {
        // The creating event has not arrived yet; keep everything pending.
        return Ok(ControlOutcome::default());
    }
    let old_intervals = groups::intervals(conn, conv)?;
    let old_perms = groups::permissions_json(conn, conv)?;
    let new_perms = serde_json::to_string(&r.permissions).unwrap_or_else(|_| "{}".into());
    let history_changed = old_intervals != r.intervals || old_perms != new_perms;
    let accepted = r.verdicts.iter().filter(|(_, ok)| *ok).count() as u64;
    groups::replace_state(
        conn,
        conv,
        &r.meta,
        &r.intervals,
        &new_perms,
        accepted,
        now_ms,
    )?;
    for ((e, was), (_, ok)) in stored.iter().zip(r.verdicts.iter()) {
        let want = if *ok { ev::APPLIED } else { ev::REJECTED };
        if *was != want {
            if !*ok {
                tracing::warn!(event = %e.id, author = %e.author_employee, kind = ?e.kind, "group event rejected by the membership rules");
            }
            ev::set_applied(conn, &e.id, want)?;
        }
    }
    Ok(ControlOutcome {
        processed: true,
        rebuild: history_changed && ev::has_content_from(conn, conv, first_new)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use qtonz_proto::{DeviceId, EmployeeId};

    struct Log {
        conv: ConversationId,
        events: Vec<Event>,
        lamport: u64,
    }

    impl Log {
        fn new(creator: &str, members: &[&str], perms: GroupPermissions) -> Self {
            let conv = ConversationId::new();
            let mut l = Log {
                conv,
                events: vec![],
                lamport: 0,
            };
            let body = GroupCreated {
                name: "Design".into(),
                description: String::new(),
                image: None,
                members: members.iter().map(|m| EmployeeId::new(*m)).collect(),
                admins: vec![EmployeeId::new(creator)],
                permissions: perms,
            };
            l.push_with_id(
                EventId(conv.0),
                creator,
                EventKind::GroupCreated,
                cbor::encode(&body).unwrap(),
            );
            l
        }
        fn push_with_id(
            &mut self,
            id: EventId,
            author: &str,
            kind: EventKind,
            body: Vec<u8>,
        ) -> EventId {
            self.lamport += 1;
            self.events.push(Event {
                id,
                conversation_id: self.conv,
                author_device: DeviceId::digest(author.as_bytes()),
                author_employee: EmployeeId::new(author),
                seq: self.lamport,
                lamport: self.lamport,
                created_ms: self.lamport,
                kind,
                body,
                signature: vec![],
            });
            id
        }
        fn push(&mut self, author: &str, kind: EventKind, body: Vec<u8>) -> EventId {
            self.push_with_id(EventId::new(), author, kind, body)
        }
        fn member(&mut self, author: &str, kind: EventKind, target: &str) -> EventId {
            let b = MemberChange {
                employee_id: EmployeeId::new(target),
                by: EmployeeId::new(author),
            };
            self.push(author, kind, cbor::encode(&b).unwrap())
        }
        fn admin(&mut self, author: &str, kind: EventKind, target: &str) -> EventId {
            let b = AdminChange {
                employee_id: EmployeeId::new(target),
            };
            self.push(author, kind, cbor::encode(&b).unwrap())
        }
        fn run(&self) -> Replay {
            replay(&self.conv, &self.events)
        }
    }

    fn current(r: &Replay) -> Vec<(String, String)> {
        r.intervals
            .iter()
            .filter(|i| i.left_lamport.is_none())
            .map(|i| (i.employee_id.clone(), i.role.clone()))
            .collect()
    }
    fn ok(r: &Replay, id: EventId) -> bool {
        r.verdicts.iter().find(|(e, _)| *e == id).unwrap().1
    }
    fn pair(e: &str, role: &str) -> (String, String) {
        (e.to_string(), role.to_string())
    }

    #[test]
    fn creation_add_remove_and_roles() {
        let mut l = Log::new("A", &["A", "B"], GroupPermissions::default());
        let r = l.run();
        assert!(r.created);
        assert_eq!(r.meta.name, "Design");
        assert_eq!(
            current(&r),
            vec![pair("A", ROLE_ADMIN), pair("B", ROLE_MEMBER)]
        );

        let add_c = l.member("A", EventKind::MemberAdded, "C");
        let b_adds = l.member("B", EventKind::MemberAdded, "D"); // B is not an admin
        let grant_b = l.admin("A", EventKind::AdminGranted, "B");
        let b_adds_again = l.member("B", EventKind::MemberAdded, "D"); // now allowed
        let c_removes_d = l.member("C", EventKind::MemberRemoved, "D"); // not an admin
        let d_leaves = l.member("D", EventKind::MemberRemoved, "D"); // leaving is allowed
        let r = l.run();
        assert!(ok(&r, add_c) && !ok(&r, b_adds) && ok(&r, grant_b));
        assert!(ok(&r, b_adds_again) && !ok(&r, c_removes_d) && ok(&r, d_leaves));
        assert_eq!(
            current(&r),
            vec![
                pair("A", ROLE_ADMIN),
                pair("B", ROLE_ADMIN),
                pair("C", ROLE_MEMBER)
            ]
        );
        // B has two periods (member, then admin); D joined and left.
        let b: Vec<_> = r
            .intervals
            .iter()
            .filter(|i| i.employee_id == "B")
            .collect();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].left_lamport, Some(b[1].joined_lamport));
        let d: Vec<_> = r
            .intervals
            .iter()
            .filter(|i| i.employee_id == "D")
            .collect();
        assert_eq!(d.len(), 1);
        assert!(d[0].left_lamport.is_some());
    }

    #[test]
    fn a_group_never_loses_its_last_admin() {
        let mut l = Log::new("A", &["A", "B"], GroupPermissions::default());
        let revoke_self = l.admin("A", EventKind::AdminRevoked, "A");
        let leave = l.member("A", EventKind::MemberRemoved, "A");
        let r = l.run();
        assert!(!ok(&r, revoke_self), "last admin cannot be revoked");
        assert!(
            !ok(&r, leave),
            "last admin cannot leave while others remain"
        );
        // With a second admin both become possible, but not for both of them.
        let grant = l.admin("A", EventKind::AdminGranted, "B");
        let a_leaves = l.member("A", EventKind::MemberRemoved, "A");
        let b_revokes_self = l.admin("B", EventKind::AdminRevoked, "B");
        let r = l.run();
        assert!(ok(&r, grant) && ok(&r, a_leaves) && !ok(&r, b_revokes_self));
        assert_eq!(current(&r), vec![pair("B", ROLE_ADMIN)]);
        // The last person may leave an otherwise empty group.
        let b_leaves = l.member("B", EventKind::MemberRemoved, "B");
        let r = l.run();
        assert!(ok(&r, b_leaves));
        assert!(current(&r).is_empty());
    }

    #[test]
    fn concurrent_removals_of_each_other_converge() {
        // A and B are both admins and remove each other at the same Lamport value.
        let mut l = Log::new("A", &["A", "B", "C"], GroupPermissions::default());
        l.admin("A", EventKind::AdminGranted, "B");
        let x = l.member("A", EventKind::MemberRemoved, "B");
        let y = l.member("B", EventKind::MemberRemoved, "A");
        // Make them concurrent: same lamport, order decided by (created_ms, id).
        let n = l.events.len();
        l.events[n - 1].lamport = l.events[n - 2].lamport;
        l.events[n - 1].created_ms = l.events[n - 2].created_ms;
        l.events.sort_by_key(|e| e.order_key());
        let r1 = l.run();
        // Exactly one wins, whichever sorts first; the loser was no longer a member.
        assert!(ok(&r1, x) != ok(&r1, y));
        assert_eq!(
            current(&r1)
                .iter()
                .filter(|(_, role)| role == ROLE_ADMIN)
                .count(),
            1
        );
        // The result does not depend on anything but the set of events.
        let again = replay(&l.conv, &l.events);
        assert_eq!(r1, again);
    }

    #[test]
    fn member_invite_permission_and_its_history() {
        let mut l = Log::new("A", &["A", "B"], GroupPermissions::default());
        let early = l.member("B", EventKind::MemberAdded, "C");
        let allow = GroupUpdated {
            permissions: Some(GroupPermissions {
                allow_member_invite: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let upd = l.push("A", EventKind::GroupUpdated, cbor::encode(&allow).unwrap());
        let later = l.member("B", EventKind::MemberAdded, "C");
        let rename_by_member = l.push(
            "B",
            EventKind::GroupUpdated,
            cbor::encode(&GroupUpdated {
                name: Some("Hijacked".into()),
                ..Default::default()
            })
            .unwrap(),
        );
        let r = l.run();
        assert!(!ok(&r, early) && ok(&r, upd) && ok(&r, later) && !ok(&r, rename_by_member));
        assert_eq!(r.meta.name, "Design");
        assert!(!r.permissions.at(2).allow_member_invite);
        assert!(r.permissions.at(3).allow_member_invite);
        assert!(r.permissions.current().allow_member_invite);
    }

    /// A small real JPEG, as the core makes them.
    pub(crate) fn jpeg(shade: u8) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([shade, 40, 200]));
        let mut out = Vec::new();
        img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut out, 80,
        ))
        .unwrap();
        out
    }

    #[test]
    fn a_picture_is_set_by_administrators_and_must_be_a_small_jpeg() {
        let picture = |bytes: Vec<u8>| {
            cbor::encode(&GroupUpdated {
                avatar: Some(serde_bytes_buf(bytes)),
                ..Default::default()
            })
            .unwrap()
        };
        fn serde_bytes_buf(b: Vec<u8>) -> qtonz_proto::events::AvatarBytes {
            qtonz_proto::events::AvatarBytes::from(b)
        }
        let mut l = Log::new("A", &["A", "B"], GroupPermissions::default());
        assert_eq!(l.run().meta.avatar, None);
        let first = jpeg(10);
        assert!(avatar_ok(&first));
        let set = l.push("A", EventKind::GroupUpdated, picture(first.clone()));
        let by_member = l.push("B", EventKind::GroupUpdated, picture(jpeg(99)));
        let r = l.run();
        assert!(ok(&r, set) && !ok(&r, by_member));
        assert_eq!(r.meta.avatar.as_deref(), Some(first.as_slice()));
        assert_eq!(r.meta.name, "Design", "the name is untouched");

        // Not an image, a truncated image, another format, too many bytes, too
        // many pixels: each is refused and the picture stays.
        let mut cut = first.clone();
        cut.truncate(first.len() / 2);
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A].to_vec();
        let mut heavy = first.clone();
        heavy.resize(MAX_AVATAR_BYTES + 1, 0);
        let wide = {
            let img = image::RgbImage::from_pixel(MAX_AVATAR_EDGE + 8, 8, image::Rgb([1, 2, 3]));
            let mut out = Vec::new();
            img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut out, 50,
            ))
            .unwrap();
            out
        };
        // Too many bytes, the wrong signature and too many pixels are turned away
        // before anything is decoded.
        let decoded = AVATAR_DECODES.with(|n| n.get());
        for early in [&b"hello".to_vec(), &png, &heavy, &wide] {
            assert!(!avatar_ok(early));
        }
        assert_eq!(AVATAR_DECODES.with(|n| n.get()), decoded);
        // A decoder that panics on hostile bytes is an answer, "not a picture",
        // not the end of the transaction the event arrived in.
        assert!(!without_panic(|| panic!(
            "index out of bounds in a decoder"
        )));
        assert!(without_panic(|| true));
        for bad in [b"hello".to_vec(), cut, png, heavy, wide] {
            assert!(!avatar_ok(&bad));
            let id = l.push("A", EventKind::GroupUpdated, picture(bad));
            let r = l.run();
            assert!(!ok(&r, id));
            assert_eq!(r.meta.avatar.as_deref(), Some(first.as_slice()));
        }
        // A bad picture takes the rest of its event with it.
        let mixed = l.push(
            "A",
            EventKind::GroupUpdated,
            cbor::encode(&GroupUpdated {
                name: Some("Renamed".into()),
                avatar: Some(serde_bytes_buf(b"nope".to_vec())),
                ..Default::default()
            })
            .unwrap(),
        );
        assert!(!ok(&l.run(), mixed));
        assert_eq!(l.run().meta.name, "Design");

        // Changed, then removed; a rename in between leaves the picture alone.
        let second = jpeg(200);
        l.push("A", EventKind::GroupUpdated, picture(second.clone()));
        l.push(
            "A",
            EventKind::GroupUpdated,
            cbor::encode(&GroupUpdated {
                name: Some("Studio".into()),
                ..Default::default()
            })
            .unwrap(),
        );
        let r = l.run();
        assert_eq!(r.meta.avatar.as_deref(), Some(second.as_slice()));
        assert_eq!(r.meta.name, "Studio");
        let removed = l.push("A", EventKind::GroupUpdated, picture(vec![]));
        let r = l.run();
        assert!(ok(&r, removed));
        assert_eq!(r.meta.avatar, None);

        // An event written before pictures existed still decodes.
        #[derive(Serialize)]
        struct Old {
            name: Option<String>,
        }
        let old: GroupUpdated = cbor::decode(
            &cbor::encode(&Old {
                name: Some("x".into()),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(old.avatar, None);
    }

    #[test]
    fn forged_or_missing_creation() {
        let mut l = Log::new("A", &["A", "B"], GroupPermissions::default());
        // A second creation for the same conversation, by someone else.
        let forged = GroupCreated {
            name: "Mine".into(),
            description: String::new(),
            image: None,
            members: vec![EmployeeId::new("Z")],
            admins: vec![EmployeeId::new("Z")],
            permissions: GroupPermissions::default(),
        };
        let f = l.push("Z", EventKind::GroupCreated, cbor::encode(&forged).unwrap());
        let r = l.run();
        assert!(!ok(&r, f));
        assert_eq!(r.meta.name, "Design");
        // Without the creating event nothing is decided.
        let without: Vec<Event> = l.events[1..].to_vec();
        assert!(!replay(&l.conv, &without).created);
        // An author who does not list themselves as admin cannot create a group.
        let conv = ConversationId::new();
        let bad = Event {
            id: EventId(conv.0),
            conversation_id: conv,
            author_device: DeviceId::digest(b"z"),
            author_employee: EmployeeId::new("Z"),
            seq: 1,
            lamport: 1,
            created_ms: 1,
            kind: EventKind::GroupCreated,
            body: cbor::encode(&GroupCreated {
                name: "x".into(),
                description: String::new(),
                image: None,
                members: vec![EmployeeId::new("A")],
                admins: vec![EmployeeId::new("A")],
                permissions: GroupPermissions::default(),
            })
            .unwrap(),
            signature: vec![],
        };
        assert!(!replay(&conv, &[bad]).created);
    }
}
