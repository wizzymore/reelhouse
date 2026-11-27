// Prevents an extra console window on Windows in release. DO NOT REMOVE.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// On Linux the app runs on bundled Chromium (CEF), which re-launches this
// executable for its renderer, GPU and utility processes; the attribute routes
// those to CEF before any app code runs. macOS and Windows use the system
// webview and need nothing here.
#[cfg_attr(
    not(any(target_os = "macos", windows)),
    tauri_runtime_cef::cef_entry_point
)]
fn main() {
    reelhouse_client_lib::run();
}
