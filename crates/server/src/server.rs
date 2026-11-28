//! The HTTP server itself, independent of how it was launched (terminal,
//! background with a tray icon, or at login).

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result};
use api_types::{DEFAULT_HTTP_PORT, ServerInfo};
use axum::Router;
use clap::Args;
use library::Db;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::state::{AppState, Inner};
use crate::{api, dlna, hls, jobs, watch};

/// Options shared by every way of running the server. They can go before or
/// after the subcommand.
#[derive(Args, Debug, Clone)]
pub struct ServerOptions {
    /// HTTP port. Clients find the server via mDNS, so users never type it.
    #[arg(long, global = true, env = "REELHOUSE_PORT", default_value_t = DEFAULT_HTTP_PORT)]
    pub port: u16,

    /// Name shown to clients (defaults to the machine's host name).
    #[arg(long, global = true, env = "REELHOUSE_NAME")]
    pub name: Option<String>,

    /// Where the database, thumbnails, optimized files and logs live.
    #[arg(long, global = true, env = "REELHOUSE_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Serve the web UI from this folder instead of the `web/` folder the
    /// build places next to the binary.
    #[arg(long, global = true, env = "REELHOUSE_WEB_DIR")]
    pub web_dir: Option<PathBuf>,

    /// Hardware encoding: auto, none, videotoolbox, nvenc, qsv, vaapi.
    #[arg(long, global = true, env = "REELHOUSE_HWACCEL", default_value = "auto")]
    pub hwaccel: String,

    /// Don't announce on the LAN (mDNS + UDP discovery).
    #[arg(long, global = true)]
    pub no_discovery: bool,

    /// Don't act as a DLNA media server (for TVs' built-in media players).
    #[arg(long, global = true, env = "REELHOUSE_NO_DLNA")]
    pub no_dlna: bool,
}

impl ServerOptions {
    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.clone().unwrap_or_else(|| {
            directories::ProjectDirs::from("", "", "reelhouse")
                .map(|d| d.data_dir().to_path_buf())
                .unwrap_or_else(|| PathBuf::from("reelhouse-data"))
        })
    }

    /// The options as command-line arguments, so a background process (or the
    /// login item) runs with the same settings. Paths are made absolute.
    pub fn to_args(&self) -> Vec<String> {
        let abs = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
        let mut a = Vec::new();
        if self.port != DEFAULT_HTTP_PORT {
            a.extend(["--port".into(), self.port.to_string()]);
        }
        if let Some(n) = &self.name {
            a.extend(["--name".into(), n.clone()]);
        }
        if let Some(d) = &self.data_dir {
            a.extend(["--data-dir".into(), abs(d).display().to_string()]);
        }
        if let Some(d) = &self.web_dir {
            a.extend(["--web-dir".into(), abs(d).display().to_string()]);
        }
        if self.hwaccel != "auto" {
            a.extend(["--hwaccel".into(), self.hwaccel.clone()]);
        }
        if self.no_discovery {
            a.push("--no-discovery".into());
        }
        if self.no_dlna {
            a.push("--no-dlna".into());
        }
        a
    }
}

