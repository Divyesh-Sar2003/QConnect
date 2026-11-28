use crate::state::CoreState;
use qtonz_core::api::network::NetworkStatus;
use qtonz_core::platform::FirewallGuidance;
use qtonz_net::NetInterface;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.
// Commands that begin with `require_settings_session` answer only inside an
// administrator session (`docs/09` §2.1).

#[tauri::command]
pub async fn network_list_interfaces(
    state: State<'_, CoreState>,
) -> Result<Vec<NetInterface>, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.interfaces().await)
}

#[tauri::command]
pub async fn network_refresh_interfaces(
    state: State<'_, CoreState>,
) -> Result<Vec<NetInterface>, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.refresh_interfaces().await)
}

/// For everyone: connected or not and the counts of the status bar. Addresses,
/// interface names and ports only inside an administrator session.
#[tauri::command]
pub async fn network_status(state: State<'_, CoreState>) -> Result<NetworkStatus, String> {
    let status = state.0.network_status().await;
    Ok(if state.0.settings_open() {
        status
    } else {
        qtonz_core::lock::redact_status(status)
    })
}

#[tauri::command]
pub async fn platform_firewall_guidance(
    state: State<'_, CoreState>,
) -> Result<FirewallGuidance, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.firewall_guidance().await)
}
