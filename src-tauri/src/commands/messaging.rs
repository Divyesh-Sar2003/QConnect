use crate::state::CoreState;
use qtonz_core::api::messaging::{
    AttachmentRow, BackupInfo, BroadcastStatus, BroadcastView, ConversationView,
    CreateChannelRequest, CreateGroupRequest, DeletionStatus, ForwardOutcome, GroupInfo,
    GroupNotice, GroupPermissionsView, MessageRow, NotificationView, OwnPresence, ReceivedDirInfo,
    ReceivedFileView, SavedRow, SearchHit, SendBroadcastRequest, SyncStatus, TransferView,
};
use tauri::State;

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[tauri::command]
pub async fn conversations_list(
    state: State<'_, CoreState>,
) -> Result<Vec<ConversationView>, String> {
    Ok(state.0.conversations().await)
}

/// Open (or create) the direct conversation with an employee; returns its id.
#[tauri::command]
pub async fn conversations_open_dm(
    state: State<'_, CoreState>,
    employee_id: String,
) -> Result<String, String> {
    state.0.open_dm(&employee_id).await.map_err(err)
}

/// Open (or create) this employee's Notes to Self; returns the conversation id.
#[tauri::command]
pub async fn notes_open(state: State<'_, CoreState>) -> Result<String, String> {
    state.0.notes_open().await.map_err(err)
}

