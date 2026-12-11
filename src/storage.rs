// orbit_lib/src/storage.rs
//
// Reconstructed JSON persistence layer. The binary contains the panic sites
// "orbit::storage" and "orbit_lib::storage" plus the string "json", and every
// persisted artefact of the app (settings, lyrics cache, notification history)
// is a plain JSON document under the Tauri app-data directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use tauri::{AppHandle, Manager, Runtime};

/// Directory that holds every Orbit file (%APPDATA%\com.orbit.island on Windows).
pub fn data_dir<R: Runtime>(app: &AppHandle<R>) -> io::Result<PathBuf> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn data_file<R: Runtime>(app: &AppHandle<R>, name: &str) -> io::Result<PathBuf> {
    Ok(data_dir(app)?.join(name))
}

/// Reads a JSON document. A missing file or a corrupt document yields `None`
/// so callers fall back to their defaults instead of failing to start.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes a JSON document atomically: the payload goes to `<name>.tmp` first
/// and the temporary file is renamed over the target. A crash therefore never
/// leaves a half written settings file behind.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_vec_pretty(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &json)?;
    fs::rename(&tmp, path)
}

/// Removes a document, ignoring "not found".
pub fn remove(path: &Path) {
    let _ = fs::remove_file(path);
}
