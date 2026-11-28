use qtonz_core::AppCore;
use std::sync::Arc;

/// Managed Tauri state wrapping the core.
pub struct CoreState(pub Arc<AppCore>);

/// The WebView may see network details (addresses, ports, device names, the network
/// configuration) right now.
///
/// In the Admin application: inside an administrator session, or where no session
/// is required. In the employee application: never. It has no screen that shows
/// them and no way to open a session, so its page is always given the cut-down
/// answers, also on a computer that is not enrolled yet.
pub fn sees_network_details(core: &AppCore) -> bool {
    cfg!(feature = "admin") && core.settings_open()
}

/// The identity status as this application's page may have it.
///
/// While a request to be registered is on its way, the core reports what it is
/// doing with the address it is talking to and the error it got. That is for the
/// administrator. The employee application's page is told which of two things is
/// the case, and nothing about the network; the reason of a refusal is passed on,
/// because the person has to read it.
pub fn identity_for_page(
    mut status: qtonz_core::api::identity::IdentityStatus,
) -> qtonz_core::api::identity::IdentityStatus {
    if cfg!(feature = "admin") {
        return status;
    }
    if status.state == "pending" {
        status.pending_message = Some(
            if status.pending_sas.is_some() {
                "The administrator's computer has your request."
            } else {
                "Looking for the administrator's computer on the network."
            }
            .to_string(),
        );
    }
    if let Some(sas) = status.pending_sas.as_mut() {
        sas.admin_addr = String::new();
    }
    status
}
