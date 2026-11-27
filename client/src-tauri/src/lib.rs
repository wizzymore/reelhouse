//! Reelhouse desktop client: the shared web UI running in a bundled Chromium
//! (CEF), plus native LAN discovery.

use std::time::Duration;

use api_types::DiscoveredServer;
use tauri::{WebviewUrl, WebviewWindowBuilder};
use tauri_runtime_cef::cef::{ContentSettingTypes, ContentSettingValues};
use tauri_runtime_cef::{AutoplayPolicy, Cef};

/// Find Reelhouse servers on the LAN (mDNS + UDP broadcast).
#[tauri::command]
async fn discover_servers(timeout_ms: Option<u64>) -> Result<Vec<DiscoveredServer>, String> {
    let timeout = Duration::from_millis(timeout_ms.unwrap_or(2500).clamp(300, 10_000));
    tauri::async_runtime::spawn_blocking(move || discovery::browse(timeout))
        .await
        .map_err(|e| e.to_string())
}

pub fn run() {
    let cef = Cef::default()
        // A media player: start playback without waiting for a click.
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
        );

    tauri::Builder::default()
        .runtime(cef)
        .invoke_handler(tauri::generate_handler![discover_servers])
        .setup(|app| {
            let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Reelhouse")
                .inner_size(1280.0, 800.0)
                .min_inner_size(720.0, 480.0);
            // Mirror the UI's console to the terminal in development builds.
            #[cfg(debug_assertions)]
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
