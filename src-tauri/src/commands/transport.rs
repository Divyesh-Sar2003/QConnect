use crate::state::CoreState;
use qtonz_core::api::transport::{PeerTestResult, PortSelfTest};
use qtonz_net::ManualPeer;
use qtonz_store::repo::peers::ConnectionLogEntry;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.
// Every command here answers only inside an administrator session (`docs/09` §2.1).

/// Network Settings ▸ Manual peers ▸ Test Connection.
#[tauri::command]
pub async fn peers_test(
    state: State<'_, CoreState>,
    peer: ManualPeer,
) -> Result<PeerTestResult, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.test_peer(peer).await)
}

#[tauri::command]
pub async fn diag_ports(state: State<'_, CoreState>) -> Result<PortSelfTest, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.port_self_test().await)
}

#[tauri::command]
pub async fn connections_recent(
    state: State<'_, CoreState>,
    limit: Option<u32>,
) -> Result<Vec<ConnectionLogEntry>, String> {
    state.0.require_settings_session().await?;
    Ok(state.0.recent_connections(limit.unwrap_or(200)).await)
}
