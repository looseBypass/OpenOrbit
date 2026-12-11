# OpenOrbit

**A vibecoded Dynamic Island for Windows — reconstructed, stripped, and dissected.**

This repo is the recovered Rust/Tauri 2 backend of `orbit.exe` v1.5.0, originally shipped by `ImApon877/orbit`. The auto-updater config has been removed. What's left is the raw evidence of how it was built, and this README exists so you don't have to reverse-engineer it yourself to find out.

**Read this before you run it.** Nothing here is a bug report — it's a description of the architecture, and the architecture *is* the problem.

---

## The 30-second version

Orbit is a floating pill that shows your music, battery, notifications, and system stats, plus a button that opens ChatGPT in a webview. Under the hood it's ~20 Rust modules stitched together with:

- **8+ infinite `std::thread::sleep` loops** running forever, side by side, on separate OS threads
- A dependency list (`tokio`, `futures-util`, `crossbeam-channel`) that is **almost entirely decorative**
- Windows registry writes with `KEY_ALL_ACCESS` to hide your notification banners
- Bluetooth device detection by **string-matching Italian, English, and Chinese substrings**
- COM re-initialized on **every single brightness read**
- A hand-rolled Discord IPC client speaking raw named pipes with hand-packed 8-byte little-endian headers
- Italian strings hardcoded into the Rust source
- `std::sync::Mutex` everywhere, unwrapped with `.expect()`, so one panic poisons everything downstream

It works. That's the unsettling part.

---

## How it was actually assembled

### 1. Polling soup

The project pulls in async runtimes and then barely uses them. Instead, `src/lib.rs`, `monitor.rs`, `media.rs`, `notifications.rs`, `battery.rs`, `bluetooth.rs`, and `discord.rs` each spawn their own raw OS thread running the same shape:

```rust
loop {
    // do a thing
    std::thread::sleep(Duration::from_millis(N));
}
```

The tick rates, verbatim from the source:

| Interval | What it does |
| --- | --- |
| **250 ms** | Ticks the timer state machine |
| **1000 ms** | Reconciles global hotkeys *and* forcibly re-shows the island window |
| **2 s** | Polls notifications |
| **5 s** | Polls Discord over IPC |
| **10 s** | Polls Bluetooth |

That's five independent clocks with no coordination, no cancellation token, and no shutdown path. They just spin until the process dies.

The 1-second loop re-asserting window visibility is the tell: instead of reacting to the window being hidden, it just **re-shows it every second forever**, in case something hid it.

**Why it matters to you:** eight threads waking up constantly means constant wakeups on a laptop. The 250 ms loop alone fires 240 times a minute, all day.

---

### 2. The "AI Hub" is a webview with a URL in it

`src/ai.rs` opens a frameless `420x640` window pointed at `chatgpt.com`, `claude.ai/new`, or `gemini.google.com/app`. That's the entire feature.

Reloading is done by injecting JavaScript into the page:

```rust
window.eval("window.location.reload()")
```

And "Open desktop app" shells out to the OS:

```
cmd /C start "" ChatGPT
cmd /C start "" Claude
```

No API keys, no SDK, no native integration. It's a browser tab with a frame around it, and it will break whenever any of those three sites changes its layout or blocks embedded webviews.

---

### 3. It edits your registry to silence Windows

`src/notifications.rs` → `apply_banner_policy()` opens:

```
HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\<app_id>
```

with `KEY_ALL_ACCESS` and writes `Enabled = 0` to suppress native Windows banners for apps you've "blocked" in Orbit.

`KEY_ALL_ACCESS` when it only needs to write one DWORD is a permission grab, and the change is **global to Windows** — Orbit isn't filtering anything at runtime, it's reaching into the OS and switching banners off. Uninstall Orbit without cleaning up and those apps stay muted.

---

### 4. Hardware detection, done by hand

**Bluetooth (`src/bluetooth.rs`):** scrapes `HKLM\SYSTEM\CurrentControlSet\Enum\BTHENUM\Dev` directly and guesses device type by substring match against a hardcoded list mixing three languages:

```
"headphone", "cuffie", "耳机"
"mouse", "topo"
"tastiera"
```

No device-class API. If a manufacturer names a pair of headphones something the list doesn't contain, it becomes "unknown device." If a mouse ships with the word "topo" in its friendly name, it's a mouse by coincidence.

Worse: `bt_scan` doesn't actually scan. It spawns a thread that **sleeps 10 seconds** and then hides the UI spinner — so the loading animation is timed, not measured.

