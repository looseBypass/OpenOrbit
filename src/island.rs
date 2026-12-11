// orbit_lib/src/island.rs
//
// Reconstructed island window controller.
//
// The island is a second, transparent, always-on-top webview window labelled
// "island" that floats above the taskbar. Its size and position are driven by
// the UI through the two commands set_island_rect / set_island_idle, and the
// frontend mirrors the state in assets/Island-*.js + useIslandMode-*.js.
//
// Evidence: type "orbit_lib::island::IslandState", module string "src\\island.rs",
// panic site "src\\island.rs", window label "island" (ACL/capability blob),
// commands set_island_idle / set_island_rect / open_main_window.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindowBuilder};

/// Logical rectangle reported by the UI: x, y, width, height in logical pixels.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Default)]
pub struct IslandState {
    /// True while the island shows its collapsed, idle pill.
    pub idle: Mutex<bool>,
    /// Last rectangle applied to the window.
    pub rect: Mutex<Option<Rect>>,
}

/// Creates the island window. It has no decorations, no shadow, a transparent
/// background and it must not appear in the taskbar or the alt-tab list.
pub fn create_window(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window("island").is_some() {
        return Ok(());
    }

    let window = WebviewWindowBuilder::new(app, "island", WebviewUrl::App("index.html".into()))
        .title("Orbit")
        .inner_size(360.0, 44.0)
        .min_inner_size(120.0, 32.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .focused(false)
        .visible(false)
        .build()?;

    // Position is applied later by `set_island_rect`.
    window.show()?;
    Ok(())
}

#[tauri::command]
pub fn set_island_idle(app: AppHandle, state: State<'_, IslandState>, idle: bool) {
    *state.idle.lock().expect("poisoned window manager") = idle;
    let _ = app.emit("island-idle", idle);
}

/// Moves and resizes the island. Coordinates are logical; the window keeps its
/// top-left anchor so the pill appears to grow downwards.
#[tauri::command]
pub fn set_island_rect(app: AppHandle, state: State<'_, IslandState>, rect: Rect) {
    *state.rect.lock().expect("poisoned window manager") = Some(rect);

    if let Some(window) = app.get_webview_window("island") {
        let scale = window.scale_factor().unwrap_or(1.0);
        let _ = window.set_size(PhysicalSize::new(
            (rect.width * scale).round() as u32,
            (rect.height * scale).round() as u32,
        ));
        let _ = window.set_position(PhysicalPosition::new(
            (rect.x * scale).round() as i32,
            (rect.y * scale).round() as i32,
        ));
    }
}

/// Shows or hides the island without destroying it, so the webview keeps its
/// state (music, timers, notifications).
pub fn set_visible(app: &AppHandle, visible: bool) {
    if let Some(window) = app.get_webview_window("island") {
        let _ = if visible { window.show() } else { window.hide() };
    }
}
