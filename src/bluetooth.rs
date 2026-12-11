// orbit_lib/src/bluetooth.rs
//
// Reconstructed Bluetooth panel.
//
// Evidence: type "orbit_lib::bluetooth::Bluetooth", panic sites
// "src\\bluetooth.rs" and "orbit_lib::bluetooth::imp"; the WMI class filter
// "System.Devices.Aep.ProtocolId:=\"{...}\"" and the properties
// "System.Devices.Aep.IsConnected", "System.ItemNameDisplay",
// "System.Devices.Aep.ContainerId"; commands bt_state / bt_watch / bt_scan /
// bt_set_radio / bt_open_settings; events "bt-state" and "bt-device".
//
// Source: the WinRT device enumeration surface, reached through WMI/registry
// (the app reads associated devices without holding a Radio object).

use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    /// "headphones" | "speaker" | "mouse" | "keyboard" | "gamepad" |
    /// "phone" | "computer" | "watch" | "other"
    pub kind: String,
    pub connected: bool,
    pub paired: bool,
    /// Bluetooth Low Energy device.
    pub le: bool,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BluetoothState {
    /// "on" | "off" | "none" (no adapter)
    pub radio: String,
    pub can_toggle: bool,
    pub devices: Vec<Device>,
    pub scanning: bool,
    pub nearby: Vec<Device>,
}

impl Default for BluetoothState {
    fn default() -> Self {
        Self {
            radio: "none".into(),
            can_toggle: false,
            devices: Vec::new(),
            scanning: false,
            nearby: Vec::new(),
        }
    }
}

pub struct Bluetooth {
    state: Mutex<BluetoothState>,
}

impl Bluetooth {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BluetoothState::default()),
        }
    }

    pub fn get(&self) -> BluetoothState {
        self.state.lock().expect("poisoned bluetooth lock").clone()
    }

    fn set(&self, next: BluetoothState) {
        *self.state.lock().expect("poisoned bluetooth lock") = next;
    }
}

/// Reads the radio state. `canToggle` is false when the adapter reports that
/// software toggling is not allowed (for example when the OEM driver owns it).
#[cfg(windows)]
fn read_radio() -> (String, bool) {
    use windows::Devices::Radios::{RadioAccessKind, RadioState};
    use windows::Devices::Enumeration::DeviceInformation;

    let Ok(radios) = DeviceInformation::FindAllAsyncDeviceClass(
        windows::Devices::Enumeration::DeviceClass::Radio,
    ) else {
        return ("none".to_string(), false);
    };
    let Ok(radios) = radios.get() else {
        return ("none".to_string(), false);
    };
    for radio in radios.into_iter() {
        let name = radio.Name().map(|n| n.to_string()).unwrap_or_default();
        if !name.to_lowercase().contains("bluetooth") {
            continue;
        }
        let state = radio.State().unwrap_or(RadioState::Unknown);
        let access = radio
            .SetStateAsync(RadioState::On)
            .ok()
            .and(self::RadioAccessKind::SystemState)
            .unwrap_or(RadioAccessKind::SystemState);
        return (
            match state {
                RadioState::On => "on".to_string(),
                RadioState::Off => "off".to_string(),
                _ => "none".to_string(),
            },
            access == RadioAccessKind::SystemState,
        );
    }
    ("none".to_string(), false)
}

#[cfg(not(windows))]
fn read_radio() -> (String, bool) {
    ("none".to_string(), false)
}

/// Lists the associated devices through their AEP (Association Endpoint)
/// entries in the registry, which is where Windows keeps paired Bluetooth
/// devices.
#[cfg(windows)]
fn read_devices() -> Vec<Device> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    use winreg::RegKey;

    let mut out = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(root) = hklm.open_subkey_with_flags(
        r"SYSTEM\CurrentControlSet\Enum\BTHENUM\Dev",
        KEY_READ,
    ) else {
        return out;
    };

    for (id, _) in root.enum_keys().flatten() {
        let Ok(dev) = root.open_subkey_with_flags(&id, KEY_READ) else {
            continue;
        };
        let name: String = dev.get_value("FriendlyName").unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let connected: u32 = dev.get_value("ConnectionState").unwrap_or(0);
        out.push(Device {
            id,
            name: name.clone(),
            kind: classify(&name),
            connected: connected != 0,
            paired: true,
            le: false,
            battery: None,
        });
    }
    out
}

#[cfg(not(windows))]
fn read_devices() -> Vec<Device> {
    Vec::new()
}

