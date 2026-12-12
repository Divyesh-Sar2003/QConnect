//! What a reader does with a message or a chat beyond writing in it (`docs/11` §4):
//! forwarding, Saved Messages, marking as unread and deleting a chat.
//!
//! Only forwarding sends anything: it authors an ordinary message in each target
//! conversation, under the rules that apply to any message there. The other three
//! are kept on this device and never told to anyone.

use crate::api::messaging::{ForwardFailure, ForwardOutcome, ForwardSent, SavedRow};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail};
use qtonz_proto::cbor;
use qtonz_proto::events::{AttachmentMeta, EventKind, ForwardedFrom, MessageCreated};
use qtonz_proto::{ConversationId, EmployeeId};
use qtonz_store::repo::{
    attachments, broadcasts, conversations, deletions, directory, groups, messages, saved,
};
use tracing::info;

/// Conversations one forward may go to.
pub const MAX_FORWARD_TARGETS: usize = 30;
/// Why Notes to Self refuse "Mark as unread".
const NOTES_NEVER_UNREAD: &str = "Notes to Self are never unread";
/// Entries the Saved Messages screen lists.
const SAVED_LISTED: u32 = 1000;

impl AppCore {
    fn changed(&self, conv: ConversationId) {
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
    }

    /* ------------------------------------------------------------ forward */

