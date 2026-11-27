//! Reelhouse desktop client: the shared web UI plus native LAN discovery.
//!
//! The webview engine depends on the platform (see Cargo.toml): the system
//! webview on macOS and Windows, bundled Chromium (CEF) on Linux.

use std::time::Duration;

use api_types::DiscoveredServer;
use tauri::{WebviewUrl, WebviewWindowBuilder};

/// Find Reelhouse servers on the LAN (mDNS + UDP broadcast).
#[tauri::command]
async fn discover_servers(timeout_ms: Option<u64>) -> Result<Vec<DiscoveredServer>, String> {
    let timeout = Duration::from_millis(timeout_ms.unwrap_or(2500).clamp(300, 10_000));
    tauri::async_runtime::spawn_blocking(move || discovery::browse(timeout))
        .await
        .map_err(|e| e.to_string())
}

/// macOS / Windows: the system webview, which has the OS's H.264/HEVC/AAC decoders.
#[cfg(any(target_os = "macos", windows))]
fn runtime() -> tauri_runtime_wry::Wry {
    tauri_runtime_wry::Wry::default()
}

/// Linux: bundled Chromium, configured for a media player on the LAN.
#[cfg(not(any(target_os = "macos", windows)))]
fn runtime() -> tauri_runtime_cef::Cef {
    use tauri_runtime_cef::cef::{ContentSettingTypes, ContentSettingValues};
    use tauri_runtime_cef::{AutoplayPolicy, Cef};

    Cef::default()
        // Start playback without waiting for a click.
        .autoplay(AutoplayPolicy::NoUserGestureRequired)
        // The UI (http://tauri.localhost) talks to the server on a LAN
        // address. Don't let Chromium's Local Network Access checks prompt
        // for or block that.
        .default_content_setting(
            ContentSettingTypes::LOCAL_NETWORK_ACCESS,
            ContentSettingValues::ALLOW,
        )
        .default_content_setting(
            ContentSettingTypes::LOCAL_NETWORK,
            ContentSettingValues::ALLOW,
        )
}

pub fn run() {
    tauri::Builder::default()
        .runtime(runtime())
        .invoke_handler(tauri::generate_handler![discover_servers])
        .setup(|app| {
            let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Reelhouse")
                .inner_size(1280.0, 800.0)
                .min_inner_size(720.0, 480.0);
            // CEF: mirror the UI's console to the terminal in development builds.
            #[cfg(all(debug_assertions, not(any(target_os = "macos", windows))))]
            let builder = {
                use tauri_runtime_cef::WebviewWindowBuilderCefExt;
                builder.on_console_message(|m| eprintln!("[ui] {}", m.message))
            };
            builder.build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Reelhouse");
}
