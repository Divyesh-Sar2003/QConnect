//! Application updates from an internal server (optional).
//!
//! Only present in builds made with `--features updater` and a configuration that
//! names the server and the public key updates must be signed with. An update whose
//! signature does not verify against that key is not installed. Other builds report
//! that updating is not available and are updated by installing a newer installer.

use serde::Serialize;
use tauri::AppHandle;

#[derive(Serialize)]
pub struct UpdateInfo {
    /// This build can update itself.
    pub supported: bool,
    pub current: String,
    /// The newer version on the server, if there is one.
    pub available: Option<String>,
    pub notes: Option<String>,
}

#[cfg(feature = "updater")]
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<UpdateInfo, String> {
    use tauri_plugin_updater::UpdaterExt;
    let current = app.package_info().version.to_string();
    let update = app
        .updater()
        .map_err(|e| format!("updates are not configured: {e}"))?
        .check()
        .await
        .map_err(|e| format!("the update server could not be reached: {e}"))?;
    Ok(UpdateInfo {
        supported: true,
        current,
        available: update.as_ref().map(|u| u.version.clone()),
        notes: update.and_then(|u| u.body),
    })
}

#[cfg(not(feature = "updater"))]
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<UpdateInfo, String> {
    Ok(UpdateInfo {
        supported: false,
        current: app.package_info().version.to_string(),
        available: None,
        notes: None,
    })
}

/// Download the update, verify its signature, install it and restart.
#[cfg(feature = "updater")]
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "this is already the newest version".to_string())?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| format!("the update could not be installed: {e}"))?;
    app.restart();
}

#[cfg(not(feature = "updater"))]
#[tauri::command]
pub async fn update_install(_app: AppHandle) -> Result<(), String> {
    Err("this build does not update itself; install the newer version with its installer".into())
}
