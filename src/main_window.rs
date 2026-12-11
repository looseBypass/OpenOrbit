// orbit_lib/src/main_window.rs
//
// Reconstructed dashboard window and app-lifecycle commands.
//
// The dashboard is the window labelled "main". It hosts the six pages the
// sidebar lists (assets/MenuApp-*.js): dashboard, music, notifications,
// assistant (AI Hub), system, settings. Navigation from the backend reaches the
// UI through the "navigate" event.

use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::settings::SettingsStore;

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window("main").is_some() {
        return Ok(());
    }

    // The dashboard starts hidden: Orbit boots as a tray + island app.
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html?page=dashboard".into()))
        .title("Orbit")
        .inner_size(1120.0, 720.0)
        .min_inner_size(880.0, 560.0)
        .decorations(false)
        .transparent(false)
        .shadow(true)
        .visible(false)
        .center()
        .build()?;

    Ok(())
}

/// Shows the dashboard (creating it on demand) and optionally navigates to a
/// page. Called from the tray, from the single-instance callback and from the
/// island.
pub fn show_or_create(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    } else if create(app).is_ok() {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn open_main_window(app: AppHandle, page: Option<String>) {
    show_or_create(&app);
    if let Some(page) = page {
        let _ = app.emit("navigate", page);
    }
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    crate::logging::info("quit requested by the UI");
    app.exit(0);
}

/// Relaunches the executable and exits the current process.
#[tauri::command]
pub fn restart_app(app: AppHandle) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(args).spawn();
    }
    app.exit(0);
}

/// Reports whether the configured global shortcut could be registered, so the
/// settings page can show a warning when another app already owns it.
#[tauri::command]
pub fn shortcut_status(store: State<'_, SettingsStore>) -> crate::hotkey::ShortcutStatus {
    crate::hotkey::status(&store.get().shortcut)
}
