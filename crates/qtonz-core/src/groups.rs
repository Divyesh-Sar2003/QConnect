//! Group conversations: creating them, changing them, and describing them to the UI.
//!
//! Every change is a signed event; who may make it is decided by the membership
//! rules in `qtonz-sync::group`, identically on every device. An operation the rules
//! refuse fails here and nothing is stored or sent.

use crate::api::messaging::{
    CreateGroupRequest, GroupInfo, GroupMemberView, GroupNotice, GroupPermissionsView,
};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail};
use qtonz_proto::cbor;
use qtonz_proto::events::{
    AdminChange, EventKind, GroupCreated, GroupPermissions, GroupUpdated, MemberChange,
};
use qtonz_proto::EmployeeId;
use qtonz_store::repo::{directory, events as events_repo, groups};
use qtonz_sync::group::{
    PermissionHistory, MAX_GROUP_DESCRIPTION_CHARS, MAX_GROUP_MEMBERS, MAX_GROUP_NAME_CHARS,
};

fn to_view(p: &GroupPermissions) -> GroupPermissionsView {
    GroupPermissionsView {
        allow_member_invite: p.allow_member_invite,
        allow_member_post: p.allow_member_post,
        share_history_on_join: p.share_history_on_join,
    }
}

fn from_view(p: &GroupPermissionsView) -> GroupPermissions {
    GroupPermissions {
        allow_member_invite: p.allow_member_invite,
        allow_member_post: p.allow_member_post,
        share_history_on_join: p.share_history_on_join,
    }
}

fn check_name(name: &str) -> anyhow::Result<String> {
    let n = name.trim();
    if n.is_empty() {
        bail!("the group needs a name");
    }
    if n.chars().count() > MAX_GROUP_NAME_CHARS {
        bail!("the group name is longer than {MAX_GROUP_NAME_CHARS} characters");
    }
    Ok(n.to_string())
}

fn check_description(d: &str) -> anyhow::Result<String> {
    let d = d.trim();
    if d.chars().count() > MAX_GROUP_DESCRIPTION_CHARS {
        bail!("the description is longer than {MAX_GROUP_DESCRIPTION_CHARS} characters");
    }
    Ok(d.to_string())
}

impl AppCore {
    /// An active employee of the directory, or an error naming what is wrong.
    async fn directory_employee(&self, employee_id: &str) -> anyhow::Result<EmployeeId> {
        let emp = employee_id.trim().to_string();
        let lookup = emp.clone();
        let user = self
            .store
            .run(move |c| {
                Ok(directory::list_users(c)?
                    .into_iter()
                    .find(|u| u.employee_id == lookup))
            })
            .await?;
        match user {
            None => bail!("{emp} is not in the organization directory"),
            Some(u) if u.status != "active" => bail!("{emp} has been deactivated"),
            Some(_) => Ok(EmployeeId::new(emp)),
        }
    }

    /// Create a group with this employee as its first administrator. Returns its id.
    pub async fn create_group(&self, req: CreateGroupRequest) -> anyhow::Result<String> {
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let name = check_name(&req.name)?;
        let description = check_description(&req.description)?;
        if req.members.len() >= MAX_GROUP_MEMBERS {
            bail!("a group can have at most {MAX_GROUP_MEMBERS} members");
        }
        let mut members: Vec<EmployeeId> = Vec::new();
        for m in &req.members {
            let e = self.directory_employee(m).await?;
            if e != me && !members.contains(&e) {
                members.push(e);
            }
        }
        let permissions = match &req.permissions {
            Some(p) => from_view(p),
            // Whether newcomers see earlier messages follows the organization policy
            // unless the creator decides otherwise.
            None => GroupPermissions {
                share_history_on_join: self.current_policy().await.share_history_on_join,
                ..Default::default()
            },
        };
        let authored = self
            .sync_run(move |s| s.create_group(&name, &description, &members, permissions))
            .await?;
        let conv = authored.event.conversation_id;
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
        for d in &authored.targets {
            self.drain_queue(*d).await;
        }
        self.emit_pending().await;
        Ok(conv.to_string())
    }

