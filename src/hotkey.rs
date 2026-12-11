// orbit_lib/src/hotkey.rs
//
// Reconstructed global shortcut handling.
//
// The active shortcut (default "Alt+V") toggles the island. The hotkey string
// is parsed by the global-hotkey plugin, whose parser understands
// "Shift + Alt + K" style accelerators; the panic and error strings of that
// parser ("Invalid hotkey format", "Unable to register hotkey:") are present
// in the binary because the plugin is statically linked.

use std::sync::Mutex;

use serde::Serialize;
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Runtime, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::settings::SettingsStore;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutStatus {
    /// The accelerator that is currently active.
    pub shortcut: String,
    /// True when the OS accepted the registration.
    pub registered: bool,
    /// False while the accelerator string cannot be parsed.
    pub valid: bool,
}

static ACTIVE: Mutex<Option<String>> = Mutex::new(None);

pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                toggle_island(app);
            }
        })
        .build()
}

fn toggle_island(app: &AppHandle) {
    let store = app.state::<SettingsStore>();
    let mut settings = store.get();
    settings.island_visible = !settings.island_visible;
    let visible = settings.island_visible;
    store.update(serde_json::json!({ "islandVisible": visible }));
    crate::island::set_visible(app, visible);
}

/// Registers `accelerator`, replacing the previous one. Returns false when the
/// OS refuses the registration (usually because another app owns it).
pub fn register(app: &AppHandle, accelerator: &str) -> ShortcutStatus {
    let valid = accelerator.parse::<Shortcut>().is_ok();
    if !valid {
        return ShortcutStatus {
            shortcut: accelerator.to_string(),
            registered: false,
            valid: false,
        };
    }

    let manager = app.global_shortcut();
    if let Some(previous) = ACTIVE.lock().expect("poisoned hotkey lock").take() {
        if let Ok(old) = previous.parse::<Shortcut>() {
            let _ = manager.unregister(old);
        }
    }

    let registered = manager.register(accelerator).is_ok();
    if registered {
        *ACTIVE.lock().expect("poisoned hotkey lock") = Some(accelerator.to_string());
    }
    ShortcutStatus {
        shortcut: accelerator.to_string(),
        registered,
        valid,
    }
}

pub fn status(accelerator: &str) -> ShortcutStatus {
    let active = ACTIVE.lock().expect("poisoned hotkey lock").clone();
    let valid = accelerator.parse::<Shortcut>().is_ok();
    ShortcutStatus {
        shortcut: accelerator.to_string(),
        registered: valid && active.as_deref() == Some(accelerator),
        valid,
    }
}

/// Called once per second by the worker thread; re-registers only when the
/// accelerator in the settings document changed.
pub fn reconcile(app: &AppHandle) {
    let wanted = app.state::<SettingsStore>().get().shortcut;
    let active = ACTIVE.lock().expect("poisoned hotkey lock").clone();
    if active.as_deref() != Some(wanted.as_str()) {
        let result = register(app, &wanted);
        if !result.registered {
            crate::logging::warn(&format!("hotkey not registered: {wanted}"));
        }
    }
}
