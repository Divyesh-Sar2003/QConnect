#![cfg_attr(not(feature = "admin"), allow(unused_imports))]
use crate::state::CoreState;
use qtonz_core::api::identity::{
    ConnectedPeer, CreateOrgRequest, CreateOrgResult, DirectoryView, IdentityStatus,
    ImportOrgKeyRequest, JoinRequest, PendingEnrollment, PreAuthResult, PropagationView,
};
use qtonz_identity::authorization::{AuthorizationRequest, AuthorizationSummary};
use qtonz_identity::documents::{DepartmentRecord, EmployeeRecord, PolicyBundle};
use qtonz_store::repo::audit::AuditRow;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[tauri::command]
pub async fn identity_status(state: State<'_, CoreState>) -> Result<IdentityStatus, String> {
    Ok(crate::state::identity_for_page(
        state.0.identity_status().await,
    ))
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn identity_reset(state: State<'_, CoreState>) -> Result<(), String> {
    state.0.identity_reset().await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn org_create(
    state: State<'_, CoreState>,
    req: CreateOrgRequest,
) -> Result<CreateOrgResult, String> {
    state.0.org_create(req).await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn org_export_key(
    state: State<'_, CoreState>,
    passphrase: String,
    path: Option<String>,
) -> Result<String, String> {
    state.0.org_export_key(&passphrase, path).await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn org_import_key(
    state: State<'_, CoreState>,
    req: ImportOrgKeyRequest,
) -> Result<(), String> {
    state.0.org_import_key(req).await.map_err(err)
}

/// The sign-up screen: name and designation, nothing else (`docs/10` §3).
#[tauri::command]
pub async fn signup_start(
    state: State<'_, CoreState>,
    req: qtonz_core::signup::SignupRequest,
) -> Result<(), String> {
    state.0.signup_start(req).await.map_err(err)
}

#[tauri::command]
pub async fn signup_cancel(state: State<'_, CoreState>) -> Result<(), String> {
    state.0.signup_cancel().await;
    Ok(())
}

/// The name and designation that are waiting to be registered, if any.
#[tauri::command]
pub async fn signup_profile(
    state: State<'_, CoreState>,
) -> Result<Option<qtonz_core::signup::SignupRequest>, String> {
    Ok(state.0.signup_profile().await)
}

/// Register new employees without an administrator confirming each one.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_set_auto_register(state: State<'_, CoreState>, on: bool) -> Result<(), String> {
    state.0.admin_set_auto_register(on).await.map_err(err)
}

// The join form with a pairing code: the Admin application (a further
// administrator device joins that way). Employees sign up.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn enroll_start(state: State<'_, CoreState>, req: JoinRequest) -> Result<(), String> {
    state.0.enroll_start(req).await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn enroll_cancel(state: State<'_, CoreState>) -> Result<(), String> {
    state.0.enroll_cancel().await;
    Ok(())
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_pending(state: State<'_, CoreState>) -> Result<Vec<PendingEnrollment>, String> {
    Ok(state.0.pending_enrollments().await)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_approve(
    state: State<'_, CoreState>,
    request_id: String,
    req: AuthorizationRequest,
) -> Result<AuthorizationSummary, String> {
    state.0.admin_approve(&request_id, req).await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_reject(
    state: State<'_, CoreState>,
    request_id: String,
    reason: String,
) -> Result<(), String> {
    state
        .0
        .admin_reject(&request_id, &reason)
        .await
        .map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_revoke_device(
    state: State<'_, CoreState>,
    device_id: String,
    reason: String,
) -> Result<(), String> {
    state
        .0
        .admin_revoke_device(&device_id, &reason)
        .await
        .map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_block_device(
    state: State<'_, CoreState>,
    device_id: String,
    blocked: bool,
) -> Result<(), String> {
    state
        .0
        .admin_block_device(&device_id, blocked)
        .await
        .map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_set_employee_status(
    state: State<'_, CoreState>,
    employee_id: String,
    active: bool,
) -> Result<(), String> {
    state
        .0
        .admin_set_employee_status(&employee_id, active)
        .await
        .map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_upsert_employee(
    state: State<'_, CoreState>,
    rec: EmployeeRecord,
) -> Result<(), String> {
    state.0.admin_upsert_employee(rec).await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_upsert_department(
    state: State<'_, CoreState>,
    rec: DepartmentRecord,
) -> Result<(), String> {
    state.0.admin_upsert_department(rec).await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_create_preauth(
    state: State<'_, CoreState>,
    rec: EmployeeRecord,
    valid_days: u32,
) -> Result<PreAuthResult, String> {
    state
        .0
        .admin_create_preauth(rec, valid_days)
        .await
        .map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_set_accept_enrollment(
    state: State<'_, CoreState>,
    accept: bool,
) -> Result<(), String> {
    state
        .0
        .admin_set_accept_enrollment(accept)
        .await
        .map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_publish_policy(
    state: State<'_, CoreState>,
    bundle: PolicyBundle,
) -> Result<u64, String> {
    state.0.admin_publish_policy(bundle).await.map_err(err)
}

/// Grant or withdraw the permission to create department channels.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_set_channel_creator(
    state: State<'_, CoreState>,
    employee_id: String,
    allowed: bool,
) -> Result<(), String> {
    state
        .0
        .admin_set_channel_creator(&employee_id, allowed)
        .await
        .map_err(err)
}

/// Change this employee's own display name (module F7). Nothing else about the
/// employee can be changed from here: the command takes a name and nothing more.
#[tauri::command]
pub async fn identity_change_display_name(
    state: State<'_, CoreState>,
    name: String,
) -> Result<(), String> {
    state.0.change_display_name(&name).await.map_err(err)
}

/// Administration: the display-name changes this device has received.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_name_changes(
    state: State<'_, CoreState>,
    limit: Option<u32>,
) -> Result<Vec<qtonz_core::names::NameChangeView>, String> {
    if !state.0.has_org_key() {
        state.0.require_settings_session().await?;
    }
    Ok(state.0.name_change_history(limit.unwrap_or(200)).await)
}

/// Make this administrator device the one that allocates employee IDs.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_take_registration_authority(state: State<'_, CoreState>) -> Result<(), String> {
    state
        .0
        .admin_take_registration_authority()
        .await
        .map_err(err)
}

/// Remove a department that no employee belongs to.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_remove_department(
    state: State<'_, CoreState>,
    department_id: String,
) -> Result<(), String> {
    state
        .0
        .admin_remove_department(&department_id)
        .await
        .map_err(err)
}

/// Read the security log of a connected device (administrators only; the other
/// device checks the role and records the read).
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_pull_audit(
    state: State<'_, CoreState>,
    device_id: String,
    limit: Option<u32>,
) -> Result<Vec<AuditRow>, String> {
    state
        .0
        .admin_pull_audit(&device_id, 0, limit.unwrap_or(200))
        .await
        .map_err(err)
}

/// Write the diagnostics report to the exports folder; resolves to its path.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn diagnostics_export(state: State<'_, CoreState>) -> Result<String, String> {
    state.0.require_settings_session().await?;
    state.0.diagnostics_export().await.map_err(err)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn policy_current(state: State<'_, CoreState>) -> Result<PolicyBundle, String> {
    // The hash of the settings password stays in the core; the page learns whether
    // one is set from the lock status.
    let mut policy = state.0.current_policy().await;
    policy.settings_password_hash = None;
    Ok(policy)
}

/// Every active employee with live presence, last seen and devices.
#[tauri::command]
pub async fn employees_active(
    state: State<'_, CoreState>,
) -> Result<Vec<qtonz_core::api::identity::EmployeeStatus>, String> {
    let list = state.0.employees_active().await;
    // Device names, platforms and fingerprints only inside an administrator session.
    Ok(if crate::state::sees_network_details(&state.0) {
        list
    } else {
        qtonz_core::lock::redact_employees(list)
    })
}

#[tauri::command]
pub async fn directory_view(state: State<'_, CoreState>) -> Result<DirectoryView, String> {
    Ok(state.0.directory_view().await)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn propagation_view(state: State<'_, CoreState>) -> Result<PropagationView, String> {
    Ok(state.0.propagation_view().await)
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn audit_recent(
    state: State<'_, CoreState>,
    category: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<AuditRow>, String> {
    // The security log names addresses: administrator devices, or inside a session.
    if !state.0.has_org_key() {
        state.0.require_settings_session().await?;
    }
    Ok(state.0.audit_recent(category, limit.unwrap_or(200)).await)
}

#[tauri::command]
pub async fn peers_connected(state: State<'_, CoreState>) -> Result<Vec<ConnectedPeer>, String> {
    let peers = state.0.connected_peers().await;
    // Who is connected is needed for presence; from where only inside a session.
    Ok(if crate::state::sees_network_details(&state.0) {
        peers
    } else {
        qtonz_core::lock::redact_peers(peers)
    })
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn peers_disconnect(
    state: State<'_, CoreState>,
    device_id: String,
) -> Result<bool, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.disconnect_peer(&device_id).await)
}
