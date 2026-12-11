// orbit_lib/src/logging.rs
//
// Reconstructed logger. The module string "orbit_lib::logging" and the panic
// message "orbit::panic" are both present; the app writes a rolling text log
// and keeps the console quiet in release builds.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn init() {
    let path = dirs_log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = LOG_PATH.set(path);
    info(&format!("Orbit {} starting", env!("CARGO_PKG_VERSION")));
}

fn dirs_log_path() -> PathBuf {
    // %LOCALAPPDATA%\com.orbit.island\orbit.log
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("com.orbit.island").join("orbit.log")
}

fn write(level: &str, message: &str) {
    let Some(path) = LOG_PATH.get() else {
        eprintln!("[{level}] {message}");
        return;
    };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let stamp = time::OffsetDateTime::now_local()
            .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        let _ = writeln!(file, "{stamp} [{level}] {message}");
    }
    if cfg!(debug_assertions) {
        eprintln!("[{level}] {message}");
    }
}

pub fn info(message: &str) {
    write("INFO", message);
}

pub fn warn(message: &str) {
    write("WARN", message);
}

pub fn error(message: &str) {
    write("ERROR", message);
}
