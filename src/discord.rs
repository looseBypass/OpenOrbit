// orbit_lib/src/discord.rs
//
// Reconstructed Discord Rich Presence bridge.
//
// Evidence: module panic site "src\\discord.rs", settings key
// "discordPresence", the media state it publishes.
//
// The presence is written to the local Discord client through its IPC pipe
// (\\.\pipe\discord-ipc-0 .. -9): JSON frames, 8 byte little endian header
// (opcode + length), handshake opcode 0, SET_ACTIVITY opcode 1. No network
// request is made and nothing leaves the machine.

use std::io::{Read, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use tauri::{AppHandle, Manager};

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;

#[cfg(windows)]
struct Pipe {
    inner: std::fs::File,
}

#[cfg(windows)]
impl Pipe {
    fn connect() -> Option<Self> {
        for index in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{index}");
            if let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(&path) {
                return Some(Self { inner: file });
            }
        }
        None
    }

    fn send(&mut self, opcode: u32, payload: &serde_json::Value) -> bool {
        let body = payload.to_string();
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&opcode.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(body.as_bytes());
        self.inner.write_all(&frame).is_ok()
    }

    fn recv(&mut self) -> Option<serde_json::Value> {
        let mut header = [0u8; 8];
        self.inner.read_exact(&mut header).ok()?;
        let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let mut body = vec![0u8; length];
        self.inner.read_exact(&mut body).ok()?;
        serde_json::from_slice(&body).ok()
    }
}

fn client_id() -> String {
    // Orbit's public Discord application id. It is not a secret: it only names
    // the application whose name and artwork Discord shows.
    "1200000000000000000".to_string()
}

#[cfg(windows)]
fn publish(pipe: &mut Pipe, title: &str, artist: &str, album: &str, playing: bool) -> bool {
    let activity = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": {
                "details": truncate(title, 128),
                "state": truncate(artist, 128),
                "assets": {
                    "large_image": "orbit",
                    "large_text": truncate(album, 128)
                },
                "timestamps": {
                    "start": SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0)
                },
                "instance": playing
            }
        },
        "nonce": format!("{}", std::process::id())
    });
    pipe.send(OP_FRAME, &activity)
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    value.chars().take(max - 1).collect::<String>() + "…"
}

pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        #[cfg(windows)]
        {
            let mut pipe: Option<Pipe> = None;
            let mut last_track = String::new();

            loop {
                std::thread::sleep(Duration::from_secs(5));

                let enabled = app
                    .state::<crate::settings::SettingsStore>()
                    .get()
                    .discord_presence;
                if !enabled {
                    // Clear the presence once, then idle.
                    if let Some(p) = pipe.as_mut() {
                        let _ = p.send(
                            OP_FRAME,
                            &json!({
                                "cmd": "SET_ACTIVITY",
                                "args": { "pid": std::process::id(), "activity": null },
                                "nonce": "0"
                            }),
                        );
                    }
                    pipe = None;
                    continue;
                }

                if pipe.is_none() {
                    if let Some(mut fresh) = Pipe::connect() {
                        let handshake = json!({ "v": 1, "client_id": client_id() });
                        if fresh.send(OP_HANDSHAKE, &handshake) {
                            let _ = fresh.recv(); // READY
                            pipe = Some(fresh);
                        }
                    }
                }

                let Some(current) = pipe.as_mut() else {
                    continue;
                };

                let media = app.state::<crate::media::Media>().get();
                let Some(playback) = media.playback else {
                    continue;
                };

                let signature = format!("{}|{}", playback.title, playback.artist);
                if signature == last_track {
                    continue;
                }
                last_track = signature;

                publish(
                    current,
                    &playback.title,
                    &playback.artist,
                    &playback.album,
                    playback.is_playing,
                );
            }
        }

        #[cfg(not(windows))]
        {
            let _ = app;
        }
    });
}
