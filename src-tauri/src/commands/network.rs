use crate::state::CoreState;
use qtonz_core::api::network::NetworkStatus;
use qtonz_core::platform::FirewallGuidance;
use qtonz_net::NetInterface;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.

#[tauri::command]
pub async fn network_list_interfaces(
    state: State<'_, CoreState>,
) -> Result<Vec<NetInterface>, String> {
    Ok(state.0.interfaces().await)
}

#[tauri::command]
pub async fn network_refresh_interfaces(
    state: State<'_, CoreState>,
) -> Result<Vec<NetInterface>, String> {
    Ok(state.0.refresh_interfaces().await)
}

#[tauri::command]
pub async fn network_status(state: State<'_, CoreState>) -> Result<NetworkStatus, String> {
    Ok(state.0.network_status().await)
}

#[tauri::command]
pub async fn platform_firewall_guidance(
    state: State<'_, CoreState>,
) -> Result<FirewallGuidance, String> {
    Ok(state.0.firewall_guidance().await)
}
