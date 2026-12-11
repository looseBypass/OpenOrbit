// orbit_lib/src/brightness.rs
//
// Reconstructed display brightness controller.
//
// Evidence: type "orbit_lib::brightness::Brightness", panic site
// "src\\brightness.rs", commands brightness_state / brightness_refresh /
// brightness_set, event "brightness-state" (also spelled "brightness-state" in
// the notif region), payload
//   { displays: [{ id, name, kind: "integrated" | "external", brightness }],
//     unsupportedExternal, changed, fromOrbit }
//
// Source: WMI class WmiMonitorBrightness / WmiMonitorBrightnessMethods in
// root\wmi. External monitors do not expose it; they are counted in
// `unsupportedExternal` so the UI can grey them out.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayBrightness {
    /// Instance name of the monitor, e.g. "DISPLAY\LEN...\0".
    pub id: String,
    pub name: String,
    /// "integrated" | "external"
    pub kind: String,
    pub brightness: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrightnessState {
    pub displays: Vec<DisplayBrightness>,
    pub unsupported_external: u32,
    /// Id of the display that was last changed by Orbit (drives the HUD).
    pub changed: Option<String>,
    pub from_orbit: bool,
}

impl Default for BrightnessState {
    fn default() -> Self {
        Self {
            displays: Vec::new(),
            unsupported_external: 0,
            changed: None,
            from_orbit: true,
        }
    }
}

pub struct Brightness {
    state: Mutex<BrightnessState>,
}

impl Brightness {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BrightnessState::default()),
        }
    }

    pub fn get(&self) -> BrightnessState {
        self.state.lock().expect("poisoned brightness lock").clone()
    }
}

#[cfg(windows)]
fn query_internal_displays() -> Vec<DisplayBrightness> {
    use serde::Deserialize;
    use wmi::{COMLibrary, WMIConnection};

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "PascalCase")]
    struct Monitor {
        #[serde(rename = "InstanceName")]
        instance_name: String,
        current_brightness: u8,
    }

    let Ok(com) = COMLibrary::new() else {
        return Vec::new();
    };
    let Ok(conn) = WMIConnection::with_namespace_path("ROOT\\WMI", com.into()) else {
        return Vec::new();
    };
    let Ok(rows) = conn.raw_query::<Monitor>("SELECT * FROM WmiMonitorBrightness") else {
        return Vec::new();
    };

    rows.into_iter()
        .map(|m| DisplayBrightness {
            id: m.instance_name.clone(),
            name: "Display integrato".to_string(),
            kind: "integrated".to_string(),
            brightness: m.current_brightness,
        })
        .collect()
}

#[cfg(not(windows))]
fn query_internal_displays() -> Vec<DisplayBrightness> {
    Vec::new()
}

fn refresh_into(state: &Brightness) -> BrightnessState {
    let displays = query_internal_displays();
    let mut guard = state.state.lock().expect("poisoned brightness lock");
    guard.displays = displays;
    guard.from_orbit = true;
    guard.clone()
}

#[cfg(windows)]
fn set_internal_brightness(id: &str, value: u8) -> bool {
    use serde::Deserialize;
    use wmi::{COMLibrary, WMIConnection, Variant};

    let Ok(com) = COMLibrary::new() else {
        return false;
    };
    let Ok(conn) = WMIConnection::with_namespace_path("ROOT\\WMI", com.into()) else {
        return false;
    };

    #[derive(Deserialize, Debug)]
    struct Instance {
        #[serde(rename = "InstanceName")]
        instance_name: String,
    }

    let Ok(rows) = conn.raw_query::<Instance>("SELECT InstanceName FROM WmiMonitorBrightnessMethods")
    else {
        return false;
    };
    let Some(row) = rows
        .into_iter()
        .find(|r| r.instance_name == id || r.instance_name.contains(id))
    else {
        return false;
    };

    // WmiMonitorBrightnessMethods::WmiSetBrightness(Timeout, Brightness)
    let command = format!(
        "SELECT * FROM WmiMonitorBrightnessMethods WHERE InstanceName = '{}'",
        row.instance_name.replace('\'', "''")
    );
    conn.exec_method(
        &command,
        "WmiSetBrightness",
        &[Variant::from(0u32), Variant::from(value as u32)],
    )
    .is_ok()
}

#[cfg(not(windows))]
fn set_internal_brightness(_id: &str, _value: u8) -> bool {
    false
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn brightness_state(brightness: State<'_, Brightness>) -> BrightnessState {
    brightness.get()
}

#[tauri::command]
pub fn brightness_refresh(app: AppHandle, brightness: State<'_, Brightness>) {
    let state = refresh_into(&brightness);
    let _ = app.emit("brightness-state", state);
}

#[tauri::command]
pub fn brightness_set(
    app: AppHandle,
    brightness: State<'_, Brightness>,
    id: String,
    value: u8,
) {
    let value = value.min(100);
    if set_internal_brightness(&id, value) {
        // Re-read instead of assuming: some drivers clamp the value.
        let mut state = refresh_into(&brightness);
        state.changed = Some(id);
        state.from_orbit = true;
        let _ = app.emit("brightness-state", state);
    }
}
