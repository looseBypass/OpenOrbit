// orbit_lib/src/app_volume.rs
//
// Reconstructed system + per-app volume control.
//
// Evidence: panic site "src\\app_volume.rs", type "orbit_lib::audio::Audio",
// commands volume_state / volume_set / volume_set_mute (system) and
// music_volume_get / music_volume_set (single app), event "volume-state",
// payload { available, level, muted, device, fromOrbit }.
//
// Source: WASAPI through the windows crate:
//   * endpoint volume  -> IAudioEndpointVolume (level, mute, device name)
//   * per app volume   -> IAudioSessionManager2 -> ISimpleAudioVolume

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeState {
    pub available: bool,
    /// 0.0 ..= 1.0
    pub level: f32,
    pub muted: bool,
    /// Friendly name of the default output device.
    pub device: Option<String>,
    /// True when Orbit was the last writer (the UI then ignores the echo).
    pub from_orbit: bool,
}

impl Default for VolumeState {
    fn default() -> Self {
        Self {
            available: false,
            level: 0.0,
            muted: false,
            device: None,
            from_orbit: true,
        }
    }
}

/// The audio state is owned by the COM thread in `audio.rs`; this struct keeps
/// the last known snapshot for the UI.
pub struct Audio {
    state: Mutex<VolumeState>,
}

impl Audio {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(VolumeState::default()),
        }
    }

    pub fn get(&self) -> VolumeState {
        self.state.lock().expect("poisoned audio lock").clone()
    }

    pub fn set(&self, next: VolumeState) -> VolumeState {
        let mut guard = self.state.lock().expect("poisoned audio lock");
        *guard = next;
        guard.clone()
    }
}

#[cfg(windows)]
pub fn read_system_volume() -> VolumeState {
    crate::audio::with_endpoint_volume(|volume| {
        let level = volume.GetMasterVolumeLevelScalar().unwrap_or(0.0);
        let muted = volume.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        VolumeState {
            available: true,
            level,
            muted,
            device: crate::audio::default_device_name(),
            from_orbit: false,
        }
    })
    .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn read_system_volume() -> VolumeState {
    VolumeState::default()
}

#[cfg(windows)]
fn write_system_volume(level: Option<f32>, muted: Option<bool>) -> bool {
    crate::audio::with_endpoint_volume(|volume| {
        if let Some(level) = level {
            let _ = volume.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
        }
        if let Some(muted) = muted {
            let _ = volume.SetMute(muted, std::ptr::null());
        }
    })
    .is_some()
}

#[cfg(not(windows))]
fn write_system_volume(_level: Option<f32>, _muted: Option<bool>) -> bool {
    false
}

/// Matches a win32 AUMID ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify") or a
/// plain executable name against the session's identifier.
#[cfg(windows)]
fn normalize(app_id: &str) -> String {
    app_id.to_lowercase()
}

#[cfg(windows)]
pub fn read_app_volume(app_id: &str) -> Option<(f32, bool)> {
    crate::audio::with_session(app_id, |volume| {
        let level = volume.GetMasterVolume().unwrap_or(0.0);
        let muted = volume.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        (level, muted)
    })
}

#[cfg(not(windows))]
pub fn read_app_volume(_app_id: &str) -> Option<(f32, bool)> {
    None
}

#[cfg(windows)]
pub fn write_app_volume(app_id: &str, level: f32) -> bool {
    crate::audio::with_session(app_id, |volume| {
        let _ = volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null());
    })
    .is_some()
}

#[cfg(not(windows))]
pub fn write_app_volume(_app_id: &str, _level: f32) -> bool {
    false
}

/// Watches the system volume so the HUD reacts to keyboard volume keys.
pub fn spawn_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut previous = VolumeState::default();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(300));

            let current = read_system_volume();
            let changed = (current.level - previous.level).abs() > 0.001
                || current.muted != previous.muted
                || current.device != previous.device;

            if changed {
                let audio = app.state::<Audio>();
                audio.set(current.clone());
                let _ = app.emit("volume-state", current.clone());
            }
            previous = current;
        }
    });
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn volume_state(audio: State<'_, Audio>) -> VolumeState {
    audio.get()
}

#[tauri::command]
pub fn volume_set(app: AppHandle, audio: State<'_, Audio>, level: f32) {
    let level = level.clamp(0.0, 1.0);
    write_system_volume(Some(level), Some(false));
    let state = audio.set(VolumeState {
        available: true,
        level,
        muted: false,
        device: crate::audio::default_device_name(),
        from_orbit: true,
    });
    let _ = app.emit("volume-state", state);
}

#[tauri::command]
pub fn volume_set_mute(app: AppHandle, audio: State<'_, Audio>, muted: bool) {
    write_system_volume(None, Some(muted));
    let mut state = audio.get();
    state.muted = muted;
    state.from_orbit = true;
    let state = audio.set(state);
    let _ = app.emit("volume-state", state);
}
