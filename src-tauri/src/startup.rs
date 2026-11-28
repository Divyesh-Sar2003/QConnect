//! Starting with the computer, and starting quietly.
//!
//! A messenger that is not running receives nothing: there is no server holding
//! messages for it. So by default the application starts when the user signs in and,
//! when started that way, stays in the tray without opening its window.

use qtonz_core::startup::{StartupReport, StartupStep, StepState};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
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

/* ------------------------------------------------------- one user of the data */

/// Held for as long as the process runs: this process is the one using the data
/// directory.
pub struct DataDirLock(#[allow(dead_code)] std::fs::File);

/// Take the data directory for this process.
///
/// The employee application and the Admin application are two programs with one
/// data directory (the device has one identity and one history). A second start of
/// the same program is caught by the single-instance plugin; the two different
/// programs do not know each other, so without this both would open the same
/// database and present the same device to the network.
pub fn lock_data_dir(data_dir: &std::path::Path) -> Result<DataDirLock, String> {
    let path = data_dir.join("app.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("could not open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(DataDirLock(file)),
        Err(std::fs::TryLockError::WouldBlock) => Err(
            "Another QTONZ CONNECT application is already running on this computer with the same data. \
             The employee application and the Admin application cannot run at the same time: close the other one, \
             then start this one again."
                .to_string(),
        ),
        Err(std::fs::TryLockError::Error(e)) => {
            // A file system without locks (some network shares): run as before
            // rather than refuse to start.
            warn!("the data directory could not be locked ({e}); continuing without the lock");
            Ok(DataDirLock(file))
        }
    }
}

/* --------------------------------------------------------- startup screen */

/// Sent to the WebView whenever the picture of the startup changes.
pub const STARTUP_EVENT: &str = "startup://progress";

/// What has happened so far while starting. It exists before the core does, so the
/// startup screen can ask for it from its first moment.
#[derive(Default)]
pub struct StartupState {
    reports: Mutex<Vec<StartupReport>>,
    ready: AtomicBool,
    error: Mutex<Option<String>>,
}

/// The startup as the screen shows it: one entry per step in the order they are
/// carried out, each with the latest that is known about it.
#[derive(Clone, Debug, Serialize)]
pub struct StartupSnapshot {
    pub steps: Vec<StartupStepView>,
    /// The core is running and the main screen can be shown.
    pub ready: bool,
    /// Set when the application could not start.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StartupStepView {
    pub step: StartupStep,
    pub label: String,
    /// `None`: not begun yet.
    pub state: Option<StepState>,
    pub detail: String,
}

impl StartupState {
    pub fn record(&self, report: StartupReport) {
        self.reports.lock().unwrap().push(report);
    }
    pub fn set_ready(&self) {
        self.ready.store(true, Ordering::SeqCst);
    }
    pub fn set_error(&self, message: String) {
        *self.error.lock().unwrap() = Some(message);
    }
    pub fn snapshot(&self) -> StartupSnapshot {
        let reports = self.reports.lock().unwrap();
        StartupSnapshot {
            steps: StartupStep::ALL
                .iter()
                .map(|step| {
                    let last = reports.iter().rev().find(|r| r.step == *step);
                    StartupStepView {
                        step: *step,
                        label: step.label().to_string(),
                        state: last.map(|r| r.state),
                        detail: last.map(|r| r.detail.clone()).unwrap_or_default(),
                    }
                })
                .collect(),
            ready: self.ready.load(Ordering::SeqCst),
            error: self.error.lock().unwrap().clone(),
        }
    }
}

/// Record a step and tell the startup screen.
pub fn report(app: &AppHandle, state: &StartupState, report: StartupReport) {
    state.record(report);
    let _ = app.emit(STARTUP_EVENT, state.snapshot());
}

/// A report for the one step the shell carries out itself.
pub fn dashboard(state: StepState, detail: &str) -> StartupReport {
    StartupReport {
        step: StartupStep::Dashboard,
        label: StartupStep::Dashboard.label().to_string(),
        state,
        detail: detail.to_string(),
    }
}
