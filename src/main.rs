// orbit/src/main.rs
//
// Reconstructed entry point. The original binary keeps this file so small that
// only the panic hook and the single call into the library survive in the
// decompiled image (crate "orbit", module "orbit::panic").
//
// Windows release builds are GUI binaries (PE subsystem = WINDOWS), so no
// console is attached.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Installs the panic hook that writes to the log file instead of popping a
    // message box (see `orbit_lib::logging`). The hook name in the binary is
    // the crate root: "orbit::panic".
    orbit_lib::panic::install_panic_hook();
    orbit_lib::run();
}
