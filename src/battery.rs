// orbit_lib/src/battery.rs
//
// Reconstructed battery reader.
//
// Evidence: type "orbit_lib::battery::Battery", command battery_state, events
// "battery-state", "battery-low" and "battery-plugged"; the payload shape is
// the one the System page and the island consume.
//
// Source: Win32 GetSystemPowerStatus (kernel32), which gives the percentage,
// the AC line state and the remaining time in seconds.

use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryState {
    pub present: bool,
    pub percent: u8,
    /// "charging" | "discharging" | "full" | "none"
    pub status: String,
    pub plugged: bool,
    pub minutes_left: Option<u32>,
    pub energy_saver: bool,
}

impl Default for BatteryState {
    fn default() -> Self {
        Self {
            present: false,
            percent: 0,
            status: "none".into(),
            plugged: false,
            minutes_left: None,
            energy_saver: false,
        }
    }
}

pub struct Battery {
    state: Mutex<BatteryState>,
    /// Set when a low-battery warning was already shown for the current
    /// discharge cycle; cleared when the charger is connected.
    warned: Mutex<bool>,
}

impl Battery {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BatteryState::default()),
            warned: Mutex::new(false),
        }
    }

    pub fn get(&self) -> BatteryState {
        self.state.lock().expect("poisoned battery lock").clone()
    }
}

#[cfg(windows)]
fn read_system_power() -> BatteryState {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: the pointer refers to a stack value that outlives the call.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return BatteryState::default();
    }

    let present = status.BatteryFlag & 128 == 0; // 128 = no system battery
    let plugged = status.ACLineStatus == 1;
    let charging = status.BatteryFlag & 8 != 0 || (status.BatteryFlag & 1 != 0);
    let full = status.BatteryFlag & 4 != 0;

    let percent = if status.BatteryLifePercent == 255 {
        0
    } else {
        status.BatteryLifePercent
    };

    let minutes_left = if status.BatteryLifeTime == u32::MAX {
        None
    } else {
        Some(status.BatteryLifeTime / 60)
    };

    BatteryState {
        present,
        percent,
        status: if !present {
            "none".into()
        } else if full {
            "full".into()
        } else if charging || plugged {
            "charging".into()
        } else {
            "discharging".into()
        },
        plugged,
        minutes_left,
        energy_saver: plugged && percent < 100,
    }
}

#[cfg(not(windows))]
fn read_system_power() -> BatteryState {
    BatteryState::default()
}

pub fn spawn_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut previous = BatteryState::default();
        loop {
            std::thread::sleep(Duration::from_secs(15));

            let battery = app.state::<Battery>();
            let current = read_system_power();
            let threshold = app
                .state::<crate::settings::SettingsStore>()
                .get()
                .battery_threshold;
            let alerts = app
                .state::<crate::settings::SettingsStore>()
                .get()
                .battery_alert;

            // Emit only on change: the UI keeps the last value.
            let changed = current.percent != previous.percent
                || current.status != previous.status
                || current.plugged != previous.plugged;
            if changed {
                *battery.state.lock().expect("poisoned battery lock") = current.clone();
                let _ = app.emit("battery-state", current.clone());
            }

            if current.plugged {
                *battery.warned.lock().expect("poisoned battery lock") = false;
                if !previous.plugged && current.present {
                    let _ = app.emit("battery-plugged", current.clone());
                }
            } else if alerts
                && current.present
                && current.percent <= threshold
                && !*battery.warned.lock().expect("poisoned battery lock")
            {
                *battery.warned.lock().expect("poisoned battery lock") = true;
                let _ = app.emit("battery-low", current.clone());
            }

            previous = current;
        }
    });
}

#[tauri::command]
pub fn battery_state(battery: State<'_, Battery>) -> BatteryState {
    battery.get()
}