**Brightness (`src/brightness.rs`):** calls `COMLibrary::new()` and opens a fresh `ROOT\WMI` connection on **every single read and every single write**. WQL queries are built by string interpolation. Only internal laptop panels are supported; external monitors are silently ignored — with the display name hardcoded as `"Display integrato"`.

---

### 5. Italian, baked in

There is no localization layer in the backend. Strings live directly in the Rust:

- Tray menu (`src/lib.rs`): `"Apri Orbit"`, `"Impostazioni…"`, `"Mostra / nascondi isola"`, `"Cerca aggiornamenti…"`, `"Esci da Orbit"`
- Brightness label (`src/brightness.rs`): `"Display integrato"`
- Updater (`src/updater.rs`): `"Aggiornamenti non disponibili in questa versione."`

An English-speaking user gets an Italian tray menu and an Italian error message they can't act on.

---

### 6. Hand-rolled Discord IPC

`src/discord.rs` walks `\\.\pipe\discord-ipc-0` through `-9` manually, writes **raw 8-byte little-endian length-prefixed headers** by hand, and pushes your currently-playing media every 5 seconds.

No library, no protocol abstraction, no reconnect logic worth the name. If Discord updates its pipe handshake, this module is dead.

---

### 7. Mutex-everywhere, panic-anything

Every piece of managed Tauri state is a `std::sync::Mutex`, and every access looks like:

```rust
state.lock().expect("poisoned ...")
```

Which means **one panic in one of those eight worker threads poisons the lock**, and then every other thread touching that state panics on its next tick, cascading through the app. Meanwhile `src/panic.rs` installs a custom hook that writes the panic to disk instead of telling you — so the crash is silent, the app just stops updating, and the log file is the only witness.

---

## Module map

| File | What it does |
| --- | --- |
| `src/lib.rs` | App wiring, Tauri plugins, tray menu, command registration, thread spawners |
| `src/island.rs` | Transparent always-on-top `"island"` webview controller |
| `src/main_window.rs` | Dashboard lifecycle, quit/restart, shortcut status |
| `src/ai.rs` | Webview wrapper for ChatGPT / Claude / Gemini |
| `src/media.rs` | WinRT `GlobalSystemMediaTransportControls` bridge |
| `src/lyrics.rs` | LRCLIB (`lrclib.net/api`) synced LRC fetcher, 32-entry cache |
| `src/notifications.rs` | WinRT `UserNotificationListener` + registry banner hack |
| `src/bluetooth.rs` | WinRT radio toggle + registry-scraped paired devices |
| `src/brightness.rs` | WMI `WmiMonitorBrightness` control, internal displays only |
| `src/monitor.rs` | `sysinfo` CPU/RAM/disk/network sampler + WMI thermal zones |
| `src/battery.rs` | Battery status watcher |
| `src/discord.rs` | Raw named-pipe Discord Rich Presence bridge |
| `src/timers.rs` | 250 ms-ticked timer state machine |
| `src/audio.rs` / `src/app_volume.rs` | Windows audio / per-app volume |
| `src/settings.rs` / `src/storage.rs` | JSON persistence |
| `src/updater.rs` | Tauri updater commands (endpoint & pubkey stripped from `tauri.conf.json`) |
| `src/logging.rs` / `src/panic.rs` | File logger and silent panic hook |

---

## What this means for you

- **It will work** on the machine it was built on.
- **It will pollute your registry** in ways that outlive the install.
- **It will spin threads** whether the island is visible or not.
- **It will fail quietly.** Panics go to a log file, not a dialog.
- **It's not extensible.** Every integration is a scrape, a shell-out, a hardcoded string, or a hand-built protocol frame.

## Glossary, for the non-Rust readers

- **Polling loop** — asking "is it done yet?" on a timer instead of being told when something happens.
- **Mutex** — a lock so two threads don't touch the same data at once. Poisoned = a thread died while holding it, so nobody can trust the data anymore.
- **`KEY_ALL_ACCESS`** — asking the registry for full read/write/own permissions when you only need to write one value.
- **WMI / WinRT** — Windows' official interfaces for hardware and system info. The app uses both, then bypasses them where it's inconvenient.
- **`expect()`** — "unwrap this, and crash with this message if you can't."

---

**Bottom line:** a genuinely useful idea, assembled fast by gluing scrapers, shell commands, and registry edits to a webview — with the polish of a demo and the durability of one.