// orbit_lib/src/media.rs
//
// Reconstructed media session bridge.
//
// Evidence: type "orbit_lib::media::Media", panic sites "src\\media.rs",
// "orbit_lib::media::imp", the string "track"; commands media_state /
// media_command / media_seek / lyrics_get / music_volume_get / music_volume_set;
// event "media-state"; the custom URI scheme "http://orbitart.localhost" used
// for cover art; the player list "music", "zunemusic", "applemusic",
// "spotify".
//
// Source: WinRT GlobalSystemMediaTransportControlsSessionManager, which is the
// same session list the Windows media flyout shows.

use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Playback {
    pub is_playing: bool,
    pub progress_ms: i64,
    pub duration_ms: i64,
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Cover art through the custom protocol, e.g.
    /// "http://orbitart.localhost/current".
    pub art_url: Option<String>,
    pub art_url_large: Option<String>,
    pub device_name: Option<String>,
    /// "track" | "video" | "podcast" | "unknown"
    pub kind: String,
    /// Unix milliseconds of the moment the snapshot was taken, used by the UI
    /// to extrapolate the progress bar between events.
    pub fetched_at: u64,
    /// Window title of the owning app ("Spotify", "Music", ...).
    pub source_app: String,
    pub can_skip: bool,
    pub can_seek: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    pub available: bool,
    pub playback: Option<Playback>,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            available: false,
            playback: None,
        }
    }
}

pub struct Media {
    state: Mutex<MediaState>,
    /// App ids whose sessions Orbit is allowed to follow ("All apps" toggle).
    only_orbit_players: Mutex<bool>,
}

impl Media {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MediaState::default()),
            only_orbit_players: Mutex::new(false),
        }
    }

    pub fn get(&self) -> MediaState {
        self.state.lock().expect("poisoned media lock").clone()
    }

    fn set(&self, next: MediaState) {
        *self.state.lock().expect("poisoned media lock") = next;
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };

    pub fn manager() -> Option<GlobalSystemMediaTransportControlsSessionManager> {
        GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .ok()?
            .get()
            .ok()
    }

    pub fn current_session(
        manager: &GlobalSystemMediaTransportControlsSessionManager,
    ) -> Option<GlobalSystemMediaTransportControlsSession> {
        manager.GetCurrentSession().ok()
    }

    /// Human readable app name from the session's AUMID.
    pub fn source_app(session: &GlobalSystemMediaTransportControlsSession) -> String {
        let aumid = session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let lower = aumid.to_lowercase();
        if lower.contains("spotify") {
            "Spotify".into()
        } else if lower.contains("zune") {
            "Musica".into()
        } else if lower.contains("applemusic") {
            "Apple Music".into()
        } else if lower.contains("chrome") {
            "Chrome".into()
        } else if lower.contains("msedge") {
            "Edge".into()
        } else if lower.contains(".music") || lower.contains("music.ui") {
            "Music".into()
        } else {
            aumid.rsplit('.').next().unwrap_or("App").to_string()
        }
    }

    pub fn snapshot() -> MediaState {
        let Some(manager) = manager() else {
            return MediaState::default();
        };
        let Some(session) = current_session(&manager) else {
            return MediaState::default();
        };

        let info = session.GetPlaybackInfo().ok();
        let status = info
            .as_ref()
            .and_then(|i| i.PlaybackStatus().ok())
            .unwrap_or(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed);
        let is_playing =
            status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;

        let timeline = session.GetTimelineProperties().ok();
        let progress_ms = timeline
            .as_ref()
            .and_then(|t| t.Position().ok())
            .map(|d| d.Duration as i64 / 10_000)
            .unwrap_or(0);
        let duration_ms = timeline
            .as_ref()
            .and_then(|t| t.EndTime().ok())
            .map(|d| d.Duration as i64 / 10_000)
            .unwrap_or(0);

        let props = session.TryGetMediaPropertiesAsync().ok().and_then(|op| op.get().ok());
        let (title, artist, album, track_id) = match props {
            Some(props) => (
                props.Title().map(|s| s.to_string()).unwrap_or_default(),
                props.Artist().map(|s| s.to_string()).unwrap_or_default(),
                props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default(),
                props
                    .AlbumArtist()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
            ),
            None => (String::new(), String::new(), String::new(), String::new()),
        };

        let controls = session.GetPlaybackInfo().ok().and_then(|i| i.Controls().ok());
        let can_skip = controls
            .as_ref()
            .map(|c| c.IsNextEnabled().unwrap_or(false) && c.IsPreviousEnabled().unwrap_or(false))
            .unwrap_or(false);
        let can_seek = controls
            .as_ref()
            .map(|c| c.IsPlaybackPositionEnabled().unwrap_or(false))
            .unwrap_or(false);

        MediaState {
            available: true,
            playback: Some(Playback {
                is_playing,
                progress_ms,
                duration_ms,
                track_id,
                title,
                artist,
                album,
                art_url: Some("http://orbitart.localhost/current".into()),
                art_url_large: Some("http://orbitart.localhost/current".into()),
                device_name: None,
                kind: "track".into(),
                fetched_at: now_ms(),
                source_app: source_app(&session),
                can_skip,
                can_seek,
            }),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn snapshot() -> MediaState {
        MediaState::default()
    }
}

/// The watcher polls once per second and re-emits only when something visible
/// changed (track, play state, app), because the UI extrapolates the progress.
pub fn spawn_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut previous = MediaState::default();
        loop {
            std::thread::sleep(Duration::from_secs(1));

            let media = app.state::<Media>();
            let current = imp::snapshot();

            let changed = match (&current.playback, &previous.playback) {
                (Some(a), Some(b)) => {
                    a.track_id != b.track_id
                        || a.is_playing != b.is_playing
                        || a.title != b.title
                        || a.source_app != b.source_app
                }
                (Some(_), None) | (None, Some(_)) => true,
                (None, None) => false,
            };

            if changed {
                media.set(current.clone());
                let _ = app.emit("media-state", current.clone());
            }
            previous = current;
        }
    });
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn media_state(media: State<'_, Media>) -> MediaState {
    media.get()
}

