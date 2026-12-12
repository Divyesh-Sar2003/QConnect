//! System tray: left-click shows the window; menu offers Open / Quit.
//!
//! This is the only place a tray icon is created. `tauri.conf.json` must not have an
//! `app.trayIcon` entry as well: Tauri creates an icon of its own for it, and the
//! notification area then shows the application twice.

use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    // "QTONZ CONNECT" or "QTONZ CONNECT Admin": the product name of this build.
    let name = app
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| "QTONZ CONNECT".to_string());
    let open = MenuItemBuilder::with_id("open", format!("Open {name}")).build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
    let menu = MenuBuilder::new(app)
        .item(&open)
        .separator()
        .item(&quit)
        .build()?;

    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip(&name)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/* ---------------------------------------------------------------- unread count */

/// Show the unread count on the application's icon (`src/components/layout/AppBadge.tsx`).
///
/// `taskbar` is a small picture of the count for the task bar button on Windows,
/// where the system draws it over the icon; macOS and Linux draw the number
/// themselves from `count`. `tray` is the tray icon with the count on it. Without a
/// picture, or with a count of zero, the plain icons come back. The main page draws
/// the pictures, because it already has the logo and a canvas.
#[tauri::command]
pub fn app_badge(
    app: AppHandle,
    count: u32,
    taskbar: Option<Vec<u8>>,
    tray: Option<Vec<u8>>,
    tooltip: Option<String>,
) {
    use tauri::image::Image;
    let decode = |bytes: Option<Vec<u8>>| {
        bytes
            .filter(|b| !b.is_empty() && b.len() <= 256 * 1024)
            .and_then(|b| Image::from_bytes(&b).ok().map(|i| i.to_owned()))
    };
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "windows")]
        {
            let overlay = if count > 0 { decode(taskbar) } else { None };
            let _ = window.set_overlay_icon(overlay);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = taskbar;
            let _ = window.set_badge_count(if count > 0 {
                Some(i64::from(count))
            } else {
                None
            });
        }
    }
    if let Some(icon) = app.tray_by_id("main") {
        let badged = if count > 0 { decode(tray) } else { None };
        let picture = badged.or_else(|| app.default_window_icon().cloned());
        let _ = icon.set_icon(picture);
        if let Some(text) = tooltip.filter(|t| !t.is_empty() && t.len() <= 120) {
            let _ = icon.set_tooltip(Some(text));
        }
    }
}
