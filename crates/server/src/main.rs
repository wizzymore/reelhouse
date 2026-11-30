//! Reelhouse media server.
//!
//! `reelhouse-server` starts the server in the background with a tray icon
//! and returns, like Plex Media Server. `reelhouse-server run` keeps it in the
//! terminal instead, without a tray or a login item.

mod api;
mod autostart;
mod dlna;
mod hls;
mod instance;
mod jobs;
mod metadata;
mod notify;
mod server;
mod state;
mod stream;
mod tray;
mod update;
mod watch;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

use crate::server::ServerOptions;

/// Windows process flags for the background server: a console of its own
/// that is never shown (`CREATE_NO_WINDOW`), in its own process group so
/// Ctrl+C in the terminal that started it doesn't reach it.
///
/// Not `DETACHED_PROCESS`: a process without any console makes Windows open a
/// visible terminal window for every console program it starts (ffmpeg,
/// ffprobe), whereas children inherit the hidden console.
#[cfg(windows)]
pub const BACKGROUND_FLAGS: u32 = 0x0800_0000 /* CREATE_NO_WINDOW */ | 0x0000_0200 /* CREATE_NEW_PROCESS_GROUP */;

#[derive(Parser, Debug)]
#[command(
    version,
    about = "Reelhouse: a local-network media server",
    long_about = "Reelhouse: a local-network media server.\n\n\
        Without a command it starts in the background with a menu bar / tray icon (Open, Start at Login, \
        Quit) and returns, so the terminal can be closed. The first start also turns on start-at-login. \
        Use `run` to keep it in this terminal instead."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    opts: ServerOptions,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Start in the background with a tray icon, then return (the default).
    Start {
        /// Don't turn on start-at-login on the first start.
        #[arg(long)]
        no_autostart: bool,
    },
    /// Run in this terminal until Ctrl+C: no tray icon, no start-at-login.
    Run,
    /// Stop the background server.
    Stop,
    /// Stop the background server if it's running, then start it again (e.g.
    /// after rebuilding).
    Restart {
        /// Don't turn on start-at-login on the first start.
        #[arg(long)]
        no_autostart: bool,
    },
    /// Show whether the server is running.
    Status,
    /// Show, or turn on/off, starting the background server at login.
    Autostart {
        #[arg(value_enum)]
        state: Option<OnOff>,
    },
    /// Check for a newer release and install it (restarting the background
    /// server if it runs).
    Update {
        /// Only check; don't install.
        #[arg(long)]
        check: bool,
    },
    /// The background process itself (started by `start` and at login).
    #[command(hide = true)]
    Daemon,
    /// Opened like an app (Start Menu, `Reelhouse Server.app`): open the web
    /// UI if the server already runs, else become the background server.
    #[command(hide = true)]
    App,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum OnOff {
    On,
    Off,
}

/// Login items (launchd, the Windows Run key, XDG autostart) start programs
/// with a minimal PATH that usually lacks where ffmpeg is installed (e.g.
/// Homebrew's /opt/homebrew/bin). Add the usual locations so ffmpeg is found
/// no matter how the server was started.
///
/// Packaged builds ship ffmpeg/ffprobe next to the server binary; that copy
/// goes first, so the server behaves the same on every machine.
fn extend_path_for_ffmpeg() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&current).collect();
    let exe_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
        .filter(|d| d.join(exe_name).is_file())
    {
        dirs.retain(|d| d != &dir);
        dirs.insert(0, dir);
    }
    let mut extra = vec![
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/bin",
        "/snap/bin",
    ]
    .into_iter()
    .map(std::path::PathBuf::from)
    .collect::<Vec<_>>();
    if let Some(home) = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()) {
        extra.push(home.join(".local/bin"));
    }
    for d in extra {
        if d.is_dir() && !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    if let Ok(path) = std::env::join_paths(dirs)
        && path != current
    {
        // SAFETY: called first thing in main, before any other thread exists.
        unsafe { std::env::set_var("PATH", path) };
    }
}

/// Running from inside a macOS app bundle (`Reelhouse Server.app`)?
fn in_app_bundle() -> bool {
    std::env::current_exe()
        .map(|e| e.to_string_lossy().contains(".app/Contents/MacOS/"))
        .unwrap_or(false)
}

