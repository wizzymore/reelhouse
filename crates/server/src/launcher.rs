//! `reelhouse-launcher`: starts `reelhouse-server` (next to it) without a
//! terminal window, then exits.
//!
//! On Windows `reelhouse-server.exe` is a console program, so its CLI works
//! in a terminal. Started any other way, e.g. from the Start Menu or by the
//! login item, Windows would give it a terminal window, and closing that
//! window would stop the server. This launcher is a windowless (GUI
//! subsystem) program that the Start Menu shortcut and the login item use
//! instead.
//!
//! - no arguments: `reelhouse-server app` (open the web UI if the server is
//!   already running, else start it with its tray icon)
//! - otherwise the arguments are passed on, e.g. `daemon --port 7480` from
//!   the login item.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    let server = if cfg!(windows) {
        "reelhouse-server.exe"
    } else {
        "reelhouse-server"
    };
    let Some(exe) = std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name(server))
    else {
        return ExitCode::FAILURE;
    };

    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        args.push("app".into());
    }

    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP, as for `start`.
        cmd.creation_flags(0x0800_0000 | 0x0000_0200);
    }
    match cmd.spawn() {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
