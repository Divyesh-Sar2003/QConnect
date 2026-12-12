//! Notifications: who reacted to this employee's messages.
//!
//! The records are written by the sync engine when a reaction to one of this
//! employee's messages is applied (`qtonz-sync::apply`), once per person, emoji and
//! message. They live on this device only: nothing here is sent to anyone, and
//! "read" is this device's own knowledge.
//!
//! Two preferences decide what is done with a new record, both on this device:
//! `ui.reaction_notifications` (off: the bell stays quiet and nothing pops up; the
//! history still lists the reactions) and `ui.notification_sound`.

use crate::api::messaging::{NotificationContent, NotificationView};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use crate::chat::NOTIFICATION_BODY_CHARS;
use qtonz_proto::hello::Presence;
use qtonz_store::repo::notifications::{self, NotificationRow};
use qtonz_store::repo::{broadcasts, conversations, directory};

/// How many notifications the history shows.
const HISTORY_LIMIT: u32 = 300;

fn excerpt(text: &str) -> String {
    let mut out: String = text.chars().take(NOTIFICATION_BODY_CHARS).collect();
    if text.chars().count() > NOTIFICATION_BODY_CHARS {
        out.push('…');
    }
    out
}

impl AppCore {
    async fn reaction_notifications_on(&self) -> bool {
        self.config.read().await.ui.reaction_notifications
    }

    /// Notifications on this device, newest first.
    pub async fn notifications(&self) -> Vec<NotificationView> {
        let me = self.employee_id().map(|e| e.to_string());
        let loaded = self
            .store
            .run(|c| {
                let rows = notifications::list(c, HISTORY_LIMIT)?;
                // For a direct conversation the title is the other person.
                let mut peers = Vec::with_capacity(rows.len());
                for r in &rows {
                    peers.push(match (&r.conversation_id, r.conversation_kind.as_deref()) {
                        (Some(conv), Some("dm")) => conversations::members(c, conv)?,
                        _ => vec![],
                    });
                }
                Ok((rows, peers, directory::list_users(c)?))
            })
            .await;
        let Ok((rows, peers, users)) = loaded else {
            return vec![];
        };
        let name = |id: &str| {
            users
                .iter()
                .find(|u| u.employee_id == id)
                .map(|u| u.display_name.clone())
                .unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string())
        };
        rows.into_iter()
            .zip(peers)
            .map(|(row, members): (NotificationRow, Vec<String>)| {
                let kind = row.conversation_kind.clone().unwrap_or_default();
                let place = if kind == "dm" {
                    members
                        .iter()
                        .find(|m| Some(m.as_str()) != me.as_deref())
                        .map(|m| name(m))
                        .unwrap_or_default()
                } else if broadcasts::is_kind(&kind) {
                    "Broadcast".to_string()
                } else {
                    row.conversation_title.clone().unwrap_or_default()
                };
                NotificationView {
                    actor_name: row.actor.as_deref().map(name).unwrap_or_default(),
                    source: crate::source::of_kind(&kind).to_string(),
                    place,
                    excerpt: match (&row.message_text, row.message_deleted) {
                        (_, true) => None,
                        (Some(t), _) if !t.is_empty() => Some(excerpt(t)),
                        (Some(_), _) if row.message_has_files => Some("📎 File".into()),
                        _ => None,
                    },
                    row,
                }
            })
            .collect()
    }

    /// Unread notifications, as the bell shows them: none while the employee has
    /// switched reaction notifications off.
    pub async fn notifications_unread(&self) -> u32 {
        if !self.reaction_notifications_on().await {
            return 0;
        }
        self.store
            .run(notifications::unread_count)
            .await
            .unwrap_or(0)
    }

    /// Mark one notification, or all of them (`None`), as read on this device.
    pub async fn notifications_mark_read(&self, id: Option<i64>) -> anyhow::Result<()> {
        let changed = self
            .store
            .run(move |c| notifications::mark_read(c, id))
            .await?;
        if changed > 0 {
            self.emit_notifications(0).await;
        }
        Ok(())
    }

    /// Tell the UI that the notifications changed; `new` is how many were just made.
    pub(crate) async fn emit_notifications(&self, new: usize) {
        let on = self.reaction_notifications_on().await;
        let ui = self.config.read().await.ui.clone();
        self.bus.emit(CoreEvent::NotificationsChanged {
            unread: self.notifications_unread().await,
            // Nothing is "new" for someone who asked not to be told.
            new: if on { new as u32 } else { 0 },
            sound: on
                && new > 0
                && ui.notification_sound
                && self.presence.lock().unwrap().manual != Presence::DoNotDisturb,
        });
    }

    /// What to pop up for the newest unread reaction, or `None` when nothing should
    /// be shown: notifications or reaction notifications switched off, Do Not
    /// Disturb, or the conversation muted.
    pub async fn reaction_toast(&self) -> Option<NotificationContent> {
        {
            let cfg = self.config.read().await;
            if !cfg.ui.notifications_enabled || !cfg.ui.reaction_notifications {
                return None;
            }
        }
        if self.presence.lock().unwrap().manual == Presence::DoNotDisturb {
            return None;
        }
        let n = self
            .notifications()
            .await
            .into_iter()
            .find(|n| !n.row.is_read && n.row.kind == notifications::KIND_REACTION)?;
        let conv = n.row.conversation_id?;
        if self
            .store
            .run(move |c| conversations::is_muted(c, &conv))
            .await
            .unwrap_or(false)
        {
            return None;
        }
        let emoji = n.row.emoji.clone().unwrap_or_default();
        let what = if broadcasts::is_kind(n.row.conversation_kind.as_deref().unwrap_or("")) {
            "your broadcast".to_string()
        } else if n.source == crate::source::DIRECT || n.place.is_empty() {
            "your message".to_string()
        } else {
            format!("your message in {}", n.place)
        };
        Some(NotificationContent {
            conversation_id: conv.to_string(),
            source: n.source.clone(),
            title: format!("{} reacted {emoji} to {what}", n.actor_name),
            body: n.excerpt.unwrap_or_default(),
            category: "reaction".into(),
            category_label: crate::source::category_label("reaction", &n.source).to_string(),
            sender: n.actor_name.clone(),
            place: n.place.clone(),
            message_id: n.row.message_id.as_ref().map(|m| m.to_string()),
            // The bell's own event carries the sound for a reaction.
            sound: false,
            key: format!("reaction:{}", n.row.id),
        })
    }
}