fn main() -> Result<()> {
    extend_path_for_ffmpeg();
    // Old macOS versions pass a `-psn_…` process serial number to apps
    // launched from Finder; it isn't ours to parse.
    let cli =
        Cli::parse_from(std::env::args_os().filter(|a| !a.to_string_lossy().starts_with("-psn_")));
    let opts = cli.opts;
    let command = match cli.command {
        Some(c) => c,
        // Double-clicked `Reelhouse Server.app`: no terminal to return to.
        None if in_app_bundle() => return app_launch(opts),
        None => Command::Start {
            no_autostart: false,
        },
    };
    match command {
        Command::Start { no_autostart } => start(&opts, no_autostart),
        Command::Restart { no_autostart } => {
            if let Some((port, _)) = instance::running(&opts) {
                print!("Stopping Reelhouse… ");
                instance::stop(port)?;
                println!("done.");
            }
            start(&opts, no_autostart)
        }
        Command::Run => {
            init_logging(None);
            if let Some((port, _)) = instance::running(&opts) {
                anyhow::bail!(
                    "Reelhouse is already running in the background on port {port}; stop it with `reelhouse-server stop`"
                );
            }
            update::cleanup_after_update();
            runtime()?.block_on(server::serve(opts, CancellationToken::new(), |_| {}))?;
            if update::take_restart_exe().is_some() {
                println!(
                    "Reelhouse was updated. Run `reelhouse-server run` again to start the new version."
                );
            }
            Ok(())
        }
        Command::Stop => match instance::running(&opts) {
            Some((port, _)) => {
                instance::stop(port)?;
                println!("Reelhouse stopped.");
                Ok(())
            }
            None => {
                println!("Reelhouse is not running.");
                Ok(())
            }
        },
        Command::Status => {
            match instance::running(&opts) {
                Some((port, info)) => {
                    println!(
                        "Reelhouse \"{}\" is running: http://localhost:{port}",
                        info.name
                    )
                }
                None => println!("Reelhouse is not running."),
            }
            println!(
                "Start at login: {}",
                if autostart::is_enabled() { "on" } else { "off" }
            );
            println!("Log: {}", instance::log_path(&opts.data_dir()).display());
            Ok(())
        }
        Command::Autostart { state } => {
            if let Some(s) = state {
                autostart::set(matches!(s, OnOff::On), &opts.to_args())?;
                mark_autostart_configured(&opts);
            }
            println!(
                "Start at login: {}",
                if autostart::is_enabled() { "on" } else { "off" }
            );
            Ok(())
        }
        Command::Update { check } => update_command(&opts, check),
        Command::Daemon => daemon(opts),
        Command::App => app_launch(opts),
    }
}

/// `reelhouse-server update [--check]`: through the running background
/// server if there is one (it restarts itself), else directly.
fn update_command(opts: &ServerOptions, check_only: bool) -> Result<()> {
    if let Some(off) = update::off_reason() {
        anyhow::bail!(match off {
            api_types::UpdatesOff::Development => "self-update is off for development builds",
            api_types::UpdatesOff::Platform =>
                "self-update is off on this platform: update with your package manager",
            api_types::UpdatesOff::Disabled => "self-update is off (REELHOUSE_DISABLE_UPDATES)",
        });
    }
    if let Some((port, _)) = instance::running(opts) {
        let status = instance::update_check(port)?;
        let Some(u) = status.available else {
            println!("Reelhouse {} is up to date.", status.current_version);
            return Ok(());
        };
        println!(
            "Update available: {} → {}",
            status.current_version, u.version
        );
        if check_only {
            return Ok(());
        }
        print!("Installing and restarting… ");
        instance::update_install(port, &u.version)?;
        println!("done. Reelhouse {} is running.", u.version);
        return Ok(());
    }
    let rt = runtime()?;
    let Some(u) = rt.block_on(update::check())? else {
        println!("Reelhouse {} is up to date.", env!("CARGO_PKG_VERSION"));
        return Ok(());
    };
    println!(
        "Update available: {} → {}",
        env!("CARGO_PKG_VERSION"),
        u.version
    );
    if check_only {
        return Ok(());
    }
    rt.block_on(update::install(&opts.data_dir()))?;
    update::take_restart_exe();
    println!("Installed Reelhouse {}.", u.version);
    Ok(())
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the async runtime")
}

/// Logs go to the terminal, or to `file` for the background process.
fn init_logging(file: Option<&std::path::Path>) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tower_http=warn".into());
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let opened = file.and_then(|p| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .ok()
    });
    match opened {
        Some(f) => builder
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(f))
            .init(),
        None => builder.init(),
    }
}

/// Marker so start-at-login is only switched on automatically once: after
/// that, the user's choice (tray or `autostart off`) sticks.
fn autostart_marker(opts: &ServerOptions) -> std::path::PathBuf {
    opts.data_dir().join("autostart-configured")
}

