//! Self-update. The server checks releases.eptic.ro once a day; when a newer
//! release exists the tray shows a notification and "Install Update…", and
//! the web UI says so. Nothing is installed until asked (tray, web UI from the
//! local network, or `reelhouse-server update`). While installing, [`status`]
//! reports the stage and download progress (shown in the tray and web UI).
//!
//! Installing: download the package for this platform and install type
//! (macOS app bundle, or a folder with the binary), verify its SHA-256, swap
//! it in (the old files are kept as `*.old` until the next start), then the
//! background process restarts into the new version.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use api_types::{InstallStage, ServerUpdate, UpdateStatus, UpdatesOff};
use futures::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

pub const DEFAULT_BASE: &str = "https://releases.eptic.ro/reelhouse";
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default)]
struct State {
    available: Option<ServerUpdate>,
    last_checked: Option<i64>,
    installing: bool,
    stage: Option<InstallStage>,
    progress: Option<f32>,
    error: Option<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Set after a successful install: the binary to start in our place.
static RESTART_EXE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn base_url() -> String {
    std::env::var("REELHOUSE_UPDATE_URL").unwrap_or_else(|_| DEFAULT_BASE.into())
}

/// Package platform name, if we publish packages for this machine.
pub fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-intel"),
        ("windows", "x86_64") => Some("windows-x64"),
        _ => None,
    }
}

/// How this copy of the server is installed.
#[derive(Debug, Clone, PartialEq)]
pub enum Install {
    /// `Reelhouse Server.app` (macOS); the path of the bundle.
    App(PathBuf),
    /// A folder with the binary, web/ and ffmpeg (macOS tar.gz, Windows zip).
    Dir(PathBuf),
}

impl Install {
    fn kind(&self) -> &'static str {
        match self {
            Self::App(_) => "app",
            Self::Dir(_) => "cli",
        }
    }

    /// The server binary inside this install.
    fn exe(&self) -> PathBuf {
        let name = if cfg!(windows) {
            "reelhouse-server.exe"
        } else {
            "reelhouse-server"
        };
        match self {
            Self::App(app) => app.join("Contents/MacOS").join(name),
            Self::Dir(dir) => dir.join(name),
        }
    }
}

pub fn install_location() -> Option<Install> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .filter(|_| exe.to_string_lossy().contains(".app/Contents/MacOS/"));
    Some(match app {
        Some(app) => Install::App(app.to_path_buf()),
        None => Install::Dir(exe.parent()?.to_path_buf()),
    })
}

/// Updates are off for development builds (run from a cargo `target/`
/// folder), on platforms without packages, and with REELHOUSE_DISABLE_UPDATES.
pub fn enabled() -> bool {
    off_reason().is_none()
}

/// Why updates are off, if they are.
pub fn off_reason() -> Option<UpdatesOff> {
    let in_target = |p: &Path| p.components().any(|c| c.as_os_str() == "target");
    match install_location() {
        Some(Install::Dir(p) | Install::App(p)) if in_target(&p) => Some(UpdatesOff::Development),
        _ if platform().is_none() => Some(UpdatesOff::Platform),
        _ if std::env::var_os("REELHOUSE_DISABLE_UPDATES").is_some() => Some(UpdatesOff::Disabled),
        None => Some(UpdatesOff::Platform),
        Some(_) => None,
    }
}

pub fn status() -> UpdateStatus {
    with_state(|s| UpdateStatus {
        enabled: enabled(),
        off: off_reason(),
        current_version: VERSION.into(),
        available: s.available.clone(),
        last_checked: s.last_checked,
        installing: s.installing,
        install_stage: s.stage,
        progress: s.progress,
        error: s.error.clone(),
    })
}

fn set_stage(stage: Option<InstallStage>, progress: Option<f32>) {
    with_state(|s| {
        s.stage = stage;
        s.progress = progress;
    });
}

fn client() -> Result<reqwest::Client> {
    static PROVIDER: OnceLock<()> = OnceLock::new();
    PROVIDER.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    Ok(reqwest::Client::builder()
        .user_agent(format!(
            "reelhouse-server/{VERSION} ({})",
            platform().unwrap_or("unknown")
        ))
        .connect_timeout(Duration::from_secs(15))
        .build()?)
}

/// `1.2.3` / `v1.2.3-beta.1` → comparable parts. Pre-releases sort before
/// the release they lead up to.
fn parse_version(v: &str) -> Option<(u64, u64, u64, Option<String>)> {
    let v = v.trim().trim_start_matches('v');
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (v, None),
    };
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    Some((
        parts.next()??,
        parts.next().flatten().unwrap_or(0),
        parts.next().flatten().unwrap_or(0),
        pre,
    ))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (parse_version(candidate), parse_version(current)) else {
        return false;
    };
    match (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match (&a.3, &b.3) {
            (None, Some(_)) => true,
            (Some(x), Some(y)) => x > y,
            _ => false,
        },
    }
}

