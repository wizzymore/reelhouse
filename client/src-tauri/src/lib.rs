//! Reelhouse desktop client: the shared web UI in the system webview
//! (WKWebView, WebView2, WebKitGTK), plus native LAN discovery.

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

/// No webview right-click menu (Back, Reload, Inspect…), which feels out of
/// place in an app. Text fields keep theirs for cut, copy and paste.
const NO_CONTEXT_MENU: &str = r#"
window.addEventListener("contextmenu", (e) => {
  const t = e.target;
  if (t instanceof Element && t.closest("input, textarea, [contenteditable]:not([contenteditable=false])")) return;
  e.preventDefault();
}, { capture: true });
"#;

pub fn run() {
    tauri::Builder::default()
        .runtime(tauri_runtime_wry::Wry::default())
        // Self-update from releases.eptic.ro (see `plugins.updater` in
        // tauri.conf.json); the UI asks before installing.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .invoke_handler(tauri::generate_handler![discover_servers])
        .setup(|app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Reelhouse")
                .inner_size(1280.0, 800.0)
                .min_inner_size(720.0, 480.0)
                .initialization_script(NO_CONTEXT_MENU)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Reelhouse");
}
