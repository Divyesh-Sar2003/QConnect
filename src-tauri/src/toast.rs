//! The notification popup (`docs/11` §2).
//!
//! A small window of the application's own at the bottom-right corner of the screen,
//! above the task bar. The operating system's own notifications cannot be animated,
//! and on the desktop a click on them does not come back to the application, so a
//! click could not open the conversation. This window can do both, the same way on
//! Windows, macOS and Linux.
//!
//! The window never takes the keyboard: it is created so that it cannot be focused,
//! and somebody typing in another program keeps typing there. It is as large as the
//! cards in it and hidden when there are none. If it cannot be created, the shell
//! falls back to the operating system's notification (`events.rs`).

use qtonz_core::api::messaging::NotificationContent;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder,
};
use tracing::{debug, warn};

pub const LABEL: &str = "toast";
/// To the popup window: one more card.
pub const SHOW_EVENT: &str = "toast://show";
/// To the main window: open this conversation at this message.
pub const OPEN_EVENT: &str = "notify://open";
/// To the main window: play the sound of this category.
pub const SOUND_EVENT: &str = "notify://sound";

/// Width of the popup in logical pixels; its height follows its content.
const WIDTH: f64 = 372.0;
/// Distance from the edges of the work area, in logical pixels.
const MARGIN: f64 = 14.0;
/// Tallest the popup may be (three cards), in logical pixels.
const MAX_HEIGHT: f64 = 420.0;
/// How many notifications are remembered, so that none is shown twice.
const REMEMBERED: usize = 256;

#[derive(Default)]
pub struct ToastState {
    /// The popup's page is loaded and listening.
    ready: AtomicBool,
    /// Cards that arrived before the page was listening.
    waiting: Mutex<Vec<NotificationContent>>,
    /// Keys of what has been announced already.
    seen: Mutex<VecDeque<String>>,
}

impl ToastState {
    /// True the first time `key` is seen. The same message reported again (it
    /// arrived from a second device, or a batch was applied in two steps) is not
    /// announced twice.
    pub fn first_time(&self, key: &str) -> bool {
        let mut seen = self.seen.lock().unwrap();
        if seen.iter().any(|k| k == key) {
            return false;
        }
        if seen.len() >= REMEMBERED {
            seen.pop_front();
        }
        seen.push_back(key.to_string());
        true
    }
}

/// Where a click on a card leads.
#[derive(Clone, Debug, Serialize)]
pub struct OpenTarget {
    pub conversation_id: String,
    pub message_id: Option<String>,
    /// `direct` | `group` | … : a broadcast opens on the Broadcast screen.
    pub source: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SoundCue {
    pub category: String,
    pub conversation_id: String,
}

/// Create the popup window, hidden. Called once, when the core is running.
pub fn create(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("QTONZ CONNECT notification")
        .inner_size(WIDTH, 96.0)
        .decorations(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .focused(false)
        .focusable(false)
        .shadow(false)
        .visible(false);
    // A see-through background lets the cards have round corners. On macOS that
    // needs a private interface this application does not use: there the window is
    // exactly as large as its cards, so nothing shows around them either way.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.transparent(true);
    match builder.build() {
        Ok(_) => debug!("notification popup window created"),
        Err(e) => warn!("no notification popup window ({e}); using system notifications"),
    }
}

/// Show a card. `false`: there is no popup window, the caller uses the system's.
pub fn show(app: &AppHandle, content: &NotificationContent) -> bool {
    if app.get_webview_window(LABEL).is_none() {
        return false;
    }
    let state = app.state::<ToastState>();
    if !state.ready.load(Ordering::SeqCst) {
        state.waiting.lock().unwrap().push(content.clone());
        return true;
    }
    if let Err(e) = app.emit_to(LABEL, SHOW_EVENT, content) {
        warn!("could not hand a notification to the popup: {e}");
        return false;
    }
    true
}

/// Tell the main window to play the sound for this notification.
pub fn sound(app: &AppHandle, content: &NotificationContent) {
    let _ = app.emit_to(
        "main",
        SOUND_EVENT,
        SoundCue {
            category: content.category.clone(),
            conversation_id: content.conversation_id.clone(),
        },
    );
}

/// The popup's page is listening: hand over what arrived before.
#[tauri::command]
pub fn toast_ready(app: AppHandle) {
    let state = app.state::<ToastState>();
    state.ready.store(true, Ordering::SeqCst);
    let waiting: Vec<_> = state.waiting.lock().unwrap().drain(..).collect();
    for content in waiting {
        let _ = app.emit_to(LABEL, SHOW_EVENT, &content);
    }
}

/// The popup's page says how tall its cards are. Zero: nothing to show, hide it.
#[tauri::command]
pub fn toast_layout(app: AppHandle, height: f64) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if height.is_nan() || height < 1.0 {
        let _ = window.hide();
        return;
    }
    let height = height.clamp(40.0, MAX_HEIGHT);
    let _ = window.set_size(LogicalSize::new(WIDTH, height));
    // Bottom-right corner of the work area: the screen without the task bar.
    let monitor = window
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| window.current_monitor().ok().flatten());
    if let Some(m) = monitor {
        let scale = m.scale_factor();
        let area = m.work_area();
        let x = area.position.x as f64 + area.size.width as f64 - (WIDTH + MARGIN) * scale;
        let y = area.position.y as f64 + area.size.height as f64 - (height + MARGIN) * scale;
        let _ = window.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
    }
    if !window.is_visible().unwrap_or(false) {
        let _ = window.show();
    }
}

/// A card was clicked: bring the application forward and open what it is about.
/// The one main window is used whatever state it is in: hidden in the tray,
/// minimized, or behind other windows. No second window is opened.
#[tauri::command]
pub fn notification_open(
    app: AppHandle,
    conversation_id: String,
    message_id: Option<String>,
    source: String,
) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
    let _ = app.emit_to(
        "main",
        OPEN_EVENT,
        OpenTarget {
            conversation_id,
            message_id,
            source,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_is_announced_once_however_often_it_is_reported() {
        let s = ToastState::default();
        assert!(s.first_time("message:1"));
        assert!(!s.first_time("message:1"));
        assert!(s.first_time("message:2"));
        assert!(s.first_time("reaction:1"));
        // Only the oldest are forgotten.
        for i in 0..REMEMBERED {
            s.first_time(&format!("filler:{i}"));
        }
        assert!(
            s.first_time("message:1"),
            "forgotten after {REMEMBERED} others"
        );
        assert!(!s.first_time(&format!("filler:{}", REMEMBERED - 1)));
    }
}
