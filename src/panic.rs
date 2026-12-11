// orbit_lib/src/panic.rs
//
// Reconstructed from the "orbit::panic" panic-site string. The binary routes
// every panic through a hook that logs instead of showing a dialog; the app
// also records the panic message so the UI can show a readable error (the
// frontend strips "panicked", "os error", "HRESULT" and backtraces from
// messages before showing them, see assets/errors-*.js).

use std::panic;

pub fn install_panic_hook() {
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let message = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic payload".to_string()
        };

        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());

        crate::logging::error(&format!("panic at {location}: {message}"));

        // Keep the default behaviour in debug builds so `cargo run` still
        // prints a backtrace; release builds only log.
        if cfg!(debug_assertions) {
            default_hook(info);
        }
    }));
}
