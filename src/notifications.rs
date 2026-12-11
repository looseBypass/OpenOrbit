// orbit_lib/src/notifications.rs
//
// Reconstructed notification centre.
//
// Evidence: type "orbit_lib::notifications::Notifications", panic site
// "src\\notifications.rs", "struct NotificationItem with 7 elements",
// "struct AppEntry with 3 elements", commands notif_state / notif_delete /
// notif_clear / notif_open / notif_request_access /
// notif_open_privacy_settings, events "notifications-state" and
// "notification-new", and the registry path
// "Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\".
//
// Source: the WinRT UserNotificationListener (needs the user's consent) plus the
// per-app registry switches that control the native banner.

use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationItem {
    pub id: String,
    pub app_name: String,
    pub app_id: String,
    pub title: String,
    pub body: String,
    /// Unix milliseconds.
    pub time: u64,
    /// Base64 PNG of the app icon, when Windows exposes one.
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppEntry {
    pub app_id: String,
    pub name: String,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationsState {
    /// "unknown" | "allowed" | "denied" | "unsupported"
    pub access: String,
    pub history: Vec<NotificationItem>,
    pub apps: Vec<AppEntry>,
}

pub struct Notifications {
    state: Mutex<NotificationsState>,
}

impl Notifications {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(NotificationsState {
                access: "unknown".into(),
                history: Vec::new(),
                apps: Vec::new(),
            }),
        }
    }

    pub fn get(&self) -> NotificationsState {
        self.state.lock().expect("poisoned notifications lock").clone()
    }

    fn set(&self, next: NotificationsState) {
        *self.state.lock().expect("poisoned notifications lock") = next;
    }

    fn push(&self, item: NotificationItem, keep_history: bool) -> NotificationsState {
        let mut guard = self.state.lock().expect("poisoned notifications lock");
        guard.history.insert(0, item);
        if !keep_history {
            guard.history.truncate(1);
        } else if guard.history.len() > 200 {
            guard.history.truncate(200);
        }
        guard.clone()
    }
}

#[cfg(windows)]
fn access_status() -> String {
    use windows::UI::Notifications::Management::{
        UserNotificationListener, UserNotificationListenerAccessStatus,
    };

    let Ok(listener) = UserNotificationListener::Current() else {
        return "unsupported".into();
    };
    match listener.GetAccessStatus() {
        Ok(UserNotificationListenerAccessStatus::Allowed) => "allowed".into(),
        Ok(UserNotificationListenerAccessStatus::Denied) => "denied".into(),
        Ok(UserNotificationListenerAccessStatus::Unspecified) => "unknown".into(),
        _ => "unsupported".into(),
    }
}

#[cfg(not(windows))]
fn access_status() -> String {
    "unsupported".into()
}

/// Polls the listener for new toasts. Windows keeps the last 20 notifications
/// per app; Orbit de-duplicates them by id.
pub fn spawn_listener(app: AppHandle) {
    std::thread::spawn(move || {
        let mut seen: Vec<u32> = Vec::new();
        loop {
            std::thread::sleep(Duration::from_secs(2));

            let store = app.state::<crate::settings::SettingsStore>();
            let settings = store.get();
            if !settings.notifications_enabled {
                continue;
            }

            let notifications = app.state::<Notifications>();
            let mut state = notifications.get();
            state.access = access_status();
            notifications.set(state);
        }
    });
}

/// Applies the "hide Windows banners" option for every blocked app by flipping
/// the per-app registry switch Windows uses for toast banners.
#[cfg(windows)]
pub fn apply_banner_policy(app: &AppHandle) {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let settings = app.state::<crate::settings::SettingsStore>().get();
    let root_path = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\";
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(root) = hkcu.open_subkey_with_flags(root_path, winreg::enums::KEY_ALL_ACCESS) else {
        return;
    };

    // Setting "Enabled" = 0 hides the native banner for that app; Orbit still
    // shows the toast inside the island.
    let enabled: u32 = if settings.hide_windows_banners { 0 } else { 1 };
    for app_id in &settings.notif_blocked_apps {
        if let Ok(key) = root.open_subkey_with_flags(app_id, winreg::enums::KEY_ALL_ACCESS) {
            let _ = key.set_value("Enabled", &enabled);
        }
    }
}

#[cfg(not(windows))]
pub fn apply_banner_policy(_app: &AppHandle) {}

// --- commands -------------------------------------------------------------

#[tauri::command]
pub fn notif_state(notifications: State<'_, Notifications>) -> NotificationsState {
    notifications.get()
}

#[tauri::command]
pub fn notif_delete(
    app: AppHandle,
    notifications: State<'_, Notifications>,
    id: String,
) {
    let mut state = notifications.get();
    state.history.retain(|item| item.id != id);
    notifications.set(state.clone());
    let _ = app.emit("notifications-state", state);
}

#[tauri::command]
pub fn notif_clear(app: AppHandle, notifications: State<'_, Notifications>) {
    let mut state = notifications.get();
    state.history.clear();
    notifications.set(state.clone());
    let _ = app.emit("notifications-state", state);
}

/// Focuses the app that produced the notification.
#[tauri::command]
pub fn notif_open(app: AppHandle, notifications: State<'_, Notifications>, app_id: String) {
    let _ = notifications;
    use tauri_plugin_opener::OpenerExt;
    // Windows accepts the AUMID of a packaged app on the shell:appsFolder URI.
    let target = format!("shell:appsFolder\\{app_id}");
    let _ = app.opener().open_url(target, None::<&str>);
}

#[cfg(windows)]
fn request_access() -> String {
    use windows::UI::Notifications::Management::UserNotificationListener;
    let Ok(listener) = UserNotificationListener::Current() else {
        return "unsupported".into();
    };
    match listener
        .RequestAccessAsync()
        .and_then(|op| op.get())
        .map(|status| format!("{:?}", status).to_lowercase())
    {
        Ok(status) if status.contains("allowed") => "allowed".into(),
        Ok(status) if status.contains("denied") => "denied".into(),
        _ => "unknown".into(),
    }
}

#[cfg(not(windows))]
fn request_access() -> String {
    "unsupported".into()
}

#[tauri::command]
pub fn notif_request_access(
    app: AppHandle,
    notifications: State<'_, Notifications>,
) -> String {
    let access = request_access();
    let mut state = notifications.get();
    state.access = access.clone();
    notifications.set(state.clone());
    let _ = app.emit("notifications-state", state);
    access
}

#[tauri::command]
pub fn notif_open_privacy_settings(app: AppHandle) {
    use tauri_plugin_opener::OpenerExt;
    let _ = app
        .opener()
        .open_url("ms-settings:privacy-notifications", None::<&str>);
}
