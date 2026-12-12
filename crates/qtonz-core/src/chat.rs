//! Phase 7: what a conversation screen needs beyond the event log — local flags
//! (mute, pin), search, typing indicators, presence and notification content.
//!
//! Typing and presence travel as `EPHEMERAL` frames: never stored, never
//! acknowledged, never queued. A device that is offline simply does not see them.

use crate::api::messaging::{NotificationContent, OwnPresence, SearchHit};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail};
use qtonz_proto::ephemeral::Ephemeral;
use qtonz_proto::hello::Presence;
use qtonz_proto::{ConversationId, DeviceId, Frame, FrameType};
use qtonz_store::repo::{conversations, directory, messages, settings};
use tracing::debug;

/// Longest notification body (characters).
pub(crate) const NOTIFICATION_BODY_CHARS: usize = 140;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PresenceState {
    pub manual: Presence,
    pub idle: bool,
}

impl PresenceState {
    pub fn effective(&self) -> Presence {
        match (self.manual, self.idle) {
            (Presence::Online, true) => Presence::Away,
            (p, _) => p,
        }
    }
}

pub fn presence_name(p: Presence) -> &'static str {
    match p {
        Presence::Online => "online",
        Presence::Away => "away",
        Presence::Busy => "busy",
        Presence::DoNotDisturb => "dnd",
    }
}

pub fn presence_from_name(s: &str) -> Option<Presence> {
    Some(match s {
        "online" => Presence::Online,
        "away" => Presence::Away,
        "busy" => Presence::Busy,
        "dnd" => Presence::DoNotDisturb,
        _ => return None,
    })
}

impl AppCore {
    /* ------------------------------------------------------- local flags */

    pub async fn set_conversation_muted(
        &self,
        conversation_id: &str,
        muted: bool,
    ) -> anyhow::Result<()> {
        let conv = ConversationId::parse(conversation_id)
            .map_err(|_| anyhow!("invalid conversation id"))?;
        if muted && self.is_notes(conv).await {
            bail!("Notes to Self never notify, so there is nothing to mute");
        }
        self.store
            .run(move |c| conversations::set_muted(c, &conv, muted))
            .await?;
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
        Ok(())
    }

    pub async fn set_conversation_pinned(
        &self,
        conversation_id: &str,
        pinned: bool,
    ) -> anyhow::Result<()> {
        let conv = ConversationId::parse(conversation_id)
            .map_err(|_| anyhow!("invalid conversation id"))?;
        if pinned && self.is_notes(conv).await {
            bail!("Notes to Self are always at the top of the list");
        }
        self.store
            .run(move |c| conversations::set_pinned(c, &conv, pinned))
            .await?;
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
        Ok(())
    }

    /// Full-text search in the messages stored on this device.
    pub async fn search_messages(
        &self,
        query: &str,
        conversation_id: Option<&str>,
        limit: u32,
    ) -> anyhow::Result<Vec<SearchHit>> {
        let conv = conversation_id
            .map(|c| ConversationId::parse(c).map_err(|_| anyhow!("invalid conversation id")))
            .transpose()?;
        let q = query.to_string();
        let limit = limit.clamp(1, 200);
        Ok(self
            .store
            .run(move |c| messages::search(c, &q, conv.as_ref(), limit))
            .await?)
    }

    /* ------------------------------------------------------------ typing */

    /// Tell the other members' connected devices that we started or stopped typing.
    pub async fn set_typing(&self, conversation_id: &str, typing: bool) -> anyhow::Result<()> {
        let conv = ConversationId::parse(conversation_id)
            .map_err(|_| anyhow!("invalid conversation id"))?;
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let members = self
            .store
            .run(move |c| conversations::members(c, &conv))
            .await?;
        // Nobody but the writer is in their own notes: there is nobody to tell.
        if !members.iter().any(|m| m == me.as_str()) || self.is_notes(conv).await {
            return Ok(());
        }
        let msg = if typing {
            Ephemeral::TypingStart {
                conversation_id: conv,
            }
        } else {
            Ephemeral::TypingStop {
                conversation_id: conv,
            }
        };
        let frame = Frame::new(FrameType::Ephemeral, &msg)?;
        for c in self.peers.connected().await {
            let emp = c.info.employee_id.as_str();
            if emp != me.as_str() && members.iter().any(|m| m == emp) {
                self.peers.send(&c.device_id(), frame.clone()).await;
            }
        }
        Ok(())
    }