#[cfg(windows)]
fn send_command(action: &str) -> bool {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
    let Ok(manager) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.get())
    else {
        return false;
    };
    let Ok(session) = manager.GetCurrentSession() else {
        return false;
    };
    match action {
        "play" => session.TryPlayAsync().and_then(|op| op.get()).is_ok(),
        "pause" => session.TryPauseAsync().and_then(|op| op.get()).is_ok(),
        "next" => session.TrySkipNextAsync().and_then(|op| op.get()).is_ok(),
        "previous" => session.TrySkipPreviousAsync().and_then(|op| op.get()).is_ok(),
        _ => false,
    }
}

#[cfg(not(windows))]
fn send_command(_action: &str) -> bool {
    false
}

#[tauri::command]
pub fn media_command(action: String) -> bool {
    send_command(&action)
}

#[cfg(windows)]
fn seek_to(position_ms: i64) -> bool {
    use windows::Foundation::TimeSpan;
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;

    let Ok(manager) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .and_then(|op| op.get())
    else {
        return false;
    };
    let Ok(session) = manager.GetCurrentSession() else {
        return false;
    };
    // WinRT wants 100 ns ticks: 1 ms = 10_000 ticks.
    let ticks = position_ms.max(0) * 10_000;
    session
        .TryChangePlaybackPositionAsync(ticks)
        .and_then(|op| op.get())
        .is_ok()
}

#[cfg(not(windows))]
fn seek_to(_position_ms: i64) -> bool {
    false
}

#[tauri::command]
pub fn media_seek(position_ms: i64) -> bool {
    seek_to(position_ms)
}

/// Reads the volume of the player app itself (Spotify, Music, ...), which is
/// separate from the system volume the HUD shows.
#[tauri::command]
pub fn music_volume_get(app_id: String) -> serde_json::Value {
    match crate::app_volume::read_app_volume(&app_id) {
        Some((level, muted)) => serde_json::json!({ "level": level, "muted": muted }),
        None => serde_json::json!({ "level": 0.0, "muted": false }),
    }
}

/// Returns true when the value was written to the app's audio session.
#[tauri::command]
pub fn music_volume_set(app_id: String, level: f32) -> bool {
    crate::app_volume::write_app_volume(&app_id, level)
}

/// Lyrics are fetched from LRCLIB through `orbit_lib::lyrics`.
#[tauri::command]
pub async fn lyrics_get(
    app: AppHandle,
    title: String,
    artist: String,
    album: Option<String>,
    duration_ms: Option<i64>,
) -> Result<serde_json::Value, String> {
    let cache = app.state::<crate::lyrics::LyricsCache>();
    let lyrics = crate::lyrics::lookup(
        &cache,
        &title,
        &artist,
        album.as_deref().unwrap_or(""),
        duration_ms.unwrap_or(0),
    )
    .await
    .map_err(|e| e.to_string())?;

    Ok(serde_json::to_value(lyrics).unwrap_or(serde_json::Value::Null))
}
