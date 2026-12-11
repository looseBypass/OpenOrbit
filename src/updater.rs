// orbit_lib/src/updater.rs
//
// Reconstructed update flow.
//
// Evidence: type "orbit_lib::updater::Updater", module "orbit_lib::updater",
// the endpoint "https://github.com/ImApon877/orbit/releases/latest/download/latest.json",
// the minisign public key in the binary, commands update_check / update_status /
// update_install and the event "update-available".
//
// The Italian string "Aggiornamenti non disponibili in questa versione." is the
// message shown when the build has no updater configuration (for example a
// local/portable build).

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub available: bool,
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
}

impl Default for UpdateInfo {
    fn default() -> Self {
        Self {
            available: false,
            version: String::new(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            notes: None,
            date: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    /// "checking" | "downloading" | "installing" | "done" | "error"
    pub stage: String,
    pub downloaded: u64,
    pub total: Option<u64>,
}

pub struct Updater {
    last: Mutex<UpdateInfo>,
    progress: Mutex<UpdateProgress>,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            last: Mutex::new(UpdateInfo::default()),
            progress: Mutex::new(UpdateProgress {
                stage: "idle".into(),
                downloaded: 0,
                total: None,
            }),
        }
    }
}

/// Queries the release manifest. The signature of the manifest is verified by
/// the updater plugin against the embedded minisign key before anything is
/// downloaded.
#[tauri::command]
pub async fn update_check(app: AppHandle, updater: State<'_, Updater>) -> Result<UpdateInfo, String> {
    use tauri_plugin_updater::UpdaterExt;

    let handle = app.clone();
    let result = handle
        .updater()
        .map_err(|e| format!("Aggiornamenti non disponibili in questa versione. ({e})"))?
        .check()
        .await
        .map_err(|e| e.to_string());

    let info = match result {
        Ok(Some(update)) => UpdateInfo {
            available: true,
            version: update.version.clone(),
            current_version: update.current_version.clone(),
            notes: update.body.clone(),
            date: update.date.map(|d| d.to_string()),
        },
        Ok(None) => UpdateInfo::default(),
        Err(err) => return Err(err),
    };

    *updater.last.lock().expect("poisoned updater lock") = info.clone();

    // Remember when the last successful check happened.
    let store = app.state::<crate::settings::SettingsStore>();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    store.update(serde_json::json!({ "updateLastCheck": now }));

    let _ = app.emit("update-available", info.clone());
    Ok(info)
}

#[tauri::command]
pub fn update_status(updater: State<'_, Updater>) -> serde_json::Value {
    serde_json::json!({
        "info": updater.last.lock().expect("poisoned updater lock").clone(),
        "progress": updater.progress.lock().expect("poisoned updater lock").clone(),
    })
}

/// Downloads and installs the pending update, emitting progress as it goes.
/// The frontend shows a percentage bar driven by "update-progress".
#[tauri::command]
pub async fn update_install(app: AppHandle, updater: State<'_, Updater>) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;

    let handle = app.clone();
    let update = handle
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Aggiornamenti non disponibili in questa versione.".to_string())?;

    {
        let mut progress = updater.progress.lock().expect("poisoned updater lock");
        *progress = UpdateProgress {
            stage: "downloading".into(),
            downloaded: 0,
            total: None,
        };
    }

    let progress_state = app.state::<Updater>();
    let mut downloaded: u64 = 0;
    let app_for_chunk = app.clone();

    update
        .download_and_install(
            move |chunk, total| {
                downloaded += chunk as u64;
                let progress = UpdateProgress {
                    stage: "downloading".into(),
                    downloaded,
                    total,
                };
                *progress_state.progress.lock().expect("poisoned updater lock") = progress.clone();
                let _ = app_for_chunk.emit("update-progress", progress);
            },
            {
                let app = app.clone();
                move || {
                    let _ = app.emit(
                        "update-progress",
                        UpdateProgress {
                            stage: "installing".into(),
                            downloaded: 0,
                            total: None,
                        },
                    );
                }
            },
        )
        .await
        .map_err(|e| e.to_string())?;

    let _ = app.emit(
        "update-progress",
        UpdateProgress {
            stage: "done".into(),
            downloaded: 0,
            total: None,
        },
    );
    Ok(())
}