/// Ask the update server whether a newer release exists.
pub async fn check() -> Result<Option<ServerUpdate>> {
    let result = check_inner().await;
    with_state(|s| match &result {
        Ok(u) => {
            s.available = u.clone();
            s.last_checked = Some(library::now());
            s.error = None;
        }
        Err(e) => s.error = Some(format!("{e:#}")),
    });
    result
}

async fn check_inner() -> Result<Option<ServerUpdate>> {
    let platform = platform().context("no packages are published for this platform")?;
    let install = install_location().context("cannot locate the server binary")?;
    let url = format!(
        "{}/server/update/{platform}/{}/{VERSION}",
        base_url(),
        install.kind()
    );
    let res = client()?
        .get(&url)
        .send()
        .await
        .context("contacting the update server")?;
    if res.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    if !res.status().is_success() {
        bail!("update server answered {}", res.status());
    }
    let update: ServerUpdate = res.json().await.context("reading the update manifest")?;
    Ok(is_newer(&update.version, VERSION).then_some(update))
}

/// Run a check now and then once a day, until `shutdown`.
pub fn start_checker(shutdown: CancellationToken) {
    if !enabled() {
        tracing::info!("self-update disabled (development build or unsupported platform)");
        return;
    }
    tokio::spawn(async move {
        let mut wait = FIRST_CHECK_AFTER;
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = tokio::time::sleep(wait) => {}
            }
            match check().await {
                Ok(Some(u)) => tracing::info!("update available: {} → {}", VERSION, u.version),
                Ok(None) => tracing::debug!("up to date ({VERSION})"),
                Err(e) => tracing::warn!("update check failed: {e:#}"),
            }
            wait = CHECK_EVERY;
        }
    });
}

/// Download, verify and install the available update. On success the
/// caller should stop the server; [`take_restart_exe`] then says what to
/// start in its place.
pub async fn install(data_dir: &Path) -> Result<String> {
    if !enabled() {
        bail!("self-update is disabled for this build");
    }
    let update = match with_state(|s| s.available.clone()) {
        Some(u) => u,
        None => check().await?.context("already up to date")?,
    };
    let already = with_state(|s| {
        let already = std::mem::replace(&mut s.installing, true);
        if !already {
            s.stage = Some(InstallStage::Downloading);
            s.progress = None;
            s.error = None;
        }
        already
    });
    if already {
        bail!("an update is already being installed");
    }
    let result = install_inner(&update, data_dir).await;
    // On success the server restarts next; until then it stays "installing".
    with_state(|s| {
        if result.is_ok() {
            return;
        }
        s.installing = false;
        s.stage = None;
        s.progress = None;
        if let Err(e) = &result {
            s.error = Some(format!("{e:#}"));
        }
    });
    result.map(|()| update.version)
}

async fn install_inner(update: &ServerUpdate, data_dir: &Path) -> Result<()> {
    let install = install_location().context("cannot locate the server binary")?;
    let work = data_dir.join("updates");
    let _ = tokio::fs::remove_dir_all(&work).await;
    tokio::fs::create_dir_all(&work).await?;
    let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
    let package = work.join(format!("package.{ext}"));

    tracing::info!("downloading Reelhouse Server {}", update.version);
    let res = client()?
        .get(&update.url)
        .send()
        .await
        .context("downloading the update")?;
    if !res.status().is_success() {
        bail!("download failed: {}", res.status());
    }
    let total = res.content_length().or(update.size).filter(|&n| n > 0);
    let mut done: u64 = 0;
    set_stage(Some(InstallStage::Downloading), total.map(|_| 0.0));
    let mut file = tokio::fs::File::create(&package).await?;
    let mut hasher = Sha256::new();
    let mut body = res.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.context("downloading the update")?;
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        if let Some(total) = total {
            set_stage(
                Some(InstallStage::Downloading),
                Some((done as f32 / total as f32).min(1.0)),
            );
        }
    }
    file.flush().await?;
    drop(file);
    set_stage(Some(InstallStage::Installing), None);
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.eq_ignore_ascii_case(update.sha256.trim()) {
        bail!("the download is corrupt (SHA-256 mismatch); nothing was changed");
    }

    let staging = work.join("staging");
    tokio::fs::create_dir_all(&staging).await?;
    // bsdtar: on macOS, and on Windows 10+ (where it also reads .zip).
    let out = media::command("tar")
        .arg("-xf")
        .arg(&package)
        .arg("-C")
        .arg(&staging)
        .output()
        .await
        .context("running tar")?;
    if !out.status.success() {
        bail!(
            "unpacking failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    let exe = install.exe();
    let staging_clone = staging.clone();
    tokio::task::spawn_blocking(move || match &install {
        Install::App(app) => swap_app(app, &staging_clone),
        Install::Dir(dir) => swap_dir(dir, &staging_clone),
    })
    .await??;
    let _ = tokio::fs::remove_dir_all(&work).await;
    #[cfg(windows)]
    set_installed_version(&update.version);
    *RESTART_EXE.lock().unwrap_or_else(|e| e.into_inner()) = Some(exe);
    tracing::info!("installed Reelhouse Server {}; restarting", update.version);
    Ok(())
}

/// Installed with the Windows installer (packaging/windows/reelhouse-server.iss)?
/// Then keep the version in "Installed apps" current. Its `AppId` names the key.
#[cfg(windows)]
fn set_installed_version(version: &str) {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{5CFC9385-8070-4C82-8777-B56164132FC2}_is1";
    if let Ok(key) = windows_registry::CURRENT_USER
        .options()
        .read()
        .write()
        .open(KEY)
        && let Err(e) = key.set_string("DisplayVersion", version)
    {
        tracing::warn!("could not update the installed version: {e}");
    }
}

pub fn take_restart_exe() -> Option<PathBuf> {
    RESTART_EXE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn old_path(p: &Path) -> PathBuf {
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    p.with_file_name(name)
}

fn remove_any(p: &Path) {
    if p.is_dir() {
        let _ = std::fs::remove_dir_all(p);
    } else {
        let _ = std::fs::remove_file(p);
    }
}

/// Rename, or copy when the paths are on different volumes.
fn move_path(from: &Path, to: &Path) -> Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_all(from, to)?;
    remove_any(from);
    Ok(())
}

fn copy_all(from: &Path, to: &Path) -> Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(from, to).with_context(|| format!("copying to {}", to.display()))?;
    }
    Ok(())
}

