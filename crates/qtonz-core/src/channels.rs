//! Department channels: a standing conversation for one department whose members
//! follow the signed directory (`qtonz-sync::channel`).
//!
//! Creating a channel needs a permission that an administrator grants to chosen
//! employees and that is recorded in the signed directory (owner decision D4). Once a
//! channel exists, nobody manages its members: an employee the directory moves into
//! the department is in the channel, and one it moves out, or deactivates, is not.

use crate::api::messaging::CreateChannelRequest;
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail};
use qtonz_identity::documents::ChannelGrant;
use qtonz_store::repo::{channels, directory};
use qtonz_sync::channel::{MAX_CHANNEL_DESCRIPTION_CHARS, MAX_CHANNEL_NAME_CHARS};

impl AppCore {
    /// May this employee create department channels right now?
    pub async fn channel_can_create(&self) -> bool {
        let Some(me) = self.employee_id() else {
            return false;
        };
        let now = crate::now_ms();
        self.store
            .run(move |c| channels::may_create(c, me.as_str(), now))
            .await
            .unwrap_or(false)
    }

    /// Create a channel for a department. Returns its id.
    ///
    /// The creator does not have to be in the department. If they are not, the
    /// channel is created for the people who are, and the creator is not a member.
    pub async fn channel_create(&self, req: CreateChannelRequest) -> anyhow::Result<String> {
        if self.employee_id().is_none() {
            bail!("this device is not enrolled");
        }
        let name = req.name.trim().to_string();
        if name.is_empty() {
            bail!("the channel needs a name");
        }
        if name.chars().count() > MAX_CHANNEL_NAME_CHARS {
            bail!("the channel name is longer than {MAX_CHANNEL_NAME_CHARS} characters");
        }
        let description = req.description.trim().to_string();
        if description.chars().count() > MAX_CHANNEL_DESCRIPTION_CHARS {
            bail!("the description is longer than {MAX_CHANNEL_DESCRIPTION_CHARS} characters");
        }
        let department = req.department_id.trim().to_string();
        let d = department.clone();
        let known = self
            .store
            .run(move |c| {
                Ok(directory::list_departments(c)?
                    .iter()
                    .any(|x| x.department_id == d)
                    || directory::list_users(c)?
                        .iter()
                        .any(|u| u.department_id.as_deref() == Some(d.as_str())))
            })
            .await?;
        if !known {
            bail!("{department} is not a department of the organization directory");
        }
        if !self.channel_can_create().await {
            bail!("you do not have permission to create department channels; an administrator can grant it under Administration ▸ Employees");
        }
        let authored = self
            .sync_run(move |s| s.create_channel(&department, &name, &description))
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

    /// Administrator: grant or withdraw the permission to create department channels.
    ///
    /// Withdrawing marks the grant as revoked from now on; it is not deleted, and the
    /// channels that employee created while it was in force stay valid.
    pub async fn admin_set_channel_creator(
        &self,
        employee_id: &str,
        allowed: bool,
    ) -> anyhow::Result<()> {
        let org = self.load_org_key()?;
        let mut dir = self.current_directory().await;
        let rec = dir
            .employees
            .iter()
            .find(|e| e.employee_id == employee_id)
            .ok_or_else(|| anyhow!("unknown employee"))?;
        if allowed && rec.status != "active" {
            bail!("{employee_id} has been deactivated");
        }
        let now = crate::now_ms();
        let has = dir
            .channel_grants
            .iter()
            .any(|g| g.employee_id == employee_id && g.is_active());
        if allowed == has {
            return Ok(());
        }
        if allowed {
            dir.channel_grants.push(ChannelGrant {
                employee_id: employee_id.to_string(),
                granted_ms: now,
                revoked_ms: None,
            });
        } else {
            for g in dir
                .channel_grants
                .iter_mut()
                .filter(|g| g.employee_id == employee_id && g.is_active())
            {
                g.revoked_ms = Some(now);
            }
        }
        self.publish_directory(&org, dir).await?;
        self.audit_admin(
            if allowed {
                "channel_creator_granted"
            } else {
                "channel_creator_revoked"
            },
            Some(employee_id.into()),
            None,
        )
        .await;
        Ok(())
    }

    /// A new directory was applied: let the channels follow it. People who left a
    /// department stop receiving its channels at once; people who joined are told
    /// what this device holds, and answer with what they lack.
    pub(crate) async fn channels_follow_directory(&self) {
        let outcome = match self.sync_run(|s| s.directory_changed()).await {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!("channels could not follow the directory: {e}");
                return;
            }
        };
        for conv in &outcome.changed {
            self.bus.emit(CoreEvent::MessagesChanged {
                conversation_id: conv.to_string(),
                new_messages: outcome.new_messages as u32,
            });
        }
        if outcome.notifications > 0 {
            self.emit_notifications(outcome.notifications).await;
        }
        if outcome.members_added {
            for c in self.peers.connected().await {
                self.send_offer(c.device_id()).await;
            }
        }
    }
}
