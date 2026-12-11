// orbit_lib/src/lib.rs
//
// Reconstructed application wiring.
//
// The binary registers these managed states (their type names are still present
// in the data section):
//     orbit_lib::ai::Ai
//     orbit_lib::audio::Audio
//     orbit_lib::media::Media
//     orbit_lib::island::IslandState
//     orbit_lib::lyrics::LyricsCache
//     orbit_lib::battery::Battery
//     orbit_lib::updater::Updater
//     orbit_lib::settings::SettingsStore
//     orbit_lib::bluetooth::Bluetooth
//     orbit_lib::timers::Timers
//     orbit_lib::monitor::Monitor
// plus the tray icon and the single-instance lock.
//
// The plugin set is visible as well:
//     tauri_plugin_single_instance, tauri_plugin_autostart,
//     tauri_plugin_global_shortcut, tauri_plugin_opener, tauri_plugin_updater

pub mod ai;
pub mod app_volume;
pub mod audio;
pub mod battery;
pub mod bluetooth;
pub mod brightness;
pub mod discord;
pub mod hotkey;
pub mod island;
pub mod logging;
pub mod lyrics;
pub mod main_window;
pub mod media;
pub mod monitor;
pub mod notifications;
pub mod panic;
pub mod settings;
pub mod storage;
pub mod timers;
pub mod updater;

use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, RunEvent, WindowEvent};

use crate::settings::SettingsStore;

pub fn run() {
    logging::init();

    let builder = tauri::Builder::default()
        // A second launch focuses the running instance instead of starting a
        // second tray icon.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            main_window::show_or_create(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build());

    let app = builder
        .setup(|app| {
            let handle = app.handle().clone();

            // --- state -------------------------------------------------
            let settings = SettingsStore::load(&handle);
            app.manage(settings);
            app.manage(media::Media::new());
            app.manage(app_volume::Audio::new());
            app.manage(brightness::Brightness::new());
            app.manage(bluetooth::Bluetooth::new());
            app.manage(notifications::Notifications::new());
            app.manage(battery::Battery::new());
            app.manage(lyrics::LyricsCache::new());
            app.manage(ai::Ai::new());
            app.manage(timers::Timers::new());
            app.manage(monitor::Monitor::new());
            app.manage(island::IslandState::default());
            app.manage(updater::Updater::new());

            // --- windows ------------------------------------------------
            island::create_window(&handle)?;
            main_window::create(&handle)?;

            // --- tray ---------------------------------------------------
            build_tray(&handle)?;

            // --- background workers ------------------------------------
            spawn_workers(handle.clone());

            // Hides the Windows notification banners when the user asked for it.
            notifications::apply_banner_policy(&handle);

            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the dashboard keeps Orbit in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            // settings
            settings::get_settings,
            settings::update_settings,
            settings::reset_settings,
            // island / window / app
            island::set_island_idle,
            island::set_island_rect,
            main_window::open_main_window,
            main_window::quit_app,
            main_window::restart_app,
            main_window::shortcut_status,
            // timers
            timers::timers_state,
            timers::timer_create,
            timers::timer_start,
            timers::timer_pause,
            timers::timer_reset,
            timers::timer_add,
            timers::timer_delete,
            timers::timer_dismiss,
            // media
            media::media_state,
            media::media_command,
            media::media_seek,
            media::music_volume_get,
            media::music_volume_set,
            media::lyrics_get,
            // system monitors
            monitor::monitor_watch,
            monitor::monitor_snapshot,
            battery::battery_state,
            brightness::brightness_state,
            brightness::brightness_refresh,
            brightness::brightness_set,
            bluetooth::bt_state,
            bluetooth::bt_watch,
            bluetooth::bt_scan,
            bluetooth::bt_set_radio,
            bluetooth::bt_open_settings,
            // notifications
            notifications::notif_state,
            notifications::notif_delete,
            notifications::notif_clear,
            notifications::notif_open,
            notifications::notif_request_access,
            notifications::notif_open_privacy_settings,
            // ai hub
            ai::ai_status,
            ai::ai_current,
            ai::ai_open,
            ai::ai_open_app,
            ai::ai_open_account,
            ai::ai_open_in_browser,
            ai::ai_reload,
            ai::ai_disconnect,
            // updates
            updater::update_check,
            updater::update_install,
            updater::update_status,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Orbit");

    app.run(|_app, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            // Tray-only app: never exit because the last window closed.
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    // Labels come straight from the binary: "Apri Orbit", "Impostazioni…",
    // "Mostra / nascondi isola", "Cerca aggiornamenti…", "Esci da Orbit".
    let open = MenuItem::with_id(app, "open", "Apri Orbit", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Impostazioni…", true, None::<&str>)?;
    let toggle_island = MenuItem::with_id(
        app,
        "toggle-island",
        "Mostra / nascondi isola",
        true,
        None::<&str>,
    )?;
    let check_updates = MenuItem::with_id(
        app,
        "check-updates",
        "Cerca aggiornamenti…",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Esci da Orbit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &open,
            &settings,
            &toggle_island,
            &check_updates,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| tauri::Error::AssetNotFound("default window icon".into()))?;

    TrayIconBuilder::with_id("orbit-tray")
        .icon(icon)
        .tooltip("Orbit")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => main_window::show_or_create(app),
            "settings" => {
                main_window::show_or_create(app);
                let _ = app.emit("navigate", "settings");
            }
            "toggle-island" => {
                let store = app.state::<SettingsStore>();
                let mut current = store.get();
                current.island_visible = !current.island_visible;
                let visible = current.island_visible;
                store.update(serde_json::json!({ "islandVisible": visible }));
                island::set_visible(app, visible);
            }
            "check-updates" => {
                let _ = app.emit("update-check-requested", ());
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                main_window::show_or_create(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(())
}

/// Background loops. Each one only ticks while its feature is enabled in the
/// settings, which is why they are started once and read the store on every
/// iteration.
fn spawn_workers(app: tauri::AppHandle) {
    // Timer engine: 250 ms is the resolution the UI expects (it re-renders the
    // remaining time from `now`).
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            let timers = app.state::<timers::Timers>();
            timers::tick(&app, &timers);
        });
    }

    // Settings watcher: keeps the autostart entry and the global shortcut in
    // sync with the current settings document.
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(1_000));
            hotkey::reconcile(&app);
            let settings = app.state::<SettingsStore>().get();
            if settings.island_visible {
                island::set_visible(&app, true);
            }
        });
    }

    // System monitor sampler.
    monitor::spawn_sampler(app.clone());
    // Media session watcher (GlobalSystemMediaTransportControlsSessionManager).
    media::spawn_watcher(app.clone());
    // Notification listener.
    notifications::spawn_listener(app.clone());
    // Battery + Bluetooth watchers.
    battery::spawn_watcher(app.clone());
    bluetooth::spawn_watcher(app.clone());
    // Discord rich presence.
    discord::spawn(app);
}
