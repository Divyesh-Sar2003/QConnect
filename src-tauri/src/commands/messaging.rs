use crate::state::CoreState;
use qtonz_core::api::messaging::{
    AttachmentRow, BackupInfo, ConversationView, CreateGroupRequest, GroupInfo, GroupNotice,
    GroupPermissionsView, MessageRow, OwnPresence, SearchHit, SyncStatus, TransferView,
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

/// Start (or resume) fetching an attachment. Progress arrives as `transfers_changed`.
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

#[tauri::command]
pub async fn files_cancel(
    state: State<'_, CoreState>,
    attachment_id: String,
) -> Result<(), String> {
    state.0.cancel_transfer(&attachment_id).map_err(err)
}

#[tauri::command]
pub async fn files_transfers(state: State<'_, CoreState>) -> Result<Vec<TransferView>, String> {
    Ok(state.0.transfers())
}

/// Open with the default application. Refused for programs and scripts.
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

/// Change name, description and/or permissions (administrators only).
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

/// Star a message on this device only.
#[tauri::command]
pub async fn messages_star(
    state: State<'_, CoreState>,
    message_id: String,
    starred: bool,
) -> Result<(), String> {
    state
        .0
        .star_message(&message_id, starred)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn messages_starred(state: State<'_, CoreState>) -> Result<Vec<MessageRow>, String> {
    Ok(state.0.starred_messages().await)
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
