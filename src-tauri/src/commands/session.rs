use crate::state::CoreState;
use qtonz_core::api::session::AppInfo;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.
#[tauri::command]
pub async fn app_info(state: State<'_, CoreState>) -> Result<AppInfo, String> {
    Ok(state.0.app_info().await)
}
