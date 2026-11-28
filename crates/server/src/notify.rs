//! Desktop notifications from the background server (tray mode).
//!
//! - Windows: a toast. Toasts need an app identity (AppUserModelID); an app
//!   without an installer-made shortcut registers one under
//!   `HKCU\Software\Classes\AppUserModelId`, with the name and icon toasts show.
//! - macOS: Notification Center, as the app bundle when running from one.
//! - Linux: the desktop's notification service (D-Bus).

use std::path::Path;

/// App identity for notifications (also the macOS bundle identifier).
pub const APP_ID: &str = "app.reelhouse.server";
const APP_NAME: &str = "Reelhouse Server";

/// Show a notification without blocking the caller; failures are logged.
pub fn show(title: String, body: String, data_dir: &Path) {
    #[cfg(windows)]
    if let Err(e) = register_app_id(data_dir) {
        tracing::warn!("registering for notifications: {e:#}");
    }
    #[cfg(not(windows))]
    let _ = data_dir;

    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        use_app_bundle_identity();

        let mut n = notify_rust::Notification::new();
        n.summary(&title).body(&body).appname(APP_NAME);
        #[cfg(windows)]
        n.app_id(APP_ID);
        if let Err(e) = n.show() {
            tracing::warn!("showing a notification: {e}");
        }
    });
}

/// Register [`APP_ID`] for the current user, with the name and icon Windows
/// shows on its toasts. Idempotent.
#[cfg(windows)]
fn register_app_id(data_dir: &Path) -> anyhow::Result<()> {
    use anyhow::Context;

    let icon = data_dir.join("notification-icon.png");
    let png: &[u8] = include_bytes!("../../../client/src-tauri/icons/128x128.png");
    if std::fs::read(&icon).ok().as_deref() != Some(png) {
        std::fs::write(&icon, png).with_context(|| format!("writing {}", icon.display()))?;
    }
    let key = windows_registry::CURRENT_USER
        .create(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
        .context("creating the AppUserModelId key")?;
    key.set_string("DisplayName", APP_NAME)?;
    key.set_string("IconUri", icon.to_string_lossy().as_ref())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Shows a real notification: `cargo test -p reelhouse-server -- --ignored notify`.
    #[test]
    #[ignore]
    fn shows_a_notification() {
        let dir = std::env::temp_dir().join("reelhouse-notify-test");
        std::fs::create_dir_all(&dir).unwrap();
        super::show(
            "Reelhouse Server 9.9.9 is available".into(),
            "Test notification from cargo test.".into(),
            &dir,
        );
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
}

/// Post as the app bundle (its name and icon) when running from
/// `Reelhouse Server.app`; a plain binary keeps the default.
#[cfg(target_os = "macos")]
fn use_app_bundle_identity() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if matches!(
            crate::update::install_location(),
            Some(crate::update::Install::App(_))
        ) && let Err(e) = notify_rust::set_application(APP_ID)
        {
            tracing::warn!("notifications as {APP_ID}: {e}");
        }
    });
}