    pub async fn group_info(&self, conversation_id: &str) -> anyhow::Result<GroupInfo> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self.employee_id().map(|e| e.to_string());
        let (meta, members, perms, users) = self
            .store
            .run(move |c| {
                Ok((
                    groups::meta(c, &conv)?,
                    groups::current_members(c, &conv)?,
                    groups::permissions_json(c, &conv)?,
                    directory::list_users(c)?,
                ))
            })
            .await?;
        let meta = meta.ok_or_else(|| anyhow!("this conversation is not a group"))?;
        let my_role = members
            .iter()
            .find(|m| Some(m.employee_id.as_str()) == me.as_deref())
            .map(|m| m.role.clone());
        Ok(GroupInfo {
            conversation_id: conversation_id.to_string(),
            name: meta.name,
            description: meta.description,
            created_by: meta.created_by,
            created_ms: meta.created_ms,
            permissions: to_view(&PermissionHistory::parse(&perms).current()),
            members: members
                .into_iter()
                .map(|m| GroupMemberView {
                    display_name: users
                        .iter()
                        .find(|u| u.employee_id == m.employee_id)
                        .map(|u| u.display_name.clone())
                        .unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string()),
                    employee_id: m.employee_id,
                    role: m.role,
                })
                .collect(),
            my_role,
        })
    }

    /// Change name, description and/or permissions (administrators only).
    pub async fn group_update(
        &self,
        conversation_id: &str,
        name: Option<String>,
        description: Option<String>,
        permissions: Option<GroupPermissionsView>,
    ) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        // Only what actually differs becomes an event: saving a form unchanged, or
        // twice, must not add "renamed" lines to everybody's conversation.
        let (meta, perms) = self
            .store
            .run(move |c| Ok((groups::meta(c, &conv)?, groups::permissions_json(c, &conv)?)))
            .await?;
        let meta = meta.ok_or_else(|| anyhow!("this conversation is not a group"))?;
        let current = PermissionHistory::parse(&perms).current();
        let body = GroupUpdated {
            name: name
                .as_deref()
                .map(check_name)
                .transpose()?
                .filter(|n| *n != meta.name),
            description: description
                .as_deref()
                .map(check_description)
                .transpose()?
                .filter(|d| *d != meta.description),
            image: None,
            permissions: permissions
                .as_ref()
                .map(from_view)
                .filter(|p| *p != current),
        };
        if body.name.is_none() && body.description.is_none() && body.permissions.is_none() {
            return Ok(());
        }
        self.author(conv, EventKind::GroupUpdated, cbor::encode(&body)?)
            .await
            .map_err(|e| anyhow!("only a group administrator can change the group ({e})"))?;
        Ok(())
    }

    pub async fn group_add_member(
        &self,
        conversation_id: &str,
        employee_id: &str,
    ) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let target = self.directory_employee(employee_id).await?;
        let body = MemberChange {
            employee_id: target,
            by: me,
        };
        self.author(conv, EventKind::MemberAdded, cbor::encode(&body)?)
            .await
            .map_err(|e| anyhow!("you are not allowed to add people to this group ({e})"))?;
        Ok(())
    }

    /// Remove someone (administrators), or leave (`employee_id` = this employee).
    pub async fn group_remove_member(
        &self,
        conversation_id: &str,
        employee_id: &str,
    ) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let leaving = me.as_str() == employee_id.trim();
        let body = MemberChange {
            employee_id: EmployeeId::new(employee_id.trim()),
            by: me,
        };
        self.author(conv, EventKind::MemberRemoved, cbor::encode(&body)?)
            .await
            .map_err(|e| {
                if leaving {
                    anyhow!("you are the only administrator: make someone else an administrator before you leave ({e})")
                } else {
                    anyhow!("only a group administrator can remove people, and a group must keep an administrator ({e})")
                }
            })?;
        Ok(())
    }

    pub async fn group_leave(&self, conversation_id: &str) -> anyhow::Result<()> {
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        self.group_remove_member(conversation_id, me.as_str()).await
    }

    pub async fn group_set_admin(
        &self,
        conversation_id: &str,
        employee_id: &str,
        admin: bool,
    ) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let body = AdminChange {
            employee_id: EmployeeId::new(employee_id.trim()),
        };
        let kind = if admin {
            EventKind::AdminGranted
        } else {
            EventKind::AdminRevoked
        };
        self.author(conv, kind, cbor::encode(&body)?)
            .await
            .map_err(|e| {
                anyhow!("only a group administrator can change roles, and a group must keep an administrator ({e})")
            })?;
        Ok(())
    }

    /// The accepted changes to a group, in order, for display between the messages.
    pub async fn group_notices(&self, conversation_id: &str) -> anyhow::Result<Vec<GroupNotice>> {
        let conv = Self::parse_conv(conversation_id)?;
        let events = self
            .store
            .run(move |c| events_repo::control(c, &conv))
            .await?;
        let mut out = Vec::new();
        for (e, applied) in events {
            if applied != events_repo::APPLIED {
                continue;
            }
            let actor = e.author_employee.to_string();
            let mut push =
                |suffix: &str, kind: &str, target: Option<String>, text: Option<String>| {
                    out.push(GroupNotice {
                        id: format!("{}{suffix}", e.id),
                        lamport: e.lamport,
                        created_ms: e.created_ms,
                        kind: kind.to_string(),
                        actor: actor.clone(),
                        target,
                        text,
                    });
                };
            match e.kind {
                EventKind::GroupCreated => {
                    if let Ok(b) = cbor::decode::<GroupCreated>(&e.body) {
                        push("", "created", None, Some(b.name));
                    }
                }
                EventKind::GroupUpdated => {
                    if let Ok(b) = cbor::decode::<GroupUpdated>(&e.body) {
                        if let Some(n) = b.name {
                            push(":name", "renamed", None, Some(n));
                        }
                        if b.description.is_some() {
                            push(":description", "description", None, None);
                        }
                        if b.permissions.is_some() {
                            push(":permissions", "permissions", None, None);
                        }
                    }
                }
                EventKind::MemberAdded | EventKind::MemberRemoved => {
                    if let Ok(b) = cbor::decode::<MemberChange>(&e.body) {
                        let target = b.employee_id.to_string();
                        let kind = match (e.kind, target == actor) {
                            (EventKind::MemberAdded, _) => "added",
                            (_, true) => "left",
                            (_, false) => "removed",
                        };
                        push("", kind, Some(target), None);
                    }
                }
                EventKind::AdminGranted | EventKind::AdminRevoked => {
                    if let Ok(b) = cbor::decode::<AdminChange>(&e.body) {
                        let kind = if e.kind == EventKind::AdminGranted {
                            "admin_granted"
                        } else {
                            "admin_revoked"
                        };
                        push("", kind, Some(b.employee_id.to_string()), None);
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }
}
