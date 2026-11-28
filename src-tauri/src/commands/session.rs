use crate::state::CoreState;
use qtonz_core::api::session::AppInfo;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.
/// Profile: installation details (read-only).
#[tauri::command]
pub async fn installation_info(
    state: tauri::State<'_, crate::state::CoreState>,
) -> Result<qtonz_core::install::InstallationInfo, String> {
    Ok(state.0.installation_info().await)
}

/// Profile: device identity (read-only).
#[tauri::command]
pub async fn device_identity(
    state: tauri::State<'_, crate::state::CoreState>,
) -> Result<qtonz_core::install::DeviceIdentityInfo, String> {
    Ok(state.0.device_identity().await)
}

#[tauri::command]
pub async fn app_info(state: State<'_, CoreState>) -> Result<AppInfo, String> {
    Ok(state.0.app_info().await)
}

/// Progress of the start. Answered from the first moment: it does not need the core,
/// which is what is being started.
#[tauri::command]
pub fn startup_status(
    state: State<'_, std::sync::Arc<crate::startup::StartupState>>,
) -> crate::startup::StartupSnapshot {
    state.snapshot()
}

/// Close the application from the startup screen, when it could not start.
#[tauri::command]
pub fn startup_quit(app: tauri::AppHandle) {
    app.exit(1);
}
