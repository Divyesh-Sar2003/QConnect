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
use qtonz_proto::{ConversationId, EmployeeId, EventId};
use qtonz_store::repo::{channels, directory, events as events_repo, groups};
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

    /// A group or a department channel as its details panel shows it.
    pub async fn group_info(&self, conversation_id: &str) -> anyhow::Result<GroupInfo> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self.employee_id().map(|e| e.to_string());
        let me_q = me.clone().unwrap_or_default();
        let (kind, meta, members, perms, users, created_ms, department, manages) = self
            .store
            .run(move |c| {
                let kind = groups::kind(c, &conv)?.unwrap_or_default();
                let channel = kind == channels::KIND;
                // A channel exists once its creating event has been applied here.
                let meta = if channel && !channels::exists(c, &conv)? {
                    None
                } else {
                    groups::meta_of_kind(c, &conv, &kind)?
                };
                // When it was created, by the event that created it: the row itself
                // only knows when this device first heard of the conversation.
                let created_ms = if channel {
                    channels::created_ms(c, &conv)?
                } else {
                    events_repo::get(c, &EventId(conv.0))?.map(|e| e.created_ms)
                };
                let department = match channels::department_of(c, &conv)? {
                    Some(d) => Some(
                        directory::list_departments(c)?
                            .into_iter()
                            .find(|x| x.department_id == d)
                            .map(|x| x.name)
                            .unwrap_or(d),
                    ),
                    None => None,
                };
                Ok((
                    kind,
                    meta,
                    groups::current_members(c, &conv)?,
                    groups::permissions_json(c, &conv)?,
                    directory::list_users(c)?,
                    created_ms,
                    department,
                    qtonz_sync::channel::may_manage(c, &conv, &me_q).unwrap_or(false),
                ))
            })
            .await?;
        let channel = kind == channels::KIND;
        if kind != "group" && !channel {
            bail!("this conversation is not a group");
        }
        let meta = meta.ok_or_else(|| anyhow!("this conversation is not a group"))?;
        let my_role = members
            .iter()
            .find(|m| Some(m.employee_id.as_str()) == me.as_deref())
            .map(|m| m.role.clone());
        let name_of = |id: &str| {
            users
                .iter()
                .find(|u| u.employee_id == id)
                .map(|u| u.display_name.clone())
                .unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string())
        };
        Ok(GroupInfo {
            conversation_id: conversation_id.to_string(),
            name: meta.name,
            description: meta.description,
            created_by_name: name_of(&meta.created_by),
            created_by: meta.created_by,
            created_ms: created_ms.unwrap_or(meta.created_ms),
            kind,
            avatar: meta
                .avatar
                .as_deref()
                .map(qtonz_store::repo::conversations::avatar_data_url),
            department_name: department,
            can_edit: if channel {
                manages
            } else {
                my_role.as_deref() == Some(qtonz_sync::group::ROLE_ADMIN)
            },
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

    /// The stored name, description and picture of a group or a channel, whether
    /// it is a channel, and a group's permission history.
    async fn managed(
        &self,
        conv: ConversationId,
    ) -> anyhow::Result<(groups::GroupMeta, bool, String)> {
        let (kind, meta, perms) = self
            .store
            .run(move |c| {
                let kind = groups::kind(c, &conv)?.unwrap_or_default();
                let meta =
                    if kind == "group" || (kind == channels::KIND && channels::exists(c, &conv)?) {
                        groups::meta_of_kind(c, &conv, &kind)?
                    } else {
                        None
                    };
                Ok((kind, meta, groups::permissions_json(c, &conv)?))
            })
            .await?;
        let meta = meta.ok_or_else(|| anyhow!("this conversation is not a group"))?;
        Ok((meta, kind == channels::KIND, perms))
    }

    /// Who is refused, in words, when a change to a group or channel is not allowed.
    fn refusal(channel: bool, e: anyhow::Error) -> anyhow::Error {
        if channel {
            anyhow!("only the person who created the channel, or someone who has permission to create channels, can change it ({e})")
        } else {
            anyhow!("only a group administrator can change the group ({e})")
        }
    }

    /// Change name, description and/or permissions. In a group: administrators
    /// only. In a department channel: its creator or a holder of the permission to
    /// create channels, and there are no permissions to change. The conversation stays
    /// the same one: its id, members and messages are not touched.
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
        let (meta, channel, perms) = self.managed(conv).await?;
        if channel && permissions.is_some() {
            bail!("a department channel has no permissions to change");
        }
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
            avatar: None,
        };
        if body.name.is_none() && body.description.is_none() && body.permissions.is_none() {
            return Ok(());
        }
        self.author(conv, EventKind::GroupUpdated, cbor::encode(&body)?)
            .await
            .map_err(|e| Self::refusal(channel, e))?;
        Ok(())
    }

    /// Set the picture of a group or channel from an image file on this computer
    /// (`Some(path)`), or remove it (`None`). The same people as for the name. The
    /// picture is made small here ([`crate::files::make_avatar`]) and travels inside
    /// the signed event, so members who are away receive it with everything else.
    pub async fn group_set_picture(
        &self,
        conversation_id: &str,
        path: Option<String>,
    ) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let (meta, channel, _) = self.managed(conv).await?;
        let picture = match path {
            Some(p) => {
                let p = std::path::PathBuf::from(p.trim());
                tokio::task::spawn_blocking(move || crate::files::make_avatar(&p)).await??
            }
            None => Vec::new(),
        };
        // Nothing to remove, or the very same picture again: no event.
        if meta.avatar.as_deref().unwrap_or_default() == picture.as_slice() {
            return Ok(());
        }
        let body = GroupUpdated {
            avatar: Some(picture.into()),
            ..Default::default()
        };
        self.author(conv, EventKind::GroupUpdated, cbor::encode(&body)?)
            .await
            .map_err(|e| Self::refusal(channel, e))?;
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
        let (events, cleared) = self
            .store
            .run(move |c| {
                Ok((
                    events_repo::control(c, &conv)?,
                    qtonz_store::repo::conversations::cleared_lamport(c, &conv)?,
                ))
            })
            .await?;
        let mut out = Vec::new();
        for (e, applied) in events {
            // Not what a chat deleted on this device held when it was deleted.
            if applied != events_repo::APPLIED || e.lamport <= cleared {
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
                        if let Some(a) = &b.avatar {
                            let kind = if a.is_empty() {
                                "picture_removed"
                            } else {
                                "picture"
                            };
                            push(":picture", kind, None, None);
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