#[tauri::command]
pub async fn messages_list(
    state: State<'_, CoreState>,
    conversation_id: String,
    before_lamport: Option<u64>,
    limit: Option<u32>,
) -> Result<Vec<MessageRow>, String> {
    state
        .0
        .messages(&conversation_id, before_lamport, limit.unwrap_or(100))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn messages_send(
    state: State<'_, CoreState>,
    conversation_id: String,
    text: String,
    reply_to: Option<String>,
    mentions: Option<Vec<String>>,
) -> Result<String, String> {
    state
        .0
        .send_message_with(
            &conversation_id,
            &text,
            reply_to.as_deref(),
            &mentions.unwrap_or_default(),
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn messages_edit(
    state: State<'_, CoreState>,
    conversation_id: String,
    message_id: String,
    text: String,
) -> Result<(), String> {
    state
        .0
        .edit_message(&conversation_id, &message_id, &text)
        .await
        .map_err(err)
}

/// Every text a message has had, oldest first; empty if it was never edited.
#[tauri::command]
pub async fn messages_history(
    state: State<'_, CoreState>,
    message_id: String,
) -> Result<Vec<qtonz_core::api::messaging::MessageRevision>, String> {
    state.0.message_history(&message_id).await.map_err(err)
}

#[tauri::command]
pub async fn messages_delete(
    state: State<'_, CoreState>,
    conversation_id: String,
    message_id: String,
) -> Result<(), String> {
    state
        .0
        .delete_message(&conversation_id, &message_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn messages_react(
    state: State<'_, CoreState>,
    conversation_id: String,
    message_id: String,
    emoji: String,
    remove: bool,
) -> Result<(), String> {
    state
        .0
        .react(&conversation_id, &message_id, &emoji, remove)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn conversations_mark_read(
    state: State<'_, CoreState>,
    conversation_id: String,
) -> Result<(), String> {
    state.0.mark_read(&conversation_id).await.map_err(err)
}

/* ------------------------------------------------------------------- files */

/// Send a file from this computer in a conversation; resolves to the message id.
#[tauri::command]
pub async fn files_send(
    state: State<'_, CoreState>,
    conversation_id: String,
    path: String,
    caption: Option<String>,
) -> Result<String, String> {
    state
        .0
        .send_file(&conversation_id, &path, caption.as_deref().unwrap_or(""))
        .await
        .map_err(err)
}

/// Accept a file: start fetching it. Also continues a paused or interrupted
/// transfer and tries a failed one again. Progress arrives as `transfers_changed`.
#[tauri::command]
pub async fn files_download(
    state: State<'_, CoreState>,
    message_id: String,
    attachment_id: String,
) -> Result<(), String> {
    state
        .0
        .download_attachment(&message_id, &attachment_id)
        .await
        .map_err(err)
}

/// Decline a file on this computer; the sender is told. It can still be accepted.
#[tauri::command]
pub async fn files_decline(
    state: State<'_, CoreState>,
    message_id: String,
    attachment_id: String,
) -> Result<(), String> {
    state
        .0
        .decline_attachment(&message_id, &attachment_id)
        .await
        .map_err(err)
}

/// Pause a running transfer; what has arrived is kept for `files_download`.
#[tauri::command]
pub async fn files_pause(state: State<'_, CoreState>, attachment_id: String) -> Result<(), String> {
    state.0.pause_transfer(&attachment_id).map_err(err)
}

/// Cancel a transfer and discard what has arrived. `message_id` names the message
/// for a transfer that is not running (paused, interrupted, failed).
#[tauri::command]
pub async fn files_cancel(
    state: State<'_, CoreState>,
    attachment_id: String,
    message_id: Option<String>,
) -> Result<(), String> {
    state
        .0
        .cancel_transfer(&attachment_id, message_id.as_deref())
        .await
        .map_err(err)
}

/// Every file received on this computer, the most recently downloaded first.
#[tauri::command]
pub async fn files_received(state: State<'_, CoreState>) -> Result<Vec<ReceivedFileView>, String> {
    Ok(state.0.received_files().await)
}

/// Where received files are placed, and whether that is the user's own choice.
#[tauri::command]
pub async fn files_received_dir(state: State<'_, CoreState>) -> Result<ReceivedDirInfo, String> {
    Ok(state.0.received_dir().await)
}

/// Open the folder of received files in the file manager.
#[tauri::command]
pub async fn files_open_received_folder(state: State<'_, CoreState>) -> Result<(), String> {
    state.0.open_received_folder().await.map_err(err)
}

/// "Download again": put the copy back into Received Files, from this computer's
/// own store or, when the file is no longer here, from someone who has it.
#[tauri::command]
pub async fn files_restore_received(
    state: State<'_, CoreState>,
    message_id: String,
    attachment_id: String,
) -> Result<(), String> {
    state
        .0
        .restore_received(&message_id, &attachment_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn files_transfers(state: State<'_, CoreState>) -> Result<Vec<TransferView>, String> {
    Ok(state.0.transfers())
}

/// Open with the default application: the user's copy in Received Files when there
/// is one, otherwise the application's own. Refused for programs and scripts.
#[tauri::command]
pub async fn files_open(
    state: State<'_, CoreState>,
    message_id: String,
    attachment_id: String,
) -> Result<(), String> {
    state
        .0
        .open_attachment(&message_id, &attachment_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn files_reveal(
    state: State<'_, CoreState>,
    message_id: String,
    attachment_id: String,
) -> Result<(), String> {
    state
        .0
        .reveal_attachment(&message_id, &attachment_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn files_list(
    state: State<'_, CoreState>,
    conversation_id: String,
) -> Result<Vec<AttachmentRow>, String> {
    state
        .0
        .conversation_files(&conversation_id)
        .await
        .map_err(err)
}

/* ------------------------------------------------------------------ groups */

/// Create a group; resolves to its conversation id.
#[tauri::command]
pub async fn groups_create(
    state: State<'_, CoreState>,
    req: CreateGroupRequest,
) -> Result<String, String> {
    state.0.create_group(req).await.map_err(err)
}

#[tauri::command]
pub async fn groups_info(
    state: State<'_, CoreState>,
    conversation_id: String,
) -> Result<GroupInfo, String> {
    state.0.group_info(&conversation_id).await.map_err(err)
}

/// Set the picture of a group or channel from an image file (`path`), or remove it
/// (`path` absent). Group administrators; for a channel its creator or a
/// holder of the permission to create channels.
#[tauri::command]
pub async fn groups_set_picture(
    state: State<'_, CoreState>,
    conversation_id: String,
    path: Option<String>,
) -> Result<(), String> {
    state
        .0
        .group_set_picture(&conversation_id, path)
        .await
        .map_err(err)
}

/// Change name, description and/or permissions (group administrators; for a
/// channel its creator or a holder of the permission to create channels).
#[tauri::command]
pub async fn groups_update(
    state: State<'_, CoreState>,
    conversation_id: String,
    name: Option<String>,
    description: Option<String>,
    permissions: Option<GroupPermissionsView>,
) -> Result<(), String> {
    state
        .0
        .group_update(&conversation_id, name, description, permissions)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn groups_add_member(
    state: State<'_, CoreState>,
    conversation_id: String,
    employee_id: String,
) -> Result<(), String> {
    state
        .0
        .group_add_member(&conversation_id, &employee_id)
        .await
        .map_err(err)
}

/// Remove a member, or leave when `employee_id` is this employee.
#[tauri::command]
pub async fn groups_remove_member(
    state: State<'_, CoreState>,
    conversation_id: String,
    employee_id: String,
) -> Result<(), String> {
    state
        .0
        .group_remove_member(&conversation_id, &employee_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn groups_set_admin(
    state: State<'_, CoreState>,
    conversation_id: String,
    employee_id: String,
    admin: bool,
) -> Result<(), String> {
    state
        .0
        .group_set_admin(&conversation_id, &employee_id, admin)
        .await
        .map_err(err)
}

/// Accepted changes to the group, for display between the messages.
#[tauri::command]
pub async fn groups_notices(
    state: State<'_, CoreState>,
    conversation_id: String,
) -> Result<Vec<GroupNotice>, String> {
    state.0.group_notices(&conversation_id).await.map_err(err)
}

/* ------------------------------------------- message and chat actions (H4) */

/// Forward a message into the given conversations. Resolves to where it went,
/// where it was refused and which files were left out.
#[tauri::command]
pub async fn messages_forward(
    state: State<'_, CoreState>,
    message_id: String,
    targets: Vec<String>,
) -> Result<ForwardOutcome, String> {
    state
        .0
        .forward_message(&message_id, &targets)
        .await
        .map_err(err)
}

/// Show the conversation as unread from this message on (this device only).
#[tauri::command]
pub async fn messages_mark_unread(
    state: State<'_, CoreState>,
    message_id: String,
) -> Result<(), String> {
    state.0.mark_message_unread(&message_id).await.map_err(err)
}

/// Mark a whole conversation as unread, or take the mark away (this device only).
#[tauri::command]
pub async fn conversations_mark_unread(
    state: State<'_, CoreState>,
    conversation_id: String,
    unread: bool,
) -> Result<(), String> {
    state
        .0
        .mark_conversation_unread(&conversation_id, unread)
        .await
        .map_err(err)
}

/// Delete a chat from this computer only; everybody else keeps it.
#[tauri::command]
pub async fn conversations_delete(
    state: State<'_, CoreState>,
    conversation_id: String,
) -> Result<(), String> {
    state.0.delete_chat(&conversation_id).await.map_err(err)
}

/// Put a message into Saved Messages (this device only).
#[tauri::command]
pub async fn saved_add(state: State<'_, CoreState>, message_id: String) -> Result<(), String> {
    state.0.save_message(&message_id).await.map_err(err)
}

#[tauri::command]
pub async fn saved_remove(state: State<'_, CoreState>, message_id: String) -> Result<(), String> {
    state.0.unsave_message(&message_id).await.map_err(err)
}

/// Saved Messages, the most recently saved first.
#[tauri::command]
pub async fn saved_list(state: State<'_, CoreState>) -> Result<Vec<SavedRow>, String> {
    Ok(state.0.saved_messages().await)
}

/// Minutes a message stays editable by the organization policy; 0: no limit.
#[tauri::command]
pub async fn messages_edit_window(state: State<'_, CoreState>) -> Result<u32, String> {
    Ok(state.0.message_edit_window_min().await)
}

#[tauri::command]
pub async fn messages_search(
    state: State<'_, CoreState>,
    query: String,
    conversation_id: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<SearchHit>, String> {
    state
        .0
        .search_messages(&query, conversation_id.as_deref(), limit.unwrap_or(50))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn conversations_set_muted(
    state: State<'_, CoreState>,
    conversation_id: String,
    muted: bool,
) -> Result<(), String> {
    state
        .0
        .set_conversation_muted(&conversation_id, muted)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn conversations_set_pinned(
    state: State<'_, CoreState>,
    conversation_id: String,
    pinned: bool,
) -> Result<(), String> {
    state
        .0
        .set_conversation_pinned(&conversation_id, pinned)
        .await
        .map_err(err)
}

/// Typing indicator: sent to connected members only, never stored.
#[tauri::command]
pub async fn typing_set(
    state: State<'_, CoreState>,
    conversation_id: String,
    typing: bool,
) -> Result<(), String> {
    state
        .0
        .set_typing(&conversation_id, typing)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn presence_get(state: State<'_, CoreState>) -> Result<OwnPresence, String> {
    Ok(state.0.own_presence())
}

/// `online` | `away` | `busy` | `dnd`
#[tauri::command]
pub async fn presence_set(
    state: State<'_, CoreState>,
    presence: String,
) -> Result<OwnPresence, String> {
    state.0.set_presence(&presence).await.map_err(err)
}

#[tauri::command]
pub async fn sync_status(state: State<'_, CoreState>) -> Result<SyncStatus, String> {
    Ok(state.0.sync_status().await)
}

#[tauri::command]
pub async fn backup_list(state: State<'_, CoreState>) -> Result<Vec<BackupInfo>, String> {
    Ok(state.0.backups())
}

#[tauri::command]
pub async fn backup_now(state: State<'_, CoreState>) -> Result<BackupInfo, String> {
    state.0.backup_now().await.map_err(err)
}

#[tauri::command]
pub async fn backup_restore(state: State<'_, CoreState>, path: String) -> Result<(), String> {
    state.0.backup_restore(&path).await.map_err(err)
}

/// Broadcasts sent and received by this employee, newest first.
#[tauri::command]
pub async fn broadcasts_list(state: State<'_, CoreState>) -> Result<Vec<BroadcastView>, String> {
    Ok(state.0.broadcasts().await)
}

/// Send a broadcast to everyone, to departments or to chosen people; returns its id.
#[tauri::command]
pub async fn broadcasts_send(
    state: State<'_, CoreState>,
    req: SendBroadcastRequest,
) -> Result<String, String> {
    state.0.broadcast_send(req).await.map_err(err)
}

/// One broadcast with its recipients and what this device knows about each.
#[tauri::command]
pub async fn broadcasts_status(
    state: State<'_, CoreState>,
    conversation_id: String,
) -> Result<BroadcastStatus, String> {
    state
        .0
        .broadcast_status(&conversation_id)
        .await
        .map_err(err)
}

/// Remove one broadcast from this computer's list. Nothing is sent.
#[tauri::command]
pub async fn broadcasts_remove(
    state: State<'_, CoreState>,
    conversation_id: String,
) -> Result<(), String> {
    state
        .0
        .broadcast_remove(&conversation_id)
        .await
        .map_err(err)
}

/// Remove every broadcast from this computer's list; returns how many.
#[tauri::command]
pub async fn broadcasts_clear(state: State<'_, CoreState>) -> Result<u32, String> {
    state.0.broadcasts_clear().await.map_err(err)
}

/// Create a department channel; returns its id. Needs the channel permission.
#[tauri::command]
pub async fn channels_create(
    state: State<'_, CoreState>,
    req: CreateChannelRequest,
) -> Result<String, String> {
    state.0.channel_create(req).await.map_err(err)
}

/// May this employee create department channels?
#[tauri::command]
pub async fn channels_can_create(state: State<'_, CoreState>) -> Result<bool, String> {
    Ok(state.0.channel_can_create().await)
}

/// Notifications on this device (who reacted to your messages), newest first.
#[tauri::command]
pub async fn notifications_list(
    state: State<'_, CoreState>,
) -> Result<Vec<NotificationView>, String> {
    Ok(state.0.notifications().await)
}

/// Unread notifications, as the bell shows them.
#[tauri::command]
pub async fn notifications_unread(state: State<'_, CoreState>) -> Result<u32, String> {
    Ok(state.0.notifications_unread().await)
}

/// Mark one notification as read, or all of them when no id is given.
#[tauri::command]
pub async fn notifications_mark_read(
    state: State<'_, CoreState>,
    id: Option<i64>,
) -> Result<(), String> {
    state.0.notifications_mark_read(id).await.map_err(err)
}

/// Delete a message for me: hide it on this device only. Nothing is sent.
#[tauri::command]
pub async fn messages_delete_for_me(
    state: State<'_, CoreState>,
    message_id: String,
) -> Result<(), String> {
    state
        .0
        .delete_message_for_me(&message_id)
        .await
        .map_err(err)
}

/// How far a deletion for everyone has got, as known to this device.
#[tauri::command]
pub async fn messages_deletion_status(
    state: State<'_, CoreState>,
    message_id: String,
) -> Result<Option<DeletionStatus>, String> {
    state.0.deletion_status(&message_id).await.map_err(err)
}
