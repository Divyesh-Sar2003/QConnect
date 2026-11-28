use crate::state::CoreState;
use qtonz_core::api::devices::DiscoveredDevice;
use qtonz_net::discovery::{BroadcastTestResult, DiscoveryStats, LoopbackTestResult};
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.
// Every command here answers only inside an administrator session (`docs/09` §2.1).

#[tauri::command]
pub async fn devices_list(state: State<'_, CoreState>) -> Result<Vec<DiscoveredDevice>, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.devices().await)
}

#[tauri::command]
pub async fn devices_forget(
    state: State<'_, CoreState>,
    device_id: String,
) -> Result<bool, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.forget_device(&device_id).await)
}

/// Send a probe round now; returns the number of packets sent.
#[tauri::command]
pub async fn discovery_refresh(state: State<'_, CoreState>) -> Result<usize, String> {
    state.0.require_settings_session().await?;
    state.0.discovery_refresh().await
}

#[tauri::command]
pub async fn discovery_stats(state: State<'_, CoreState>) -> Result<DiscoveryStats, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.discovery_stats())
}

#[tauri::command]
pub async fn diag_loopback(state: State<'_, CoreState>) -> Result<LoopbackTestResult, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.loopback_test().await)
}

#[tauri::command]
pub async fn diag_broadcast(state: State<'_, CoreState>) -> Result<BroadcastTestResult, String> {
    state.0.require_settings_session().await?;
    state.0.broadcast_test().await
}
