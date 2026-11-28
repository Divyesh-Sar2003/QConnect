#![cfg_attr(not(feature = "admin"), allow(unused_imports))]
use crate::state::CoreState;
use qtonz_core::lock::{self, SettingsLockStatus};
use qtonz_core::AppConfig;
use qtonz_net::config::ConfigIssue;
use tauri::State;

// Tauri requires async commands that borrow `State` to return a `Result`.

/// The whole configuration inside an administrator session; otherwise the personal
/// preferences only, with the network part withheld.
#[tauri::command]
pub async fn config_get(state: State<'_, CoreState>) -> Result<AppConfig, String> {
    let cfg = state.0.config().await;
    Ok(if crate::state::sees_network_details(&state.0) {
        cfg
    } else {
        lock::redact_config(cfg)
    })
}

/// Validate, persist and apply. On validation failure returns the list of issues
/// (as the `Err` side) so the UI can highlight fields.
///
/// Without an administrator session only the personal preferences are taken from
/// `config`; an attempt to change anything else is refused.
#[tauri::command]
pub async fn config_update(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    config: AppConfig,
) -> Result<AppConfig, Vec<ConfigIssue>> {
    // The employee application saves personal preferences only, always.
    let open = cfg!(feature = "admin") && state.0.require_settings_session().await.is_ok();
    let config = if open {
        config
    } else {
        let stored = state.0.config().await;
        lock::merge_unprivileged(&stored, &config).ok_or_else(|| {
            vec![ConfigIssue {
                field: "settings_lock".into(),
                message: lock::LOCKED_MESSAGE.into(),
            }]
        })?
    };
    let saved = state.0.update_config(config).await?;
    // "Start when I sign in" lives in the operating system, not only in our file.
    crate::startup::apply_autostart(&app, saved.ui.launch_at_login);
    Ok(if open {
        saved
    } else {
        lock::redact_config(saved)
    })
}

#[tauri::command]
pub fn config_validate(config: AppConfig) -> Vec<ConfigIssue> {
    config.validate()
}

/* ------------------------------------------------------------ settings lock */

#[tauri::command]
pub async fn settings_lock_status(
    state: State<'_, CoreState>,
) -> Result<SettingsLockStatus, String> {
    Ok(state.0.settings_lock_status().await)
}

/// Enter the administrator password. The password goes no further than the check.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn settings_unlock(
    state: State<'_, CoreState>,
    password: String,
) -> Result<SettingsLockStatus, String> {
    let password = zeroize::Zeroizing::new(password);
    state.0.settings_unlock(&password).await
}

#[cfg(feature = "admin")]
#[tauri::command]
pub async fn settings_lock_now(state: State<'_, CoreState>) -> Result<SettingsLockStatus, String> {
    Ok(state.0.settings_lock_now().await)
}

/// Activity on a guarded screen: renews an open session, never opens one.
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn settings_lock_touch(
    state: State<'_, CoreState>,
) -> Result<SettingsLockStatus, String> {
    Ok(state.0.settings_lock_touch().await)
}

/// Set or replace the administrator password (devices holding the organization key).
#[cfg(feature = "admin")]
#[tauri::command]
pub async fn admin_set_settings_password(
    state: State<'_, CoreState>,
    password: String,
) -> Result<u64, String> {
    let password = zeroize::Zeroizing::new(password);
    state
        .0
        .admin_set_settings_password(&password)
        .await
        .map_err(|e| format!("{e:#}"))
}