fn mark_autostart_configured(opts: &ServerOptions) {
    let _ = std::fs::create_dir_all(opts.data_dir());
    let _ = std::fs::write(autostart_marker(opts), b"");
}

fn start(opts: &ServerOptions, no_autostart: bool) -> Result<()> {
    let (port, info) = match instance::running(opts) {
        Some(found) => {
            println!("Reelhouse is already running.");
            found
        }
        None => {
            std::fs::create_dir_all(opts.data_dir())?;
            print!("Starting Reelhouse in the background… ");
            let found = instance::spawn_background(opts)?;
            println!("done.");
            found
        }
    };
    println!("  Server: {}", info.name);
    println!("  Open:   http://localhost:{port}");

    if !no_autostart && !autostart_marker(opts).exists() {
        match autostart::set(true, &opts.to_args()) {
            Ok(()) => println!(
                "  Start at login: on (change it from the tray icon or `reelhouse-server autostart off`)"
            ),
            Err(e) => eprintln!("  Could not turn on start at login: {e:#}"),
        }
        mark_autostart_configured(opts);
    }
    println!(
        "It keeps running after you close this terminal. Quit it from the tray icon or `reelhouse-server stop`."
    );
    Ok(())
}

/// Launched as `Reelhouse Server.app` (Finder, Launchpad, Spotlight). Like
/// Plex: if the server is already running, opening the app again opens the
/// web UI; otherwise it becomes the background server with its menu bar icon.
fn app_launch(opts: ServerOptions) -> Result<()> {
    if let Some((port, _)) = instance::running(&opts) {
        let _ = open::that_detached(format!("http://localhost:{port}"));
        return Ok(());
    }
    if !autostart_marker(&opts).exists() {
        // First launch: start at login, as with `start` (logged, since there
        // is no terminal).
        let _ = autostart::set(true, &opts.to_args());
        mark_autostart_configured(&opts);
    }
    daemon(opts)
}

/// The background process: server on a worker thread, tray on the main thread.
fn daemon(opts: ServerOptions) -> Result<()> {
    let data_dir = opts.data_dir();
    std::fs::create_dir_all(&data_dir)?;
    init_logging(Some(&instance::log_path(&data_dir)));
    if let Some((port, _)) = instance::running(&opts) {
        tracing::info!("already running on port {port}; exiting");
        return Ok(());
    }

    update::cleanup_after_update();

    // Login items made by earlier versions start reelhouse-server.exe itself,
    // which shows a terminal window; point them at the windowless launcher.
    #[cfg(windows)]
    if let Err(e) = autostart::repair_legacy(&opts.to_args()) {
        tracing::warn!("could not update the login item: {e:#}");
    }

    // A background server must not be throttled by App Nap (it would stall
    // streams, scans and the tray). Held for the life of the process.
    #[cfg(target_os = "macos")]
    let _no_app_nap = {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
        NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &NSString::from_str("Reelhouse media server"),
        )
    };

    let shutdown = CancellationToken::new();
    let (stopped_tx, stopped_rx) = std::sync::mpsc::channel();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();

    let server = {
        let (opts, shutdown) = (opts.clone(), shutdown.clone());
        std::thread::spawn(move || {
            let result = runtime().and_then(|rt| {
                rt.block_on(server::serve(opts, shutdown, |info| {
                    let _ = ready_tx.send(info.clone());
                }))
            });
            if let Err(e) = &result {
                tracing::error!("server stopped with an error: {e:#}");
            }
            let _ = stopped_tx.send(());
            result
        })
    };

    // Wait for the port to be bound (or the server to fail).
    let Ok(info) = ready_rx.recv() else {
        return server
            .join()
            .unwrap_or_else(|_| anyhow::bail!("server thread panicked"));
    };
    instance::write_instance(&data_dir, info.port)?;

    let cfg = tray::TrayConfig {
        server_name: info.name.clone(),
        port: info.port,
        server_args: opts.to_args(),
        data_dir: data_dir.clone(),
    };
    if let Err(e) = tray::run(cfg, shutdown.clone(), stopped_rx) {
        // E.g. a Linux machine without a desktop session: keep serving.
        tracing::warn!("no tray icon ({e:#}); running without one");
    }
    // Tray gone: either Quit, or the server already stopped. Wait for it.
    let result = server
        .join()
        .unwrap_or_else(|_| anyhow::bail!("server thread panicked"));
    instance::remove_instance(&data_dir);
    // An update was installed: start the new version in our place.
    if let Some(exe) = update::take_restart_exe() {
        tracing::info!("starting the updated server");
        update::spawn_detached(&exe, &opts.to_args())?;
        return Ok(());
    }
    result
}