    /// Forward a message into one or several conversations. Each receives a new
    /// message of this employee with the same text and files, marked as forwarded
    /// and naming who wrote the original (a forward of a forward keeps the first
    /// author).
    ///
    /// A file is passed on only if this device holds it: the people in the target
    /// conversation fetch it from here. Files that are not here are left out and
    /// named in the result. Whether this employee may post in a target is decided
    /// by the rules of that conversation, as for any message; a target that refuses
    /// is reported and the others still receive it.
    pub async fn forward_message(
        &self,
        message_id: &str,
        targets: &[String],
    ) -> anyhow::Result<ForwardOutcome> {
        let id = Self::parse_msg(message_id)?;
        if self.employee_id().is_none() {
            bail!("this device is not enrolled");
        }
        let mut convs: Vec<ConversationId> = Vec::new();
        for t in targets {
            let c = Self::parse_conv(t)?;
            if !convs.contains(&c) {
                convs.push(c);
            }
        }
        if convs.is_empty() {
            bail!("choose at least one conversation to forward to");
        }
        if convs.len() > MAX_FORWARD_TARGETS {
            bail!(
                "a message can be forwarded to at most {MAX_FORWARD_TARGETS} conversations at once"
            );
        }
        let loaded = self
            .store
            .run(move |c| {
                let Some(m) = messages::get(c, &id)? else {
                    return Ok(None);
                };
                if deletions::is_hidden(c, &id)? {
                    return Ok(None);
                }
                let files = attachments::carried(c, &id)?;
                // Who wrote it: the first author of a forward, else its sender.
                let origin = m
                    .forwarded_from_employee
                    .clone()
                    .unwrap_or_else(|| m.sender_employee.clone());
                let known = directory::list_users(c)?
                    .into_iter()
                    .find(|u| u.employee_id == origin)
                    .map(|u| u.display_name);
                Ok(Some((m, files, origin, known)))
            })
            .await?;
        let Some((source, files, origin, known)) = loaded else {
            bail!("this message is not on this device");
        };
        if source.deleted_ms.is_some() {
            bail!("a deleted message cannot be forwarded");
        }
        // Nothing hidden travels in the name (direction overrides, zero-width
        // characters): a receiver would refuse the whole message.
        let name = qtonz_sync::apply::visible_name(
            &known
                .or(source.forwarded_from_name.clone())
                .unwrap_or_default(),
        );
        let mut carried: Vec<AttachmentMeta> = Vec::new();
        let mut skipped_files: Vec<String> = Vec::new();
        for f in files {
            // On this device, and really there: the recipients fetch it from here.
            let here = f.local_path.as_deref().is_some_and(|p| {
                std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == f.size)
            });
            if here {
                carried.push(AttachmentMeta {
                    id: f.attachment_id,
                    name: f.name,
                    size: f.size,
                    mime: f.mime,
                    width: f.width,
                    height: f.height,
                    thumb: f.thumb,
                });
            } else {
                skipped_files.push(f.name);
            }
        }
        let text = source.text.clone().unwrap_or_default().trim().to_string();
        if text.is_empty() && carried.is_empty() {
            if skipped_files.is_empty() {
                bail!("this message has nothing to forward");
            }
            bail!(
                "this message is only a file that is not on this computer ({}); download it first to forward it",
                skipped_files.join(", ")
            );
        }
        let body = cbor::encode(&MessageCreated {
            text,
            mentions: vec![],
            reply_to: None,
            attachments: carried,
            forwarded_from: Some(ForwardedFrom {
                employee_id: EmployeeId::new(origin),
                display_name: name,
            }),
        })?;
        let mut sent = Vec::new();
        let mut failed = Vec::new();
        for conv in convs {
            let is_broadcast = self
                .store
                .run(move |c| Ok(groups::kind(c, &conv)?.is_some_and(|k| broadcasts::is_kind(&k))))
                .await?;
            let result = if is_broadcast {
                Err(anyhow!("a broadcast is not a conversation to write in"))
            } else {
                self.author(conv, EventKind::MessageCreated, body.clone())
                    .await
            };
            match result {
                Ok(message) => sent.push(ForwardSent {
                    conversation_id: conv.to_string(),
                    message_id: message.to_string(),
                }),
                Err(e) => {
                    let why = e.to_string();
                    let reason = if why.contains("not a member") {
                        "you are not a member of that conversation".to_string()
                    } else if why.contains("not allowed") {
                        "you may not post in that conversation".to_string()
                    } else if why.contains("unknown conversation") {
                        "that conversation is not on this device".to_string()
                    } else {
                        why
                    };
                    failed.push(ForwardFailure {
                        conversation_id: conv.to_string(),
                        reason,
                    });
                }
            }
        }
        info!(
            to = sent.len(),
            refused = failed.len(),
            files_left_out = skipped_files.len(),
            "message forwarded"
        );
        Ok(ForwardOutcome {
            sent,
            failed,
            skipped_files,
        })
    }

    /* ----------------------------------------------------- saved messages */

    /// Put a message into Saved Messages: a copy of its text, who wrote it, where
    /// and when, kept on this device. Nothing is sent. A deleted message cannot be
    /// saved; saving twice changes nothing.
    pub async fn save_message(&self, message_id: &str) -> anyhow::Result<()> {
        let id = Self::parse_msg(message_id)?;
        let me = self.employee_id().map(|e| e.to_string());
        let now = qtonz_store::now_ms();
        let conv = self
            .store
            .run_tx(move |c| {
                if !saved::save(c, &id, me.as_deref(), now)? {
                    return Ok(None);
                }
                saved::conversation_of(c, &id)
            })
            .await?
            .ok_or_else(|| anyhow!("this message is not on this device, or it was deleted"))?;
        self.changed(conv);
        Ok(())
    }

    /// Take a message out of Saved Messages. The message itself is not touched.
    pub async fn unsave_message(&self, message_id: &str) -> anyhow::Result<()> {
        let id = Self::parse_msg(message_id)?;
        let conv = self
            .store
            .run_tx(move |c| {
                let conv = saved::conversation_of(c, &id)?;
                saved::remove(c, &id)?;
                Ok(conv)
            })
            .await?;
        if let Some(conv) = conv {
            self.changed(conv);
        }
        Ok(())
    }

    /// Saved Messages, the most recently saved first.
    pub async fn saved_messages(&self) -> Vec<SavedRow> {
        self.store
            .run(|c| saved::list(c, SAVED_LISTED))
            .await
            .unwrap_or_default()
    }

    /* ----------------------------------------------------- mark as unread */

    /// Show a conversation as unread from this message on, on this device only.
    /// No event is written: nobody else learns of it, and what the other members
    /// see as read stays read. The mark ends when the conversation is read again
    /// ([`AppCore::mark_read`]).
    pub async fn mark_message_unread(&self, message_id: &str) -> anyhow::Result<()> {
        let id = Self::parse_msg(message_id)?;
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let conv = self
            .store
            .run_tx(move |c| {
                let Some(m) = messages::get(c, &id)? else {
                    return Ok(None);
                };
                if deletions::is_hidden(c, &id)? {
                    return Ok(None);
                }
                if conversations::is_notes(c, &m.conversation_id)? {
                    return Ok(Some(Err(NOTES_NEVER_UNREAD)));
                }
                conversations::set_marked_unread(c, &m.conversation_id, Some(m.lamport.max(1)))?;
                messages::recompute_unread(c, &m.conversation_id, me.as_str())?;
                Ok(Some(Ok(m.conversation_id)))
            })
            .await?
            .ok_or_else(|| anyhow!("this message is not on this device"))?
            .map_err(|why| anyhow!(why))?;
        self.changed(conv);
        Ok(())
    }

    /// Mark a whole conversation as unread on this device (`unread`), or take the
    /// mark away without telling anyone that it was read (`!unread`). Marking counts
    /// from the newest message somebody else wrote. Local only, as
    /// [`AppCore::mark_message_unread`].
    pub async fn mark_conversation_unread(
        &self,
        conversation_id: &str,
        unread: bool,
    ) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        let found = self
            .store
            .run_tx(move |c| {
                match groups::kind(c, &conv)? {
                    None => return Ok(Err("that conversation is not on this device")),
                    Some(k) if broadcasts::is_kind(&k) => {
                        return Ok(Err("a broadcast is marked on the Broadcast screen"))
                    }
                    Some(k) if k == conversations::KIND_NOTES && unread => {
                        return Ok(Err(NOTES_NEVER_UNREAD))
                    }
                    Some(_) => {}
                }
                let from = if unread {
                    Some(
                        conversations::last_from_others(c, &conv, me.as_str())?
                            .unwrap_or(conversations::lamport(c, &conv)?)
                            .max(1),
                    )
                } else {
                    None
                };
                conversations::set_marked_unread(c, &conv, from)?;
                messages::recompute_unread(c, &conv, me.as_str())?;
                Ok(Ok(()))
            })
            .await?;
        found.map_err(|why| anyhow!(why))?;
        self.changed(conv);
        Ok(())
    }

    /* -------------------------------------------------------- delete chat */

    /// Delete a chat from this computer: it leaves the list and the messages it
    /// holds now are hidden here. Nothing is sent and nothing is taken out of the
    /// event log, so every other device keeps the whole conversation and
    /// synchronization goes on. In a group or a channel this employee stays a
    /// member. When a new message arrives, the chat comes back showing only what is
    /// new. Saved Messages taken from the chat stay.
    pub async fn delete_chat(&self, conversation_id: &str) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self.employee_id().map(|e| e.to_string());
        let now = qtonz_store::now_ms();
        let hidden = self
            .store
            .run_tx(move |c| {
                if groups::kind(c, &conv)?.is_some_and(|k| broadcasts::is_kind(&k)) {
                    return Ok(Err("a broadcast is deleted on the Broadcast screen"));
                }
                if conversations::is_notes(c, &conv)? {
                    return Ok(Err(
                        "Notes to Self cannot be deleted as a chat; delete the notes you no longer want",
                    ));
                }
                let Some(hidden) = conversations::delete_chat(c, &conv, now)? else {
                    return Ok(Err("that conversation is not on this device"));
                };
                messages::refresh_last_message(c, &conv)?;
                if let Some(me) = &me {
                    messages::recompute_unread(c, &conv, me)?;
                }
                Ok(Ok(hidden))
            })
            .await?
            .map_err(|why| anyhow!(why))?;
        info!(messages = hidden, "chat deleted on this device");
        self.changed(conv);
        Ok(())
    }

    /// For how many minutes after sending a message may be edited, by the
    /// organization policy on this device; 0 for no limit. The interface offers
    /// "Edit Message" accordingly; the rule itself is enforced where the edit is
    /// authored ([`AppCore::edit_message`]).
    pub async fn message_edit_window_min(&self) -> u32 {
        self.current_policy().await.message_edit_window_min
    }
}
