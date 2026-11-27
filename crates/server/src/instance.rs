//! The background instance: starting it detached, finding it, stopping it.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use api_types::ServerInfo;
use serde::{Deserialize, Serialize};

use crate::server::ServerOptions;

/// Written by the background process so the CLI can find it.
#[derive(Serialize, Deserialize)]
pub struct InstanceFile {
    pub pid: u32,
    pub port: u16,
}

pub fn instance_path(data_dir: &Path) -> PathBuf {
    data_dir.join("server.json")
}

pub fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("reelhouse.log")
}

pub fn write_instance(data_dir: &Path, port: u16) -> Result<()> {
    let f = InstanceFile {
        pid: std::process::id(),
        port,
    };
    std::fs::write(instance_path(data_dir), serde_json::to_vec(&f)?)?;
    Ok(())
}

pub fn remove_instance(data_dir: &Path) {
    let _ = std::fs::remove_file(instance_path(data_dir));
}

/// A minimal HTTP/1.1 request to the server on this machine.
fn local_http(port: u16, method: &str, path: &str) -> Result<(u16, String)> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(700))?;
    s.set_read_timeout(Some(Duration::from_secs(30)))?;
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )?;
    let mut buf = String::new();
    s.read_to_string(&mut buf)?;
    let status = buf
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .context("bad HTTP response")?;
    let body = buf
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Ok((status, body))
}

/// The running server for these options, if any: `(port, info)`.
pub fn running(opts: &ServerOptions) -> Option<(u16, ServerInfo)> {
    let file_port = std::fs::read(instance_path(&opts.data_dir()))
        .ok()
        .and_then(|b| serde_json::from_slice::<InstanceFile>(&b).ok())
        .map(|f| f.port);
    for port in file_port.into_iter().chain([opts.port]) {
        if let Ok((200, body)) = local_http(port, "GET", "/api/info")
            && let Ok(info) = serde_json::from_str::<ServerInfo>(&body)
        {
            return Some((port, info));
        }
    }
    None
}

/// Start `reelhouse-server daemon` detached from this terminal and wait until
/// it answers.
pub fn spawn_background(opts: &ServerOptions) -> Result<(u16, ServerInfo)> {
    let exe = std::env::current_exe().context("locating the reelhouse-server binary")?;
    let mut cmd = Command::new(exe);
    cmd.arg("daemon")
        .args(opts.to_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own process group: Ctrl+C in this terminal doesn't reach it.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().context("starting the background server")?;

    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(found) = running(opts) {
            return Ok(found);
        }
        if let Ok(Some(status)) = child.try_wait() {
            bail!(
                "the background server exited ({status}); see {}",
                log_path(&opts.data_dir()).display()
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!(
        "the background server did not start within 30 s; see {}",
        log_path(&opts.data_dir()).display()
    )
}

/// Ask the running server to check for an update now.
pub fn update_check(port: u16) -> Result<api_types::UpdateStatus> {
    let (status, body) = local_http(port, "POST", "/api/update/check")?;
    if status != 200 {
        bail!("update check failed ({status}): {body}");
    }
    Ok(serde_json::from_str(&body)?)
}

/// Ask the running server to install the update and wait until the new
/// version (`version`) answers.
pub fn update_install(port: u16, version: &str) -> Result<()> {
    let (status, body) = local_http(port, "POST", "/api/update/install")?;
    if status != 202 {
        bail!("the server refused to update ({status}): {body}");
    }
    // Downloading can take a while on a slow connection.
    let deadline = Instant::now() + Duration::from_secs(600);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        if let Ok((200, body)) = local_http(port, "GET", "/api/info")
            && serde_json::from_str::<ServerInfo>(&body).is_ok_and(|i| i.version == version)
        {
            return Ok(());
        }
        if let Ok((200, body)) = local_http(port, "GET", "/api/update")
            && let Ok(s) = serde_json::from_str::<api_types::UpdateStatus>(&body)
            && !s.installing
            && let Some(e) = s.error
        {
            bail!("update failed: {e}");
        }
    }
    bail!("the updated server did not come back within 10 minutes; see the log")
}

/// Ask the running server to quit and wait for it to go away.
pub fn stop(port: u16) -> Result<()> {
    let (status, body) = local_http(port, "POST", "/api/admin/shutdown")?;
    if status != 202 {
        bail!("the server refused to stop ({status}): {body}");
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if local_http(port, "GET", "/api/info").is_err() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!("the server is still running after 15 s")
}