    pub(crate) async fn on_ephemeral(&self, from: DeviceId, msg: Ephemeral) {
        match msg {
            Ephemeral::TypingStart { conversation_id }
            | Ephemeral::TypingStop { conversation_id } => {
                let typing = matches!(msg, Ephemeral::TypingStart { .. });
                let Some(entry) = self.trust.get(&from) else {
                    return;
                };
                let emp = entry.employee_id.to_string();
                // Only members of the conversation may signal in it.
                let check = emp.clone();
                let ok = self
                    .store
                    .run(move |c| conversations::is_member(c, &conversation_id, &check))
                    .await
                    .unwrap_or(false);
                if !ok {
                    debug!(from = %from.short(), "typing signal for a conversation the sender is not in");
                    return;
                }
                self.bus.emit(CoreEvent::Typing {
                    conversation_id: conversation_id.to_string(),
                    employee_id: emp,
                    typing,
                });
            }
            Ephemeral::Presence { presence } => {
                self.peer_presence.lock().unwrap().insert(from, presence);
                self.bus
                    .emit(CoreEvent::PeersChanged(self.connected_peers().await));
            }
        }
    }

    /* ---------------------------------------------------------- presence */

    pub fn own_presence(&self) -> OwnPresence {
        let s = *self.presence.lock().unwrap();
        OwnPresence {
            manual: presence_name(s.manual).into(),
            effective: presence_name(s.effective()).into(),
            idle: s.idle,
        }
    }

    /// Restore the presence the user chose last time (called at start-up).
    pub(crate) async fn load_presence(&self) {
        let saved: Option<String> = self
            .store
            .run(|c| settings::get::<String>(c, "presence_manual"))
            .await
            .unwrap_or(None);
        if let Some(p) = saved.as_deref().and_then(presence_from_name) {
            self.presence.lock().unwrap().manual = p;
            self.peers.set_presence(p);
        }
    }

    /// The user picked a presence. It is remembered across restarts.
    pub async fn set_presence(&self, name: &str) -> anyhow::Result<OwnPresence> {
        let p = presence_from_name(name).ok_or_else(|| anyhow!("unknown presence: {name}"))?;
        self.presence.lock().unwrap().manual = p;
        let now = qtonz_store::now_ms();
        let value = presence_name(p).to_string();
        self.store
            .run(move |c| settings::set(c, "presence_manual", &value, "local", now))
            .await?;
        self.publish_presence().await;
        Ok(self.own_presence())
    }

    /// The desktop shell reports whether the user has been inactive.
    pub async fn set_idle(&self, idle: bool) {
        let changed = {
            let mut s = self.presence.lock().unwrap();
            let before = s.effective();
            s.idle = idle;
            before != s.effective()
        };
        if changed {
            self.publish_presence().await;
        }
    }

    async fn publish_presence(&self) {
        let effective = self.presence.lock().unwrap().effective();
        // Heartbeats carry it from now on; the frame makes the change visible at once.
        self.peers.set_presence(effective);
        if let Ok(f) = Frame::new(
            FrameType::Ephemeral,
            &Ephemeral::Presence {
                presence: effective,
            },
        ) {
            self.peers.broadcast(f).await;
        }
        self.bus
            .emit(CoreEvent::PresenceChanged(self.own_presence()));
    }

    /* ----------------------------------------------------- notifications */

