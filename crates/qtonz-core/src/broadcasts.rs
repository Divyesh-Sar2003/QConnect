//! Broadcasts: one message to many people, each of whom receives it as what it is.
//!
//! A broadcast is a conversation of its own (`qtonz-sync::broadcast`): one signed
//! event names the recipients and carries the text. It travels like every other
//! event: over the authenticated TLS connection, queued per device until that device
//! confirms it stored it, and passed on by recipients that already have it. Nothing
//! of it is ever sent by UDP.
//!
//! Three audiences (modules E3 and E4): everyone, one or more departments, or people
//! chosen one by one. Any enrolled employee may use any of them (owner decision D1);
//! there are no department administrators. Whatever the audience, the sending device
//! resolves it to a list of employees once, when sending, and that list is what the
//! signed event carries: a department broadcast goes to the people who are in the
//! department at that moment, not to whoever joins it later.

use crate::api::messaging::{
    BroadcastRecipientView, BroadcastStatus, BroadcastView, SendBroadcastRequest,
};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use anyhow::{anyhow, bail};
use qtonz_proto::events::BroadcastAudience;
use qtonz_proto::{ConversationId, EmployeeId, EventId};
use qtonz_store::repo::attachments::AttachmentRow;
use qtonz_store::repo::broadcasts::{self, BroadcastRow};
use qtonz_store::repo::directory::{self, DepartmentRow, UserRow};
use qtonz_store::repo::messages;
use qtonz_sync::apply::MAX_ATTACHMENTS;
use qtonz_sync::broadcast::{
    MAX_BROADCAST_CHARS, MAX_BROADCAST_DEPARTMENTS, MAX_BROADCAST_RECIPIENTS,
};
use std::sync::Arc;
use tracing::{info, warn};

/// How many broadcasts the history shows.
const HISTORY_LIMIT: u32 = 500;
/// How often the core looks for broadcasts that are due for automatic clearing.
/// The first look is at start.
const AUTO_CLEAR_EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The text of a broadcast. It may be empty only when files go with it.
fn check_text(text: &str, has_files: bool) -> anyhow::Result<String> {
    let t = text.trim();
    if t.is_empty() && !has_files {
        bail!("the broadcast is empty");
    }
    if t.chars().count() > MAX_BROADCAST_CHARS {
        bail!("the broadcast is longer than {MAX_BROADCAST_CHARS} characters");
    }
    Ok(t.to_string())
}

/// Which broadcasts to take out of this computer's list.
enum Pick {
    One(ConversationId),
    /// Every one in the list.
    All,
    /// The ones due for automatic clearing at this time.
    Due(i64),
}

fn name_of(users: &[UserRow], employee: &str) -> String {
    users
        .iter()
        .find(|u| u.employee_id == employee)
        .map(|u| u.display_name.clone())
        .unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string())
}

fn to_view(
    row: BroadcastRow,
    me: Option<&str>,
    users: &[UserRow],
    departments: &[DepartmentRow],
    reactions: Vec<messages::ReactionRow>,
    attachments: Vec<AttachmentRow>,
    deletion: (u32, u32),
) -> BroadcastView {
    BroadcastView {
        source: crate::source::of_kind(&row.kind).to_string(),
        sender_name: name_of(users, &row.sender_employee),
        mine: me == Some(row.sender_employee.as_str()),
        department_names: row
            .departments
            .iter()
            .map(|d| {
                departments
                    .iter()
                    .find(|x| &x.department_id == d)
                    .map(|x| x.name.clone())
                    .unwrap_or_else(|| d.clone())
            })
            .collect(),
        reactions,
        attachments,
        deletion_targets: deletion.0,
        deletion_confirmed: deletion.1,
        row,
    }
}

impl AppCore {
    /// Send a broadcast to every active employee of the directory. Returns its id.
    pub async fn broadcast_everyone(&self, text: &str) -> anyhow::Result<String> {
        self.broadcast_send(SendBroadcastRequest {
            audience: broadcasts::AUDIENCE_EVERYONE.into(),
            text: text.into(),
            ..Default::default()
        })
        .await
    }

