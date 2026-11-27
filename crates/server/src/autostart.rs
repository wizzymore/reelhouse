//! Start at login: a LaunchAgent on macOS, a per-user Run registry key on
//! Windows, an XDG autostart entry on Linux. The login item runs
//! `reelhouse-server daemon <options>`, i.e. the background server with its
//! tray icon.

use anyhow::{Context, Result};
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

const APP_NAME: &str = "reelhouse-server";

fn launcher(server_args: &[String]) -> Result<AutoLaunch> {
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .context("locating the reelhouse-server binary")?;
    let mut args = vec!["daemon".to_string()];
    args.extend_from_slice(server_args);
    AutoLaunchBuilder::new()
        .set_app_name(APP_NAME)
        .set_app_path(&exe.to_string_lossy())
        .set_args(&args)
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
        .context("setting up the login item")
}

pub fn is_enabled() -> bool {
    launcher(&[])
        .and_then(|l| Ok(l.is_enabled()?))
        .unwrap_or(false)
}

/// Turn start-at-login on (for this binary with these server options) or off.
pub fn set(enabled: bool, server_args: &[String]) -> Result<()> {
    let l = launcher(server_args)?;
    if enabled {
        // Re-enable to refresh the binary path and options.
        if l.is_enabled().unwrap_or(false) {
            l.disable().ok();
        }
        l.enable().context("registering the login item")?;
    } else if l.is_enabled().unwrap_or(false) {
        l.disable().context("removing the login item")?;
    }
    Ok(())
}