/// Replace `<path>` with `new`, keeping the previous one as `<path>.old`.
/// Renaming works on a running executable (also on Windows).
fn replace(path: &Path, new: &Path) -> Result<()> {
    let old = old_path(path);
    remove_any(&old);
    if path.exists() {
        std::fs::rename(path, &old).with_context(|| format!("moving {} aside", path.display()))?;
    }
    if let Err(e) = move_path(new, path) {
        // Put the previous version back.
        if old.exists() {
            remove_any(path);
            let _ = std::fs::rename(&old, path);
        }
        return Err(e.context(format!("installing {}", path.display())));
    }
    Ok(())
}

fn swap_app(app: &Path, staging: &Path) -> Result<()> {
    let new = std::fs::read_dir(staging)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .context("the update package contains no .app")?;
    replace(app, &new)
}

fn swap_dir(dir: &Path, staging: &Path) -> Result<()> {
    let exe = Install::Dir(staging.to_path_buf()).exe();
    if !exe.is_file() {
        bail!("the update package contains no server binary");
    }
    for entry in std::fs::read_dir(staging)? {
        let entry = entry?;
        replace(&dir.join(entry.file_name()), &entry.path())?;
    }
    Ok(())
}

/// Remove what the previous update left behind (`*.old`), now that the old
/// version no longer runs.
pub fn cleanup_after_update() {
    match install_location() {
        Some(Install::App(app)) => remove_any(&old_path(&app)),
        Some(Install::Dir(dir)) => {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.filter_map(Result::ok) {
                    if e.file_name().to_string_lossy().ends_with(".old") {
                        remove_any(&e.path());
                    }
                }
            }
        }
        None => {}
    }
}

/// Start `exe` (the updated server) in the background, detached.
pub fn spawn_detached(exe: &Path, args: &[String]) -> Result<()> {
    let mut cmd = Command::new(exe);
    cmd.arg("daemon")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::BACKGROUND_FLAGS);
    }
    cmd.spawn().context("starting the updated server")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("v1.0.0", "0.9.0"));
        assert!(is_newer("1.0.0", "1.0.0-beta.2"));
        assert!(is_newer("1.0.0-beta.3", "1.0.0-beta.2"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[test]
    fn swaps_a_folder_install_and_keeps_old_files() {
        let root = std::env::temp_dir().join(format!("rh-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (install, staging) = (root.join("install"), root.join("staging"));
        std::fs::create_dir_all(install.join("web")).unwrap();
        std::fs::create_dir_all(staging.join("web")).unwrap();
        let exe = Install::Dir(install.clone()).exe();
        let new_exe = Install::Dir(staging.clone()).exe();
        std::fs::write(&exe, "old").unwrap();
        std::fs::write(install.join("web/index.html"), "old").unwrap();
        std::fs::write(&new_exe, "new").unwrap();
        std::fs::write(staging.join("web/index.html"), "new").unwrap();
        std::fs::write(staging.join("ffmpeg"), "ff").unwrap();

        swap_dir(&install, &staging).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(
            std::fs::read_to_string(install.join("web/index.html")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(install.join("ffmpeg")).unwrap(),
            "ff"
        );
        assert_eq!(std::fs::read_to_string(old_path(&exe)).unwrap(), "old");
        assert!(install.join("web.old/index.html").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
