use crate::state::CoreState;
use qtonz_core::AppConfig;
use qtonz_net::config::ConfigIssue;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.

#[tauri::command]
pub async fn config_get(state: State<'_, CoreState>) -> Result<AppConfig, String> {
    Ok(state.0.config().await)
}

/// Validate, persist and apply. On validation failure returns the list of issues
/// (as the `Err` side) so the UI can highlight fields.
#[tauri::command]
pub async fn config_update(
    state: State<'_, CoreState>,
    config: AppConfig,
) -> Result<AppConfig, Vec<ConfigIssue>> {
    state.0.update_config(config).await
}

#[tauri::command]
pub fn config_validate(config: AppConfig) -> Vec<ConfigIssue> {
    config.validate()
}
