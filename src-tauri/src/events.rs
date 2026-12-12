//! Forward `CoreEvent`s to the WebView as a single `core://event` Tauri event whose
//! payload is the tagged enum (`{ type, data }`), and announce what arrives: a popup
//! (`toast.rs`) while the window is not in front, and a sound.

use qtonz_core::{AppCore, CoreEvent};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tracing::{debug, warn};

pub const CORE_EVENT: &str = "core://event";

/// The user counts as idle after this long without keyboard or mouse input.
const IDLE_AFTER: Duration = Duration::from_secs(5 * 60);
const IDLE_POLL: Duration = Duration::from_secs(20);

pub fn bridge(app: AppHandle, core: Arc<AppCore>) {
    let mut rx = core.bus().subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    // Without an administrator session the page gets no network
                    // details: some events are cut down, some are not sent.
                    let for_page = match ev.clone() {
                        CoreEvent::IdentityChanged(s) => {
                            CoreEvent::IdentityChanged(crate::state::identity_for_page(s))
                        }
                        other => other,
                    };
                    if let Some(out) = qtonz_core::lock::event_for_webview(
                        for_page,
                        crate::state::sees_network_details(&core),
                    ) {
                        if let Err(e) = app.emit(CORE_EVENT, &out) {
                            warn!("emit failed: {e}");
                        }
                    }
                    if let CoreEvent::MessagesChanged {
                        conversation_id,
                        new_messages,
                    } = &ev
                    {
                        if *new_messages > 0 {
                            // `None` covers: notifications off, Do Not Disturb, a
                            // muted conversation, this kind switched off, own message.
                            if let Some(n) = core.notification_for(conversation_id).await {
                                announce(&app, &n);
                            }
                        }
                    }
                    // A transfer finished or failed here, or a file of ours was
                    // declined: the core has already applied the preferences.
                    if let CoreEvent::FileNotice(n) = &ev {
                        announce(&app, n);
                    }
                    if let CoreEvent::NotificationsChanged { new, .. } = &ev {
                        if *new > 0 {
                            // `None` covers: switched off, Do Not Disturb, muted.
                            if let Some(n) = core.reaction_toast().await {
                                announce(&app, &n);
                            }
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!("UI event bridge lagged by {n} events");
                }
                Err(_) => break,
            }
        }
    });
}

/// The main window is visible and has keyboard focus.
fn window_in_front(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false))
        .unwrap_or(false)
}

/// Announce one piece of news, once.
///
/// The sound goes to the main window, which decides whether the reader is looking
/// at that very conversation. The popup is for when the window is not in front:
/// somebody who is looking at the application sees the message arrive in it.
fn announce(app: &AppHandle, n: &qtonz_core::api::messaging::NotificationContent) {
    if !app.state::<crate::toast::ToastState>().first_time(&n.key) {
        return;
    }
    if n.sound {
        crate::toast::sound(app, n);
    }
    if window_in_front(app) {
        return;
    }
    if crate::toast::show(app, n) {
        return;
    }
    // No popup window on this system: the operating system's notification.
    if let Err(e) = app
        .notification()
        .builder()
        .title(&n.title)
        .body(&n.body)
        .show()
    {
        debug!("notification not shown: {e}");
    }
}

/// Report system-wide inactivity to the core, which turns "online" into "away".
pub fn idle_watch(core: Arc<AppCore>) {
    tauri::async_runtime::spawn(async move {
        let mut warned = false;
        loop {
            tokio::time::sleep(IDLE_POLL).await;
            match tokio::task::spawn_blocking(user_idle::UserIdle::get_time).await {
                Ok(Ok(t)) => core.set_idle(t.duration() >= IDLE_AFTER).await,
                Ok(Err(e)) => {
                    if !warned {
                        warn!("idle detection is not available on this system: {e}");
                        warned = true;
                    }
                }
                Err(_) => break,
            }
        }
    });
}
