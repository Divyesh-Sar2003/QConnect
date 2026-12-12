//! Deleting messages: for me, for everyone, and what can honestly be said about how
//! far a deletion for everyone has got.
//!
//! * **For me** hides a message on this device. Nothing is sent; the message stays in
//!   the event log here and untouched on every other device.
//! * **For everyone** is the signed `MessageDeleted` event that has existed since
//!   Phase 7. Who may issue one is decided by the sync engine on every device: the
//!   author of the message, or in a group one of its administrators. There is no
//!   organization-wide moderation (owner decision D3).
//!
//! A deletion for everyone removes the text from each device as that device applies
//! the event, and with it the files the message carried, unless another live message
//! on that device names the same file. The issuing device knows which devices have
//! confirmed and says exactly that: a computer that is switched off has not confirmed,
//! and nothing here pretends otherwise. What a recipient copied out of the
//! application, or photographed, cannot be recalled by anything.

use crate::api::messaging::{DeletionStatus, DeletionTargetView};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::anyhow;
use qtonz_proto::EventId;
use qtonz_store::repo::{attachments, deletions, directory, messages};
use tracing::{debug, info};

impl AppCore {
    /// Delete a message for me: hide it on this device. Nothing is sent to anyone.
    pub async fn delete_message_for_me(&self, message_id: &str) -> anyhow::Result<()> {
        let id = EventId::parse(message_id).map_err(|_| anyhow!("invalid message id"))?;
        let me = self.employee_id().map(|e| e.to_string());
        let now = qtonz_store::now_ms();
        let conv = self
            .store
            .run_tx(move |c| {
                let Some(conv) = deletions::hide(c, &id, now)? else {
                    return Ok(None);
                };
                messages::refresh_last_message(c, &conv)?;
                if let Some(me) = &me {
                    messages::recompute_unread(c, &conv, me)?;
                }
                Ok(Some(conv))
            })
            .await?
            .ok_or_else(|| anyhow!("this message is not on this device"))?;
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
        Ok(())
    }

    /// How far a deletion for everyone has got, as known to this device. `None` if
    /// the message has not been deleted for everyone.
    ///
    /// Only the device that issued the deletion has a list of the devices it was
    /// sent to; elsewhere the list is empty and only the fact of the deletion is
    /// reported.
    pub async fn deletion_status(
        &self,
        message_id: &str,
    ) -> anyhow::Result<Option<DeletionStatus>> {
        let id = EventId::parse(message_id).map_err(|_| anyhow!("invalid message id"))?;
        let loaded = self
            .store
            .run(move |c| Ok((deletions::status(c, &id)?, directory::list_users(c)?)))
            .await?;
        let (Some(row), users) = loaded else {
            return Ok(None);
        };
        let name = |emp: &str| {
            users
                .iter()
                .find(|u| u.employee_id == emp)
                .map(|u| u.display_name.clone())
                .unwrap_or_else(|| emp.to_string())
        };
        let connected: Vec<_> = self
            .peers
            .connected()
            .await
            .iter()
            .map(|c| c.device_id())
            .collect();
        let targets: Vec<DeletionTargetView> = row
            .targets
            .iter()
            .map(|t| DeletionTargetView {
                device_id: t.device_id.to_hex(),
                employee_id: t.employee_id.clone(),
                display_name: name(&t.employee_id),
                device_name: t.device_name.clone().unwrap_or_default(),
                connected: connected.contains(&t.device_id),
                confirmed_ms: t.confirmed_ms,
            })
            .collect();
        Ok(Some(DeletionStatus {
            message_id: row.message_id.to_string(),
            conversation_id: row.conversation_id.to_string(),
            deleted_by: row.deleted_by.clone(),
            deleted_by_name: name(&row.deleted_by),
            kind: row.kind.clone(),
            deleted_ms: row.deleted_ms,
            issued_here: !targets.is_empty(),
            confirmed: targets.iter().filter(|t| t.confirmed_ms.is_some()).count() as u32,
            targets,
        }))
    }

    /// Remove from disk the files whose every message has been deleted for everyone.
    /// A file that another live message on this device still names is kept.
    /// Returns how many files were removed.
    pub(crate) async fn purge_deleted_files(&self) -> usize {
        let orphans = match self.store.run(attachments::orphaned_local).await {
            Ok(o) => o,
            Err(e) => {
                debug!("could not look for files of deleted messages: {e}");
                return 0;
            }
        };
        let mut removed = 0;
        for (id, path) in orphans {
            // Only ever inside this application's own attachment store.
            let path = std::path::PathBuf::from(path);
            if !path.starts_with(&self.paths.attachments_dir) {
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    // In use or not removable right now: tried again at the next
                    // deletion and at the next start.
                    debug!(file = %id.short(), "file of a deleted message not removed: {e}");
                    continue;
                }
            }
            // The user's copy in Received Files goes with it, as long as it is
            // still that file: one they have changed is theirs and is left alone.
            let copies = self
                .store
                .run(move |c| attachments::received_paths(c, &id))
                .await
                .unwrap_or_default();
            let _ = tokio::task::spawn_blocking(move || {
                for copy in copies {
                    let copy = std::path::PathBuf::from(copy);
                    if crate::received::is_unchanged_copy(&copy, &id) {
                        let _ = std::fs::remove_file(&copy);
                    }
                }
            })
            .await;
            let _ = self
                .store
                .run(move |c| attachments::forget_local(c, &id))
                .await;
        }
        if removed > 0 {
            info!(files = removed, "removed the files of deleted messages");
        }
        removed
    }
}
