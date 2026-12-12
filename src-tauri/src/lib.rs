//! Tauri 2 desktop shell: window, tray, single instance, IPC commands and the
//! `core://event` bridge from `AppCore`'s event bus to the WebView.
//!
//! One crate, two applications. Built as it is, it is QTONZ CONNECT, the employee
//! application: messaging and the user's own profile. Built with `--features admin`
//! (and `tauri.admin.conf.json`) it is QTONZ CONNECT Admin, which has all of that plus
//! administration, network configuration and diagnostics.

mod commands;
mod events;
mod startup;
mod state;
mod toast;
mod tray;

use qtonz_core::{AppCore, AppPaths};
use state::CoreState;
use tauri::Manager;
use tracing::{error, info};

/// The commands the WebView may call.
///
/// The first list is in both applications. What is passed in is added to it: the
/// Admin application passes the administration, network configuration and
/// diagnostics commands, the employee application passes nothing. Those commands
/// are not compiled into the employee application at all (`feature = "admin"` on
/// each of them), so there is nothing in it to unlock.
macro_rules! command_list {
    ($($admin:tt)*) => {
        tauri::generate_handler![
            commands::session::app_info,
            commands::session::installation_info,
            commands::session::device_identity,
            commands::session::startup_status,
            commands::session::startup_quit,
            tray::app_badge,
            toast::toast_ready,
            toast::toast_layout,
            toast::notification_open,
            commands::update::update_check,
            commands::update::update_install,
            commands::network::network_status,
            commands::settings::config_get,
            commands::settings::config_update,
            commands::settings::config_validate,
            commands::settings::settings_lock_status,
            commands::identity::identity_status,
            commands::identity::signup_start,
            commands::identity::signup_cancel,
            commands::identity::signup_profile,
            commands::identity::identity_change_display_name,
            commands::identity::directory_view,
            commands::identity::employees_active,
            commands::identity::peers_connected,
            commands::messaging::conversations_list,
            commands::messaging::conversations_open_dm,
            commands::messaging::conversations_mark_read,
            commands::messaging::messages_list,
            commands::messaging::messages_send,
            commands::messaging::messages_edit,
            commands::messaging::messages_history,
            commands::messaging::messages_delete,
            commands::messaging::messages_react,
            commands::messaging::sync_status,
            commands::messaging::backup_list,
            commands::messaging::backup_now,
            commands::messaging::backup_restore,
            commands::messaging::messages_forward,
            commands::messaging::messages_mark_unread,
            commands::messaging::messages_edit_window,
            commands::messaging::conversations_mark_unread,
            commands::messaging::conversations_delete,
            commands::messaging::saved_add,
            commands::messaging::saved_remove,
            commands::messaging::saved_list,
            commands::messaging::notes_open,
            commands::messaging::messages_search,
            commands::messaging::conversations_set_muted,
            commands::messaging::conversations_set_pinned,
            commands::messaging::typing_set,
            commands::messaging::presence_get,
            commands::messaging::presence_set,
            commands::messaging::groups_create,
            commands::messaging::groups_info,
            commands::messaging::groups_update,
            commands::messaging::groups_set_picture,
            commands::messaging::groups_add_member,
            commands::messaging::groups_remove_member,
            commands::messaging::groups_set_admin,
            commands::messaging::groups_notices,
            commands::messaging::files_send,
            commands::messaging::files_download,
            commands::messaging::files_cancel,
            commands::messaging::files_decline,
            commands::messaging::files_pause,
            commands::messaging::files_received,
            commands::messaging::files_received_dir,
            commands::messaging::files_open_received_folder,
            commands::messaging::files_restore_received,
            commands::messaging::files_transfers,
            commands::messaging::files_open,
            commands::messaging::files_reveal,
            commands::messaging::files_list,
            commands::messaging::broadcasts_list,
            commands::messaging::broadcasts_send,
            commands::messaging::channels_create,
            commands::messaging::channels_can_create,
            commands::messaging::notifications_list,
            commands::messaging::notifications_unread,
            commands::messaging::notifications_mark_read,
            commands::messaging::messages_delete_for_me,
            commands::messaging::messages_deletion_status,
            commands::messaging::broadcasts_status,
            commands::messaging::broadcasts_remove,
            commands::messaging::broadcasts_clear,
            $($admin)*
        ]
    };
}