/// Run until `shutdown` is cancelled, Ctrl+C or SIGTERM. `on_ready` is called
/// once the port is bound.
pub async fn serve(
    opts: ServerOptions,
    shutdown: CancellationToken,
    on_ready: impl FnOnce(&ServerInfo),
) -> Result<()> {
    let data_dir = opts.data_dir();
    let thumbs_dir = data_dir.join("thumbnails");
    let optimized_dir = data_dir.join("optimized");
    for d in [&data_dir, &thumbs_dir, &optimized_dir] {
        std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    let db = Db::open(&data_dir.join("reelhouse.db"))?;

    let id = match db.setting("server_id")? {
        Some(id) => id,
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            db.set_setting("server_id", &id)?;
            id
        }
    };
    let host = hostname::get()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "reelhouse".into());
    let name = match (opts.name.clone(), db.setting("server_name")?) {
        (Some(n), _) => n,
        (None, Some(n)) => n,
        (None, None) => host.trim_end_matches(".local").to_string(),
    };
    let info = ServerInfo {
        id,
        name,
        version: env!("CARGO_PKG_VERSION").into(),
        hostname: host,
        port: opts.port,
    };

    // Bind before the slow parts, so a second instance fails fast.
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, opts.port));
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| {
        format!(
            "port {} is in use (is Reelhouse already running?)",
            opts.port
        )
    })?;

    let (encoders, ffmpeg_version) = tokio::join!(
        media::Encoders::detect(&opts.hwaccel),
        media::hw::ffmpeg_version()
    );
    if ffmpeg_version.is_none() {
        tracing::warn!("ffmpeg/ffprobe not found on PATH: install ffmpeg to scan and play media");
    }

    let (events, _) = broadcast::channel(256);
    let state = AppState(Arc::new(Inner {
        db,
        info: RwLock::new(info.clone()),
        encoders,
        ffmpeg_version,
        data_dir: data_dir.clone(),
        thumbs_dir,
        optimized_dir,
        events,
        jobs: jobs::Jobs::new(),
        watcher: watch::Watcher::new(),
        hls: hls::HlsSessions::new(data_dir.join("hls"))?,
        shutdown: shutdown.clone(),
    }));

    jobs::start(state.clone());
    hls::HlsSessions::start_reaper(state.clone());
    crate::update::start_checker(shutdown.clone());
    state.watcher.start(state.clone());
    for lib in state.db.libraries()? {
        state.watcher.watch(lib.id, Path::new(&lib.path));
        // Catch up on changes made while the server was off.
        jobs::enqueue_scan(&state, lib.id)?;
    }

    let mut api = Router::new().nest("/api", api::router());
    let mut ssdp = None;
    if !opts.no_dlna {
        let (routes, discovery) = dlna::start(&state, opts.port, shutdown.clone());
        api = api.nest("/dlna", routes);
        ssdp = Some(discovery);
    }
    let mut app = api.with_state(state.clone());
    // The build script puts the UI in `web/` next to the binary; in the macOS
    // app bundle it lives in `Contents/Resources/web`.
    let web_dir = opts.web_dir.clone().or_else(|| {
        let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
        [exe_dir.join("web"), exe_dir.join("../Resources/web")]
            .into_iter()
            .find(|d| d.join("index.html").is_file())
    });
    match web_dir.filter(|d| d.join("index.html").is_file()) {
        Some(dir) => {
            tracing::info!("serving web UI from {}", dir.display());
            let index = dir.join("index.html");
            app = app.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)));
        }
        None => tracing::warn!(
            "web UI not found next to the binary (was it built with REELHOUSE_SKIP_WEB_BUILD?); pass --web-dir to serve one"
        ),
    }
    let app = app
        // LAN-only server: the desktop app's origin and browsers on any
        // machine on the network may call the API.
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http());

    let _announcer = if opts.no_discovery {
        None
    } else {
        let a = discovery::Announcer::start(&info)
            .map_err(|e| tracing::warn!("LAN discovery disabled: {e:#}"))
            .ok();
        if a.is_some() {
            let host = discovery::mdns_host(&info.id);
            tracing::info!(
                "browsers on the LAN can open http://{}:{}",
                host.trim_end_matches('.'),
                opts.port
            );
        }
        a
    };

    tracing::info!(name = %info.name, id = %info.id, data = %data_dir.display(), "listening on http://{addr}");
    on_ready(&info);
    let serve = axum::serve(
        listener,
        // Connection info lets admin endpoints accept only local requests.
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(shutdown.clone()))
    .into_future();
    // Graceful shutdown waits for open connections to finish, and a video
    // being streamed or a TV that keeps one open can take forever: stopping
    // (Quit, an update's restart) mustn't hang on them. Past the grace
    // period, the rest are dropped.
    let grace = async {
        shutdown.cancelled().await;
        tokio::time::sleep(SHUTDOWN_GRACE).await;
    };
    tokio::select! {
        r = serve => r?,
        () = grace => tracing::info!(
            "connections still open {} s after stopping; closing them",
            SHUTDOWN_GRACE.as_secs()
        ),
    }
    // Stop live transcodes now rather than leaving ffmpeg running.
    state.hls.stop_all().await;
    // Let DLNA say goodbye so TVs drop us from their source lists.
    if let Some(ssdp) = ssdp {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), ssdp).await;
    }
    tracing::info!("stopped");
    Ok(())
}

/// How long stopping waits for open connections (streams, TVs) to finish.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// The token (tray "Quit", `reelhouse-server stop`), Ctrl+C, or SIGTERM
/// (what `kill`, launchd and systemd send). SIGHUP is ignored, so closing the
/// terminal that started the server doesn't stop it.
async fn shutdown_signal(token: CancellationToken) {
    wait_for_shutdown(&token).await;
    token.cancel();
}

async fn wait_for_shutdown(token: &CancellationToken) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        let mut hup = signal(SignalKind::hangup()).expect("SIGHUP handler");
        loop {
            tokio::select! {
                _ = token.cancelled() => break,
                _ = tokio::signal::ctrl_c() => break,
                _ = term.recv() => break,
                _ = hup.recv() => continue,
            }
        }
    }
    #[cfg(not(unix))]
    tokio::select! {
        _ = token.cancelled() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}