    /// Send a broadcast. Returns its id.
    ///
    /// The recipients are worked out here, from this device's directory as it is now,
    /// and never include the sender:
    /// * `everyone`: every active employee;
    /// * `departments`: the active employees of the named departments;
    /// * `selected`: the named employees, each of whom must be active.
    ///
    /// Someone who joins the organization or a department afterwards is not added.
    pub async fn broadcast_send(&self, req: SendBroadcastRequest) -> anyhow::Result<String> {
        let me = self
            .employee_id()
            .ok_or_else(|| anyhow!("this device is not enrolled"))?;
        if req.files.len() > MAX_ATTACHMENTS {
            bail!("a broadcast can carry at most {MAX_ATTACHMENTS} files");
        }
        let text = check_text(&req.text, !req.files.is_empty())?;
        let (users, known_departments) = self
            .store
            .run(|c| Ok((directory::list_users(c)?, directory::list_departments(c)?)))
            .await?;
        let version = users
            .iter()
            .map(|u| u.directory_version)
            .max()
            .unwrap_or(0)
            .max(0) as u64;
        let active = |u: &&UserRow| u.status == "active" && u.employee_id != me.as_str();
        let mut departments: Vec<String> = Vec::new();
        let (audience, chosen): (BroadcastAudience, Vec<&UserRow>) = match req.audience.as_str() {
            broadcasts::AUDIENCE_EVERYONE => (
                BroadcastAudience::Everyone,
                users.iter().filter(active).collect(),
            ),
            broadcasts::AUDIENCE_DEPARTMENTS => {
                for d in &req.departments {
                    let d = d.trim();
                    if d.is_empty() || departments.iter().any(|x| x == d) {
                        continue;
                    }
                    // A department exists if the directory lists it or someone is in it.
                    let exists = known_departments.iter().any(|x| x.department_id == d)
                        || users.iter().any(|u| u.department_id.as_deref() == Some(d));
                    if !exists {
                        bail!("{d} is not a department of the organization directory");
                    }
                    departments.push(d.to_string());
                }
                if departments.is_empty() {
                    bail!("choose at least one department");
                }
                if departments.len() > MAX_BROADCAST_DEPARTMENTS {
                    bail!(
                        "a broadcast can address at most {MAX_BROADCAST_DEPARTMENTS} departments"
                    );
                }
                let list: Vec<&UserRow> = users
                    .iter()
                    .filter(active)
                    .filter(|u| {
                        u.department_id
                            .as_deref()
                            .is_some_and(|d| departments.iter().any(|x| x == d))
                    })
                    .collect();
                if list.is_empty() {
                    bail!("nobody else is in the chosen departments");
                }
                (BroadcastAudience::Departments, list)
            }
            broadcasts::AUDIENCE_SELECTED => {
                let mut list: Vec<&UserRow> = Vec::new();
                for r in &req.recipients {
                    let r = r.trim();
                    if r.is_empty() || r == me.as_str() {
                        continue;
                    }
                    let Some(u) = users.iter().find(|u| u.employee_id == r) else {
                        bail!("{r} is not in the organization directory");
                    };
                    if u.status != "active" {
                        bail!("{r} has been deactivated");
                    }
                    if !list.iter().any(|x| x.employee_id == u.employee_id) {
                        list.push(u);
                    }
                }
                if list.is_empty() {
                    bail!("choose at least one other person");
                }
                (BroadcastAudience::Selected, list)
            }
            other => bail!("unknown audience {other:?}"),
        };
        let recipients: Vec<EmployeeId> = chosen
            .iter()
            .map(|u| EmployeeId::new(u.employee_id.as_str()))
            .collect();
        if recipients.is_empty() {
            bail!("there is nobody else in the organization directory yet");
        }
        if recipients.len() > MAX_BROADCAST_RECIPIENTS {
            bail!("a broadcast can address at most {MAX_BROADCAST_RECIPIENTS} people");
        }
        // The audience is settled; now the files. Each is copied into this device's
        // attachment store, from where recipients fetch it. Programs and scripts are
        // not broadcast: one message would put them in front of many people at once.
        let mut files: Vec<crate::files::ImportedFile> = Vec::new();
        for path in &req.files {
            // Looked at where it lies first, so that a refused file is not copied.
            let src = std::path::PathBuf::from(path);
            let name = src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let probe = src.clone();
            let sniffed =
                tokio::task::spawn_blocking(move || qtonz_files::safe::sniff_mime(&probe))
                    .await
                    .ok()
                    .flatten();
            if qtonz_files::safe::is_executable_name(&name)
                || sniffed
                    .as_deref()
                    .is_some_and(qtonz_files::safe::is_executable_content)
            {
                bail!("{name} is a program or script; those cannot be sent in a broadcast");
            }
            let f = self.import_attachment(path).await?;
            if f.is_program() {
                bail!(
                    "{} is a program or script; those cannot be sent in a broadcast",
                    f.meta.name
                );
            }
            // The same content twice is one file.
            if !files.iter().any(|x| x.meta.id == f.meta.id) {
                files.push(f);
            }
        }
        let metas: Vec<_> = files.iter().map(|f| f.meta.clone()).collect();
        let authored = self
            .sync_run(move |s| {
                s.create_broadcast(audience, &departments, &recipients, &text, metas, version)
            })
            .await?;
        // The sender has the files from the start.
        self.mark_sent_files_local(authored.event.id, files).await?;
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

    /// Broadcasts sent and received by this employee, newest first. With automatic
    /// clearing switched on, the ones that are due leave the list first.
    pub async fn broadcasts(&self) -> Vec<BroadcastView> {
        self.broadcasts_auto_clear_at(qtonz_store::now_ms(), false)
            .await;
        let me = self.employee_id().map(|e| e.to_string());
        let loaded = self
            .store
            .run(|c| {
                let rows = broadcasts::list(c, HISTORY_LIMIT)?;
                let mut out = Vec::with_capacity(rows.len());
                for r in rows {
                    let (reactions, files, deletion) =
                        messages::get(c, &EventId(r.conversation_id.0))?
                            .map(|m| {
                                (
                                    m.reactions,
                                    m.attachments,
                                    (m.deletion_targets, m.deletion_confirmed),
                                )
                            })
                            .unwrap_or_default();
                    out.push((r, reactions, files, deletion));
                }
                Ok((
                    out,
                    directory::list_users(c)?,
                    directory::list_departments(c)?,
                ))
            })
            .await;
        let Ok((rows, users, departments)) = loaded else {
            return vec![];
        };
        rows.into_iter()
            .map(|(row, reactions, files, deletion)| {
                to_view(
                    row,
                    me.as_deref(),
                    &users,
                    &departments,
                    reactions,
                    files,
                    deletion,
                )
            })
            .collect()
    }

    /// One broadcast with its recipients and what this device knows about each.
    ///
    /// "Delivered" means this device has seen proof that one of the recipient's
    /// devices stores the broadcast (its acknowledgement, its sync frontier or its
    /// read marker). A recipient without it may still have received the broadcast
    /// through someone else; this device has simply not heard so yet.
    pub async fn broadcast_status(&self, conversation_id: &str) -> anyhow::Result<BroadcastStatus> {
        let conv = Self::parse_conv(conversation_id)?;
        let me = self.employee_id().map(|e| e.to_string());
        let (row, (reactions, files, deletion), recipients, users, departments) = self
            .store
            .run(move |c| {
                let Some(row) = broadcasts::get(c, &conv)? else {
                    return Ok(None);
                };
                Ok(Some((
                    row,
                    messages::get(c, &EventId(conv.0))?
                        .map(|m| {
                            (
                                m.reactions,
                                m.attachments,
                                (m.deletion_targets, m.deletion_confirmed),
                            )
                        })
                        .unwrap_or_default(),
                    broadcasts::recipients(c, &conv)?,
                    directory::list_users(c)?,
                    directory::list_departments(c)?,
                )))
            })
            .await?
            .ok_or_else(|| anyhow!("no such broadcast on this device"))?;
        let connected: Vec<String> = self
            .peers
            .connected()
            .await
            .iter()
            .map(|c| c.info.employee_id.to_string())
            .collect();
        let mut list: Vec<BroadcastRecipientView> = recipients
            .into_iter()
            .map(|r| {
                let user = users.iter().find(|u| u.employee_id == r.employee_id);
                BroadcastRecipientView {
                    display_name: user
                        .map(|u| u.display_name.clone())
                        .unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string()),
                    department: user.and_then(|u| u.department_id.clone()).map(|d| {
                        departments
                            .iter()
                            .find(|x| x.department_id == d)
                            .map(|x| x.name.clone())
                            .unwrap_or(d)
                    }),
                    connected: connected.contains(&r.employee_id),
                    delivered_ms: r.delivered_ms,
                    read_ms: r.read_ms,
                    employee_id: r.employee_id,
                }
            })
            .collect();
        list.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });
        Ok(BroadcastStatus {
            broadcast: to_view(
                row,
                me.as_deref(),
                &users,
                &departments,
                reactions,
                files,
                deletion,
            ),
            recipients: list,
        })
    }

    /* ---------------------------------------- removing from this computer */

    /// Take broadcasts out of this computer's list (`docs/11` §10). `pick` names
    /// them, inside the same transaction that removes them. Nothing is sent and no
    /// event is removed: everybody else keeps their copy, synchronization goes on,
    /// and receiving the broadcast again does not bring it back. Files received
    /// through it stay in Received Files. Returns the ones removed.
    async fn remove_broadcasts(
        &self,
        pick: Pick,
        tell: bool,
    ) -> anyhow::Result<Vec<ConversationId>> {
        let me = self.employee_id().map(|e| e.to_string());
        let now = qtonz_store::now_ms();
        let removed = self
            .store
            .run_tx(move |c| {
                let mut removed = Vec::new();
                let chosen = match pick {
                    Pick::One(conv) => vec![conv],
                    Pick::All => broadcasts::listed(c)?,
                    Pick::Due(now_ms) => broadcasts::auto_clear_due(
                        true,
                        now_ms,
                        &broadcasts::clear_candidates(c, me.as_deref())?,
                    ),
                };
                for conv in chosen {
                    if !broadcasts::remove(c, &conv, now)? {
                        continue;
                    }
                    // It no longer counts as unread, here and in the task bar.
                    messages::refresh_last_message(c, &conv)?;
                    if let Some(me) = &me {
                        messages::recompute_unread(c, &conv, me)?;
                    }
                    removed.push(conv);
                }
                Ok(removed)
            })
            .await?;
        // One event is enough: the interface reloads the whole list of broadcasts
        // whichever conversation is named.
        if tell {
            if let Some(first) = removed.first() {
                self.bus.emit(CoreEvent::MessagesChanged {
                    conversation_id: first.to_string(),
                    new_messages: 0,
                });
            }
        }
        Ok(removed)
    }

    /// Remove one broadcast, sent or received, from this computer.
    pub async fn broadcast_remove(&self, conversation_id: &str) -> anyhow::Result<()> {
        let conv = Self::parse_conv(conversation_id)?;
        let removed = self.remove_broadcasts(Pick::One(conv), true).await?;
        if removed.is_empty() {
            bail!("no such broadcast in this computer's list");
        }
        info!("broadcast removed from this device");
        Ok(())
    }

    /// Remove every broadcast, sent and received, read or not, from this computer.
    /// Returns how many were removed.
    pub async fn broadcasts_clear(&self) -> anyhow::Result<u32> {
        let removed = self.remove_broadcasts(Pick::All, true).await?;
        info!(
            broadcasts = removed.len(),
            "broadcasts cleared on this device"
        );
        Ok(removed.len() as u32)
    }

    /// Automatic clearing as of now; see [`Self::broadcasts_auto_clear_at`].
    pub async fn broadcasts_auto_clear(&self) -> u32 {
        self.broadcasts_auto_clear_at(qtonz_store::now_ms(), true)
            .await
    }

    /// With `ui.broadcast_auto_clear` switched on: remove from this computer every
    /// broadcast that has been here for more than twelve hours at `now_ms` and is
    /// not unread (`broadcasts::auto_clear_due`). Switched off: nothing. Returns how
    /// many were removed. `tell` says whether the interface is told (not while it
    /// is itself loading the list).
    pub async fn broadcasts_auto_clear_at(&self, now_ms: i64, tell: bool) -> u32 {
        if !self.config.read().await.ui.broadcast_auto_clear {
            return 0;
        }
        let removed = self.remove_broadcasts(Pick::Due(now_ms), tell).await;
        match removed {
            Ok(r) => {
                if !r.is_empty() {
                    info!(
                        broadcasts = r.len(),
                        "broadcasts older than twelve hours cleared on this device"
                    );
                }
                r.len() as u32
            }
            Err(e) => {
                warn!("automatic clearing of broadcasts failed: {e}");
                0
            }
        }
    }

    /// Look for broadcasts due for automatic clearing at start and every ten
    /// minutes from then on, so that it also happens while the window is closed.
    pub(crate) fn spawn_broadcast_auto_clear(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(AUTO_CLEAR_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                let Some(core) = weak.upgrade() else { break };
                core.broadcasts_auto_clear().await;
            }
        });
    }
}