/// Every command of the Admin application.
#[cfg(feature = "admin")]
fn handler() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
    command_list![
        commands::network::network_list_interfaces,
        commands::network::network_refresh_interfaces,
        commands::network::platform_firewall_guidance,
        commands::settings::settings_unlock,
        commands::settings::settings_lock_now,
        commands::settings::settings_lock_touch,
        commands::settings::admin_set_settings_password,
        commands::devices::devices_list,
        commands::devices::devices_forget,
        commands::devices::discovery_refresh,
        commands::devices::discovery_stats,
        commands::devices::diag_loopback,
        commands::devices::diag_broadcast,
        commands::transport::peers_test,
        commands::transport::diag_ports,
        commands::transport::connections_recent,
        commands::identity::identity_reset,
        commands::identity::enroll_start,
        commands::identity::enroll_cancel,
        commands::identity::admin_set_auto_register,
        commands::identity::org_create,
        commands::identity::org_export_key,
        commands::identity::org_import_key,
        commands::identity::admin_pending,
        commands::identity::admin_approve,
        commands::identity::admin_reject,
        commands::identity::admin_revoke_device,
        commands::identity::admin_block_device,
        commands::identity::admin_set_employee_status,
        commands::identity::admin_upsert_employee,
        commands::identity::admin_upsert_department,
        commands::identity::admin_create_preauth,
        commands::identity::admin_set_accept_enrollment,
        commands::identity::admin_publish_policy,
        commands::identity::policy_current,
        commands::identity::admin_remove_department,
        commands::identity::admin_set_channel_creator,
        commands::identity::admin_take_registration_authority,
        commands::identity::admin_name_changes,
        commands::identity::admin_pull_audit,
        commands::identity::diagnostics_export,
        commands::identity::propagation_view,
        commands::identity::audit_recent,
        commands::identity::peers_disconnect,
    ]
}

/// Every command of the employee application.
#[cfg(not(feature = "admin"))]
fn handler() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
    command_list![]
}

pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    // Signed updates from an internal server: only in builds made for it.
    #[cfg(feature = "updater")]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    builder
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![startup::MINIMIZED_ARG]),
        ))
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // A second launch just focuses the running instance.
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // QTONZ_DATA_DIR runs the app on another data directory (testing, demos).
            let paths = match std::env::var_os("QTONZ_DATA_DIR") {
                Some(dir) if !dir.is_empty() => {
                    AppPaths::from_data_dir(std::path::PathBuf::from(dir))
                }
                _ => AppPaths::default_dirs()?,
            };
            paths.ensure()?;
            // Log level is read from config after it loads; start at info and let
            // RUST_LOG override.
            qtonz_core::logging::init(&paths.logs_dir, "info", cfg!(debug_assertions));
            info!(
                version = qtonz_core::APP_VERSION,
                application = if cfg!(feature = "admin") {
                    "admin"
                } else {
                    "employee"
                },
                "QTONZ CONNECT starting"
            );

            // The window comes first and the core starts behind it, so that the
            // user sees what is happening instead of nothing at all. Whether this is
            // a quiet start at sign-in is read from the settings file directly: the
            // core that normally answers that does not exist yet.
            let state = std::sync::Arc::new(startup::StartupState::default());
            app.manage(state.clone());
            app.manage(toast::ToastState::default());
            tray::setup(app.handle())?;
            // The other of the two applications may be running on the same data.
            match startup::lock_data_dir(&paths.data_dir) {
                Ok(lock) => {
                    app.manage(lock);
                }
                Err(message) => {
                    error!("not starting: {message}");
                    state.set_error(message);
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                    return Ok(());
                }
            }
            let start_minimized = qtonz_core::AppConfig::load_or_create(&paths.config_path)
                .map(|c| c.ui.start_minimized)
                .unwrap_or(true);
            startup::show_window_unless_quiet(app.handle(), start_minimized);

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let (h, st) = (handle.clone(), state.clone());
                let progress: qtonz_core::startup::Progress =
                    std::sync::Arc::new(move |r| startup::report(&h, &st, r));
                let opts = qtonz_core::startup::StartupOptions::desktop(progress);
                match AppCore::start_with(paths, opts).await {
                    Ok(core) => {
                        use qtonz_core::startup::StepState;
                        startup::report(
                            &handle,
                            &state,
                            startup::dashboard(StepState::Running, ""),
                        );
                        toast::create(&handle);
                        events::bridge(handle.clone(), core.clone());
                        events::idle_watch(core.clone());
                        let ui = core.config().await.ui;
                        handle.manage(CoreState(core));
                        startup::apply_autostart(&handle, ui.launch_at_login);
                        state.set_ready();
                        startup::report(
                            &handle,
                            &state,
                            startup::dashboard(StepState::Done, "Ready"),
                        );
                    }
                    Err(e) => {
                        error!("AppCore failed to start: {e:#}");
                        state.set_error(format!("{e:#}"));
                        let _ =
                            tauri::Emitter::emit(&handle, startup::STARTUP_EVENT, state.snapshot());
                        // Even on a quiet start: the user has to see that it did not start.
                        if let Some(w) = handle.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close → hide to tray; the peer stack keeps running (doc 01 §7).
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(handler())
        .build(tauri::generate_context!())
        .expect("error while building QTONZ CONNECT")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app.try_state::<CoreState>() {
                    tauri::async_runtime::block_on(state.0.shutdown());
                }
            }
        });
}
