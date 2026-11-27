//! Start at login: a LaunchAgent on macOS, a per-user Run registry key on
//! Windows, an XDG autostart entry on Linux. The login item runs
//! `reelhouse-server daemon <options>`, i.e. the background server with its
//! tray icon.

use anyhow::{Context, Result};
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

const APP_NAME: &str = "reelhouse-server";

/// The program the login item starts.
fn login_exe() -> Result<std::path::PathBuf> {
    let exe = std::env::current_exe().context("locating the reelhouse-server binary")?;
    #[cfg(windows)]
    {
        // Not canonicalize(): on Windows it returns a `\\?\C:\…` path, which
        // Windows does not start from the Run key.
        //
        // reelhouse-server.exe is a console program: started directly at login
        // it shows a terminal window (and closing it stops the server). The
        // launcher next to it starts it without one.
        let launcher = exe.with_file_name("reelhouse-launcher.exe");
        Ok(if launcher.is_file() { launcher } else { exe })
    }
    #[cfg(not(windows))]
    Ok(exe.canonicalize().unwrap_or(exe))
}

/// The Run key value is one command line, and auto-launch joins it with
/// spaces as is: quote whatever needs it (e.g. `…\Reelhouse Server\…`).
fn quote(s: &str) -> String {
    if cfg!(windows) && (s.is_empty() || s.contains([' ', '\t', '"'])) {
        // Backslashes are only special before a quote (CommandLineToArgvW):
        // double a trailing run so `C:\dir\` doesn't escape the closing quote.
        let trailing = s.len() - s.trim_end_matches('\\').len();
        format!("\"{}{}\"", s.replace('"', "\\\""), "\\".repeat(trailing))
    } else {
        s.to_string()
    }
}

fn launcher(server_args: &[String]) -> Result<AutoLaunch> {
    let exe = login_exe()?;
    let mut args = vec!["daemon".to_string()];
    args.extend(server_args.iter().map(|a| quote(a)));
    // Always quoted on Windows (the path is the program, not an argument).
    let path = if cfg!(windows) {
        format!("\"{}\"", exe.display())
    } else {
        exe.to_string_lossy().into_owned()
    };
    AutoLaunchBuilder::new()
        .set_app_name(APP_NAME)
        .set_app_path(&path)
        .set_args(&args)
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
        .context("setting up the login item")
}

/// Windows: the login item made by an earlier version starts this install's
/// reelhouse-server.exe directly (a terminal window at login), or by a
/// `\\?\` path that Windows doesn't start at all (from any copy). Point it at
/// the launcher. Working login items of other copies (e.g. a development
/// build) are left alone.
#[cfg(windows)]
pub fn repair_legacy(server_args: &[String]) -> Result<()> {
    let Ok(value) = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .and_then(|k| k.get_string(APP_NAME))
    else {
        return Ok(());
    };
    let exe = std::env::current_exe()?;
    let ours = exe.to_string_lossy().to_lowercase();
    let current = value.to_lowercase();
    // Made by versions up to 0.1.1, and never worked: take it over.
    let unusable = current.starts_with(r"\\?\");
    let current = current.trim_start_matches('"').trim_start_matches(r"\\?\");
    if (unusable || current.starts_with(&ours))
        && exe.with_file_name("reelhouse-launcher.exe").is_file()
    {
        set(true, server_args)?;
    }
    Ok(())
}

pub fn is_enabled() -> bool {
    launcher(&[])
        .and_then(|l| Ok(l.is_enabled()?))
        .unwrap_or(false)
}

#[cfg(all(test, windows))]
mod tests {
    use super::quote;

    #[test]
    fn quotes_run_key_arguments() {
        assert_eq!(quote("--port"), "--port");
        assert_eq!(quote(r"C:\My Media"), r#""C:\My Media""#);
        assert_eq!(quote(r"C:\My Media\"), r#""C:\My Media\\""#);
        assert_eq!(quote(""), r#""""#);
    }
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
