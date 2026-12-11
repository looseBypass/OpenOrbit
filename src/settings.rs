// orbit_lib/src/settings.rs
//
// Reconstructed settings store.
//
// Evidence used for this file:
//   * module name "orbit_lib::settings" and type "orbit_lib::settings::SettingsStore"
//   * file name "settings.json" (next to the mutex name "orbit-settings-saver")
//   * the camelCase member names found in the data section:
//     notificationsEnabled, notifSaveHistory, notifBlockedApps, batteryThreshold,
//     spotifyPeekDuration, monitorCpuThreshold, monitorRamThreshold,
//     monitorIntervalMs, hideWindowsBanners, zoomHotkeysEnabled, ...
//   * commands get_settings / update_settings / reset_settings and the
//     "settings-changed" event observed in the bundle
//   * default values are the ones the UI ships (assets/ProviderIcon-*.js)

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::storage;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    // island geometry / animation
    pub position: String,          // "center" | "left" | "right"
    pub offset_x: i32,
    pub offset_y: i32,
    pub animation_speed: f32,
    pub expand_on_hover: bool,
    pub expand_delay: u64,         // ms
    pub collapse_delay: u64,       // ms
    pub show_clock: bool,
    pub island_visible: bool,
    pub island_tint: bool,

    // app lifecycle
    pub launch_at_startup: bool,
    pub onboarded: bool,

    // music / media
    pub spotify_in_island: bool,
    pub spotify_peek: bool,
    pub spotify_peek_duration: u64, // ms, default 4000
    pub media_all_apps: bool,
    pub auto_hide: bool,
    pub auto_hide_after: u64,       // ms, default 6000
    pub lyrics_enabled: bool,
    pub lyrics_in_island: bool,
    pub discord_presence: bool,

    // notifications
    pub notifications_enabled: bool,
    pub notif_dnd: bool,
    pub notif_duration: u64,        // ms, default 5000
    pub notif_save_history: bool,
    pub notif_blocked_apps: Vec<String>,
    pub hide_windows_banners: bool,

    // AI hub
    pub ai_in_orbit: Vec<String>,   // ["chatgpt", "claude", "gemini"]

    // appearance
    pub light_mode: bool,

    // timers
    pub timer_in_island: bool,
    pub timer_sound: bool,

    // HUDs
    pub volume_hud: bool,
    pub brightness_hud: bool,
    pub battery_alert: bool,
    pub battery_threshold: u8,      // default 20
    pub battery_hud: bool,
    pub bluetooth_hud: bool,

    // global shortcut
    pub shortcut: String,           // default "Alt+V"

    // updates
    pub auto_update_check: bool,
    pub update_last_check: u64,

    // system monitor
    pub monitor_interval_ms: u64,   // default 2000
    pub monitor_cpu: bool,
    pub monitor_ram: bool,
    pub monitor_disk: bool,
    pub monitor_net: bool,
    pub monitor_temp: bool,
    pub monitor_in_island: bool,
    pub monitor_alerts: bool,
    pub monitor_cpu_threshold: u8,  // default 90
    pub monitor_ram_threshold: u8,  // default 90
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            position: "center".into(),
            offset_x: 0,
            offset_y: 8,
            animation_speed: 1.0,
            expand_on_hover: true,
            expand_delay: 80,
            collapse_delay: 350,
            show_clock: true,
            island_visible: true,
            island_tint: true,

            launch_at_startup: false,
            onboarded: true,

            spotify_in_island: true,
            spotify_peek: true,
            spotify_peek_duration: 4_000,
            media_all_apps: true,
            auto_hide: true,
            auto_hide_after: 6_000,
            lyrics_enabled: true,
            lyrics_in_island: true,
            discord_presence: true,

            notifications_enabled: true,
            notif_dnd: false,
            notif_duration: 5_000,
            notif_save_history: true,
            notif_blocked_apps: Vec::new(),
            hide_windows_banners: false,

            ai_in_orbit: vec!["chatgpt".into(), "claude".into(), "gemini".into()],

            light_mode: false,

            timer_in_island: true,
            timer_sound: true,

            volume_hud: true,
            brightness_hud: true,
            battery_alert: true,
            battery_threshold: 20,
            battery_hud: true,
            bluetooth_hud: true,

            shortcut: "Alt+V".into(),

            auto_update_check: true,
            update_last_check: 0,

            monitor_interval_ms: 2_000,
            monitor_cpu: true,
            monitor_ram: true,
            monitor_disk: true,
            monitor_net: true,
            monitor_temp: true,
            monitor_in_island: true,
            monitor_alerts: false,
            monitor_cpu_threshold: 90,
            monitor_ram_threshold: 90,
        }
    }
}

/// Patch is a partial document: only the keys the UI sends are touched, every
/// other key keeps its current value.
pub type SettingsPatch = serde_json::Value;

pub struct SettingsStore {
    inner: Mutex<Settings>,
    path: std::path::PathBuf,
    app: AppHandle,
}

impl SettingsStore {
    pub fn load<R: Runtime>(app: &AppHandle<R>) -> Self {
        let path = storage::data_file(app, "settings.json")
            .unwrap_or_else(|_| std::path::PathBuf::from("settings.json"));
        let settings: Settings = storage::read_json(&path).unwrap_or_default();
        Self {
            inner: Mutex::new(settings),
            path,
            app: app.clone().into(),
        }
    }

    pub fn get(&self) -> Settings {
        self.inner.lock().expect("poisoned window manager").clone()
    }

    /// Applies a partial patch, persists it and broadcasts "settings-changed".
    pub fn update(&self, patch: SettingsPatch) -> Settings {
        let mut guard = self.inner.lock().expect("poisoned settings lock");
        let mut current = serde_json::to_value(&*guard).unwrap_or_default();

        if let (Some(obj), Some(patch)) = (current.as_object_mut(), patch.as_object()) {
            for (key, value) in patch {
                // unknown keys are ignored, they would break deserialisation
                if obj.contains_key(key) {
                    obj.insert(key.clone(), value.clone());
                }
            }
        }

        if let Ok(next) = serde_json::from_value::<Settings>(current) {
            *guard = next;
        }
        let snapshot = guard.clone();
        drop(guard);

        self.save(&snapshot);
        let _ = self.app.emit("settings-changed", snapshot.clone());
        snapshot
    }

    pub fn reset(&self) -> Settings {
        let fresh = Settings::default();
        *self.inner.lock().expect("poisoned settings lock") = fresh.clone();
        self.save(&fresh);
        let _ = self.app.emit("settings-changed", fresh.clone());
        fresh
    }

    fn save(&self, settings: &Settings) {
        if let Err(err) = storage::write_json(&self.path, settings) {
            crate::logging::error(&format!("orbit-settings-saver: {err}"));
        }
    }
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn get_settings(store: State<'_, SettingsStore>) -> Settings {
    store.get()
}

#[tauri::command]
pub fn update_settings(store: State<'_, SettingsStore>, patch: SettingsPatch) -> Settings {
    store.update(patch)
}

#[tauri::command]
pub fn reset_settings(store: State<'_, SettingsStore>) -> Settings {
    store.reset()
}
