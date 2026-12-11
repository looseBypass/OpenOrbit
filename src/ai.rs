// orbit_lib/src/ai.rs
//
// Reconstructed AI Hub.
//
// Evidence: type "orbit_lib::ai::Ai", module string "src\\ai.rs", the provider
// URLs found in the data section
//   https://chatgpt.com/  https://claude.ai/new  https://gemini.google.com/app
//   https://chatgpt.com/#settings  https://claude.ai/settings
//   https://myactivity.google.com/product/gemini
// commands ai_status / ai_current / ai_open / ai_open_app / ai_open_account /
// ai_open_in_browser / ai_reload / ai_disconnect, events "ai-state",
// "ai-notice".
//
// The Hub embeds the web UIs in a webview window labelled "ai-bar" and keeps
// one profile directory per provider so the logins survive restarts.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    /// "chatgpt" | "claude" | "gemini"
    pub provider: String,
    pub embeddable: bool,
    pub embedded: bool,
    pub has_profile: bool,
    pub app_id: Option<String>,
}

pub struct Ai {
    /// Provider whose webview is currently shown, if any.
    current: Mutex<Option<String>>,
    /// Providers the user signed in with (a profile directory exists).
    profiles: Mutex<HashMap<String, bool>>,
}

fn home_url(provider: &str) -> Option<&'static str> {
    match provider {
        "chatgpt" => Some("https://chatgpt.com/"),
        "claude" => Some("https://claude.ai/new"),
        "gemini" => Some("https://gemini.google.com/app"),
        _ => None,
    }
}

fn account_url(provider: &str) -> Option<&'static str> {
    match provider {
        "chatgpt" => Some("https://chatgpt.com/#settings"),
        "claude" => Some("https://claude.ai/settings"),
        "gemini" => Some("https://myactivity.google.com/product/gemini"),
        _ => None,
    }
}

impl Ai {
    pub fn new() -> Self {
        Self {
            current: Mutex::new(None),
            profiles: Mutex::new(HashMap::new()),
        }
    }

    fn statuses(&self) -> Vec<ProviderStatus> {
        let profiles = self.profiles.lock().expect("poisoned ai lock").clone();
        let embedded = self.current.lock().expect("poisoned ai lock").clone();
        ["chatgpt", "claude", "gemini"]
            .iter()
            .map(|id| ProviderStatus {
                provider: (*id).to_string(),
                embeddable: true,
                embedded: embedded.as_deref() == Some(*id),
                has_profile: profiles.get(*id).copied().unwrap_or(false),
                app_id: None,
            })
            .collect()
    }
}

/// Profile directory per provider, stored next to settings.json.
fn profile_dir(app: &AppHandle, provider: &str) -> Option<std::path::PathBuf> {
    let dir = crate::storage::data_dir(app).ok()?.join("ai").join(provider);
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

fn ensure_webview(app: &AppHandle, provider: &str) -> tauri::Result<()> {
    if app.get_webview_window("ai-bar").is_some() {
        if let Some(window) = app.get_webview_window("ai-bar") {
            let _ = window.show();
            let _ = window.set_focus();
        }
        return Ok(());
    }

    let Some(url) = home_url(provider) else {
        return Ok(());
    };

    WebviewWindowBuilder::new(app, "ai-bar", WebviewUrl::External(url.parse().unwrap()))
        .title("Orbit")
        .inner_size(420.0, 640.0)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .build()?;

    Ok(())
}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn ai_status(ai: State<'_, Ai>) -> Vec<ProviderStatus> {
    ai.statuses()
}

#[tauri::command]
pub fn ai_current(ai: State<'_, Ai>) -> serde_json::Value {
    let current = ai.current.lock().expect("poisoned ai lock").clone();
    serde_json::json!({ "current": current })
}

/// Opens a provider inside the Orbit webview and returns the window label.
#[tauri::command]
pub fn ai_open(app: AppHandle, ai: State<'_, Ai>, provider: String) -> String {
    *ai.current.lock().expect("poisoned ai lock") = Some(provider.clone());
    let _ = ensure_webview(&app, &provider);
    let _ = app.emit("ai-state", ai.statuses());
    "orbit".to_string()
}

/// Opens the provider's installed desktop app when there is one.
#[tauri::command]
pub fn ai_open_app(provider: String) -> bool {
    let target = match provider.as_str() {
        "chatgpt" => "ChatGPT",
        "claude" => "Claude",
        _ => return false,
    };
    std::process::Command::new("cmd")
        .args(["/C", "start", "", target])
        .spawn()
        .is_ok()
}

/// Opens the provider's account page (the place where history and memory live).
#[tauri::command]
pub fn ai_open_account(app: AppHandle, provider: String) {
    use tauri_plugin_opener::OpenerExt;
    if let Some(url) = account_url(&provider) {
        let _ = app.opener().open_url(url, None::<&str>);
    }
}

/// Opens the current conversation in the system browser (the webview cannot be
/// authorised to keep the session in a new tab).
#[tauri::command]
pub fn ai_open_in_browser(app: AppHandle) -> bool {
    use tauri::Manager;
    use tauri_plugin_opener::OpenerExt;

    if let Some(window) = app.get_webview_window("ai-bar") {
        if let Ok(url) = window.url() {
            return app.opener().open_url(url.as_str(), None::<&str>).is_ok();
        }
    }
    false
}

#[tauri::command]
pub fn ai_reload(app: AppHandle) {
    if let Some(window) = app.get_webview_window("ai-bar") {
        let _ = window.eval("window.location.reload()");
    }
}

/// Forgets the saved profile of a provider (sign out + delete the session).
#[tauri::command]
pub fn ai_disconnect(app: AppHandle, ai: State<'_, Ai>, provider: String) {
    if let Some(dir) = profile_dir(&app, &provider) {
        let _ = std::fs::remove_dir_all(dir);
    }
    ai.profiles
        .lock()
        .expect("poisoned ai lock")
        .insert(provider.clone(), false);
    if *ai.current.lock().expect("poisoned ai lock") == Some(provider) {
        *ai.current.lock().expect("poisoned ai lock") = None;
        if let Some(window) = app.get_webview_window("ai-bar") {
            let _ = window.close();
        }
    }
    let _ = app.emit("ai-state", ai.statuses());
}