    /// What to show for new messages in a conversation, or `None` when nothing
    /// should be shown: notifications switched off, Do Not Disturb, a muted
    /// conversation, or the newest message being our own.
    pub async fn notification_for(&self, conversation_id: &str) -> Option<NotificationContent> {
        let ui = self.config.read().await.ui.clone();
        if !ui.notifications_enabled {
            return None;
        }
        if self.presence.lock().unwrap().manual == Presence::DoNotDisturb {
            return None;
        }
        let conv = ConversationId::parse(conversation_id).ok()?;
        let me = self.employee_id()?.to_string();
        let (muted, last, users, group, kind, departments, replied_author, file_name, file) = self
            .store
            .run(move |c| {
                // For a department broadcast: the names of the departments addressed.
                let departments = match qtonz_store::repo::broadcasts::get(c, &conv)? {
                    Some(b) if !b.departments.is_empty() => {
                        let known = directory::list_departments(c)?;
                        let names: Vec<String> = b
                            .departments
                            .iter()
                            .map(|d| {
                                known
                                    .iter()
                                    .find(|x| &x.department_id == d)
                                    .map(|x| x.name.clone())
                                    .unwrap_or_else(|| d.clone())
                            })
                            .collect();
                        Some(names.join(", "))
                    }
                    _ => None,
                };
                let last = messages::list(c, &conv, None, 1)?.pop();
                // Whose message the newest one answers, and the file it carries.
                let replied_author = last.as_ref().and_then(|m| m.reply_sender.clone());
                // The first file, how many more there are, and whether this device
                // still has to accept it.
                let file = match last.as_ref() {
                    Some(m) => {
                        let files = qtonz_store::repo::attachments::for_message(c, &m.message_id)?;
                        let more = files.len().saturating_sub(1);
                        files.into_iter().next().map(|a| {
                            let here = a.state == qtonz_store::repo::attachments::LOCAL;
                            (a.name, a.size, here, more)
                        })
                    }
                    None => None,
                };
                let file_name = file.as_ref().map(|f| f.0.clone());
                Ok((
                    conversations::is_muted(c, &conv)?,
                    last,
                    directory::list_users(c)?,
                    qtonz_store::repo::groups::meta(c, &conv)?,
                    qtonz_store::repo::groups::kind(c, &conv)?,
                    // A department channel is announced by its name, as a group is.
                    match qtonz_store::repo::channels::department_of(c, &conv)? {
                        Some(_) => conversations::title(c, &conv)?,
                        None => departments,
                    },
                    replied_author,
                    file_name,
                    file,
                ))
            })
            .await
            .ok()?;
        // The stored kind decides the wording, not whether a group name is known.
        let source = crate::source::of_kind(kind.as_deref().unwrap_or(""));
        // One's own notes are never news, on whichever device they were written.
        if source == crate::source::NOTES {
            return None;
        }
        let last = last?;
        if last.sender_employee == me {
            return None;
        }
        // A muted conversation stays quiet, except when this employee is mentioned.
        let mentioned = last.mentions.contains(&me);
        if muted && !mentioned {
            return None;
        }
        let text = last.text.clone()?;
        let reply_to_me = replied_author.as_deref() == Some(me.as_str());
        let file_only = text.trim().is_empty() && file_name.is_some();
        let category =
            crate::source::notification_category(source, mentioned, reply_to_me, file_only);
        // The switches are per kind of conversation. What is aimed at this employee
        // (a mention, an answer to their message) is told whatever they say.
        let wanted = match category {
            "mention" | "reply" => true,
            "file" => ui.notify_files,
            _ => match source {
                crate::source::DIRECT => ui.notify_direct,
                crate::source::GROUP => ui.notify_groups,
                crate::source::CHANNEL => ui.notify_channels,
                crate::source::DEPARTMENT | crate::source::EVERYONE | crate::source::SELECTED => {
                    ui.notify_broadcasts
                }
                _ => true,
            },
        };
        if !wanted {
            return None;
        }
        let sender = users
            .iter()
            .find(|u| u.employee_id == last.sender_employee)
            .map(|u| u.display_name.clone())
            .unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string());
        // A message that is only a file reads as what it is: a request that waits
        // for Accept (nothing has been transferred), or, where this device already
        // holds the same file, the file's name.
        let request = match (&file, file_only) {
            (Some((name, size, false, more)), true) => Some(format!(
                "{sender} wants to send you {name} ({}){}",
                crate::received::format_bytes(*size),
                match more {
                    0 => String::new(),
                    1 => " and 1 more file".to_string(),
                    n => format!(" and {n} more files"),
                }
            )),
            _ => None,
        };
        let text = if file_only {
            format!("\u{1F4CE} {}", file_name.as_deref().unwrap_or("File"))
        } else {
            text
        };
        let title = crate::source::notification_title(
            source,
            &sender,
            group
                .as_ref()
                .map(|g| g.name.as_str())
                .or(departments.as_deref()),
            mentioned,
        );
        // Where the title names the place and not the person, the body says who wrote.
        let text = match request {
            // The request names its sender itself.
            Some(r) => r,
            None if title.contains(sender.as_str()) => text,
            None => format!("{sender}: {text}"),
        };
        let mut body: String = text.chars().take(NOTIFICATION_BODY_CHARS).collect();
        if text.chars().count() > NOTIFICATION_BODY_CHARS {
            body.push('…');
        }
        let place = group
            .as_ref()
            .map(|g| g.name.clone())
            .or(departments)
            .unwrap_or_default();
        Some(NotificationContent {
            conversation_id: conversation_id.to_string(),
            source: source.to_string(),
            title,
            body,
            category: category.to_string(),
            category_label: crate::source::category_label(category, source).to_string(),
            sender,
            place,
            key: format!("message:{}", last.message_id),
            message_id: Some(last.message_id.to_string()),
            sound: ui.notification_sound,
        })
    }
}
