//! Starting with the computer, and starting quietly.
//!
//! A messenger that is not running receives nothing: there is no server holding
//! messages for it. So by default the application starts when the user signs in and,
//! when started that way, stays in the tray without opening its window.

use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;
use tracing::{info, warn};

/// Passed by the sign-in launcher, never by a user starting the app themselves.
pub const MINIMIZED_ARG: &str = "--minimized";

/// True when this process was started by the operating system at sign-in.
pub fn launched_at_login() -> bool {
    std::env::args().any(|a| a == MINIMIZED_ARG)
}

/// Make the operating system's "start at sign-in" entry match the setting.
///
/// Development builds never register themselves: that would leave a build-folder
/// executable starting with the developer's computer.
pub fn apply_autostart(app: &AppHandle, enabled: bool) {
    if cfg!(debug_assertions) {
        return;
    }
    let launcher = app.autolaunch();
    let current = launcher.is_enabled().unwrap_or(false);
    if current == enabled {
        return;
    }
    let result = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
    match result {
        Ok(()) => info!(enabled, "start at sign-in updated"),
        Err(e) => warn!("could not change start at sign-in: {e}"),
    }
}

/// Show the main window unless this is a quiet start at sign-in.
pub fn show_window_unless_quiet(app: &AppHandle, start_minimized: bool) {
    if launched_at_login() && start_minimized {
        info!("started at sign-in: staying in the tray");
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}
