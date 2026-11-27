// Prevents an extra console window on Windows in release. DO NOT REMOVE.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Chromium re-launches this executable for its renderer, GPU and utility
// processes; this attribute routes those to CEF before any app code runs.
#[tauri_runtime_cef::cef_entry_point]
fn main() {
    reelhouse_client_lib::run();
}