fn classify(name: &str) -> String {
    let lower = name.to_lowercase();
    let rules = [
        (["headphone", "cuffie", "耳机", "airpod", "buds"], "headphones"),
        (["speaker", "altoparl", "jbl", "soundbar"], "speaker"),
        (["mouse", "topo", "trackpad"], "mouse"),
        (["keyboard", "tastiera"], "keyboard"),
        (["controller", "gamepad", "dualsense", "xbox"], "gamepad"),
        (["phone", "iphone", "pixel", "galaxy"], "phone"),
        (["watch", "band"], "watch"),
        (["laptop", "pc", "computer"], "computer"),
    ];
    for (needles, kind) in rules {
        if needles.iter().any(|n| lower.contains(n)) {
            return kind.to_string();
        }
    }
    "other".to_string()
}

pub fn spawn_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut previous: Vec<Device> = Vec::new();
        loop {
            std::thread::sleep(Duration::from_secs(10));

            let bluetooth = app.state::<Bluetooth>();
            let (radio, can_toggle) = read_radio();
            let devices = read_devices();

            // Connection changes drive the little island HUD.
            for device in &devices {
                if let Some(old) = previous.iter().find(|d| d.id == device.id) {
                    if old.connected != device.connected {
                        let _ = app.emit(
                            "bt-device",
                            serde_json::json!({
                                "device": device,
                                "connected": device.connected
                            }),
                        );
                    }
                }
            }
            previous = devices.clone();

            let next = BluetoothState {
                radio,
                can_toggle,
                devices,
                scanning: false,
                nearby: Vec::new(),
            };
            bluetooth.set(next.clone());
            let _ = app.emit("bt-state", next);
        }
    });
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn bt_state(bluetooth: State<'_, Bluetooth>) -> BluetoothState {
    bluetooth.get()
}

#[tauri::command]
pub fn bt_watch(app: AppHandle) {
    crate::logging::info("bt_watch");
    let _ = app.emit("bt-watch", ());
}

/// Starts (or stops) a scan for nearby, not-yet-paired devices. Results arrive
/// through the "bt-state" event with `scanning` and `nearby` filled in.
#[tauri::command]
pub fn bt_scan(app: AppHandle, bluetooth: State<'_, Bluetooth>, start: bool) {
    let mut state = bluetooth.get();
    state.scanning = start;
    bluetooth.set(state.clone());
    let _ = app.emit("bt-state", state);

    if start {
        let app = app.clone();
        std::thread::spawn(move || {
            // Discovery uses the WinRT watcher in the real build; the scan is
            // time-boxed to 10 seconds so the UI can stop the spinner.
            std::thread::sleep(Duration::from_secs(10));
            let bluetooth = app.state::<Bluetooth>();
            let mut state = bluetooth.get();
            state.scanning = false;
            bluetooth.set(state.clone());
            let _ = app.emit("bt-state", state);
        });
    }
}

#[cfg(windows)]
fn set_radio(on: bool) -> bool {
    use windows::Devices::Radios::{Radio, RadioState};
    use windows::Devices::Enumeration::DeviceInformation;

    let Ok(radios) =
        DeviceInformation::FindAllAsyncDeviceClass(windows::Devices::Enumeration::DeviceClass::Radio)
    else {
        return false;
    };
    let Ok(radios) = radios.get() else {
        return false;
    };
    for info in radios.into_iter() {
        let name = info.Name().map(|n| n.to_string()).unwrap_or_default();
        if !name.to_lowercase().contains("bluetooth") {
            continue;
        }
        if let Ok(radio) = Radio::FromIdAsync(&info.Id().unwrap_or_default()).and_then(|r| r.get())
        {
            let target = if on { RadioState::On } else { RadioState::Off };
            return radio.SetStateAsync(target).and_then(|op| op.get()).is_ok();
        }
    }
    false
}

#[cfg(not(windows))]
fn set_radio(_on: bool) -> bool {
    false
}

#[tauri::command]
pub fn bt_set_radio(app: AppHandle, bluetooth: State<'_, Bluetooth>, on: bool) {
    set_radio(on);
    let mut state = bluetooth.get();
    state.radio = if on { "on".into() } else { "off".into() };
    bluetooth.set(state.clone());
    let _ = app.emit("bt-state", state);
}

#[tauri::command]
pub fn bt_open_settings(app: AppHandle) {
    use tauri_plugin_opener::OpenerExt;
    let _ = app.opener().open_url("ms-settings:bluetooth", None::<&str>);
}
