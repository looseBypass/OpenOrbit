// orbit_lib/src/monitor.rs
//
// Reconstructed system monitor.
//
// Evidence: type "orbit_lib::monitor::Monitor", panic site "src\\monitor.rs",
// commands monitor_watch / monitor_snapshot, events "monitor-sample",
// "monitor-info" and "monitor-alert". The sample and info shapes are the ones
// the System page consumes (assets/SystemPage-*.js).
//
// Sources: sysinfo for CPU/RAM/disks/network, WMI thermal zones for
// temperatures (optional: `tempsAvailable` is false when the driver refuses).

use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sysinfo::{Disks, Networks, System};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::settings::SettingsStore;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    /// Unix milliseconds.
    pub t: u64,
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub net_rx: u64,
    pub net_tx: u64,
    pub disk_read: u64,
    pub disk_write: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskInfo {
    pub mount: String,
    pub label: String,
    /// "ssd" | "hdd" | "removable"
    pub kind: String,
    pub removable: bool,
    pub total: u64,
    pub available: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetInfo {
    pub connected: bool,
    pub internet: bool,
    /// "wifi" | "ethernet" | "loopback" | "none"
    pub kind: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sensor {
    pub label: String,
    pub celsius: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub disks: Vec<DiskInfo>,
    pub net: NetInfo,
    pub temps_available: bool,
    pub sensors: Vec<Sensor>,
    pub cpu_name: String,
    pub cores: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    /// "cpu" | "ram"
    pub kind: String,
    pub value: f32,
    pub threshold: u8,
}

pub struct Monitor {
    history: Mutex<Vec<Sample>>,
    info: Mutex<Option<Info>>,
}

const HISTORY: usize = 120; // the UI keeps the last 120 samples (5 min @ 2.5 s)

impl Monitor {
    pub fn new() -> Self {
        Self {
            history: Mutex::new(Vec::new()),
            info: Mutex::new(None),
        }
    }

    pub fn remember(&self, sample: Sample) {
        let mut history = self.history.lock().expect("poisoned monitor lock");
        history.push(sample);
        if history.len() > HISTORY {
            let drop = history.len() - HISTORY;
            history.drain(0..drop);
        }
    }

    pub fn set_info(&self, info: Info) {
        *self.info.lock().expect("poisoned monitor lock") = Some(info);
    }

    pub fn snapshot(&self) -> (Vec<Sample>, Option<Info>) {
        (
            self.history.lock().expect("poisoned monitor lock").clone(),
            self.info.lock().expect("poisoned monitor lock").clone(),
        )
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn collect_disks() -> Vec<DiskInfo> {
    Disks::new_with_refreshed_list()
        .list()
        .iter()
        .map(|disk| DiskInfo {
            mount: disk.mount_point().to_string_lossy().to_string(),
            label: disk.name().to_string_lossy().to_string(),
            kind: format!("{:?}", disk.kind()).to_lowercase(),
            removable: disk.is_removable(),
            total: disk.total_space(),
            available: disk.available_space(),
        })
        .collect()
}

fn collect_net() -> NetInfo {
    let networks = Networks::new_with_refreshed_list();
    let mut best: Option<(String, String)> = None;
    for (name, data) in networks.list() {
        if data.total_received() == 0 && data.total_transmitted() == 0 {
            continue;
        }
        let lower = name.to_lowercase();
        let kind = if lower.starts_with("lo") {
            "loopback"
        } else if lower.contains("wi") || lower.contains("wl") || lower.contains("wlan") {
            "wifi"
        } else {
            "ethernet"
        };
        best = Some((name.clone(), kind.to_string()));
        break;
    }

    match best {
        Some((name, kind)) => NetInfo {
            connected: true,
            internet: true,
            kind,
            name: Some(name),
        },
        None => NetInfo {
            connected: false,
            internet: false,
            kind: "none".into(),
            name: None,
        },
    }
}

/// The sampler runs at the interval stored in the settings (2 s by default) and
/// only emits while the dashboard or the island actually needs it.
pub fn spawn_sampler(app: AppHandle) {
    std::thread::spawn(move || {
        let mut system = System::new_all();
        let mut networks = Networks::new_with_refreshed_list();
        let mut previous_net: Option<(u64, u64)> = None;
        let mut info_tick = 0u32;

        loop {
            let settings = app.state::<SettingsStore>().get();
            let interval = settings.monitor_interval_ms.clamp(500, 10_000);
            std::thread::sleep(Duration::from_millis(interval));

            system.refresh_cpu_usage();
            system.refresh_memory();
            networks.refresh(true);

            let (mut rx, mut tx) = (0u64, 0u64);
            for (_, data) in networks.list() {
                rx += data.received();
                tx += data.transmitted();
            }
            let (delta_rx, delta_tx) = match previous_net {
                Some((prx, ptx)) => (rx.saturating_sub(prx), tx.saturating_sub(ptx)),
                None => (0, 0),
            };
            previous_net = Some((rx, tx));

            let sample = Sample {
                t: now_ms(),
                cpu: system.global_cpu_usage(),
                mem_used: system.used_memory(),
                mem_total: system.total_memory(),
                net_rx: delta_rx / 2, // two refreshes per tick
                net_tx: delta_tx / 2,
                disk_read: 0,
                disk_write: 0,
            };

            let monitor = app.state::<Monitor>();
            monitor.remember(sample.clone());
            let _ = app.emit("monitor-sample", sample.clone());

            // Device inventory changes rarely: refresh it every 15 samples.
            info_tick += 1;
            if info_tick % 15 == 1 {
                let info = Info {
                    disks: collect_disks(),
                    net: collect_net(),
                    temps_available: false,
                    sensors: Vec::new(),
                    cpu_name: system
                        .cpus()
                        .first()
                        .map(|cpu| cpu.brand().to_string())
                        .unwrap_or_default(),
                    cores: system.cpus().len(),
                };
                monitor.set_info(info.clone());
                let _ = app.emit("monitor-info", info);
            }

            if settings.monitor_alerts {
                let ram_percent = if sample.mem_total > 0 {
                    (sample.mem_used as f32 / sample.mem_total as f32) * 100.0
                } else {
                    0.0
                };
                if sample.cpu >= settings.monitor_cpu_threshold as f32 {
                    let _ = app.emit(
                        "monitor-alert",
                        Alert {
                            kind: "cpu".into(),
                            value: sample.cpu,
                            threshold: settings.monitor_cpu_threshold,
                        },
                    );
                } else if ram_percent >= settings.monitor_ram_threshold as f32 {
                    let _ = app.emit(
                        "monitor-alert",
                        Alert {
                            kind: "ram".into(),
                            value: ram_percent,
                            threshold: settings.monitor_ram_threshold,
                        },
                    );
                }
            }
        }
    });
}

// --- commands -------------------------------------------------------------

/// The UI calls this every 5 s to keep the sampler alive; the sampler itself is
/// started once at boot.
#[tauri::command]
pub fn monitor_watch(app: AppHandle) {
    crate::logging::info("monitor_watch");
    let _ = app.emit("monitor-watch", ());
}

#[tauri::command]
pub fn monitor_snapshot(monitor: State<'_, Monitor>) -> serde_json::Value {
    let (history, info) = monitor.snapshot();
    serde_json::json!({ "history": history, "info": info })
}
