//! Reelhouse media server.

mod api;
mod hls;
mod jobs;
mod state;
mod stream;
mod watch;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result};
use api_types::{DEFAULT_HTTP_PORT, ServerInfo};
use axum::Router;
use clap::Parser;
use library::Db;
use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::state::{AppState, Inner};

#[derive(Parser, Debug)]
#[command(version, about = "Reelhouse: a local-network media server")]
struct Args {
    /// HTTP port. Clients find the server via mDNS, so users never type it.
    #[arg(long, env = "REELHOUSE_PORT", default_value_t = DEFAULT_HTTP_PORT)]
    port: u16,

    /// Name shown to clients (defaults to the machine's host name).
    #[arg(long, env = "REELHOUSE_NAME")]
    name: Option<String>,

    /// Where the database, thumbnails and optimized files live.
    #[arg(long, env = "REELHOUSE_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Serve the web UI from this folder instead of the `web/` folder the
    /// build places next to the binary.
    #[arg(long, env = "REELHOUSE_WEB_DIR")]
    web_dir: Option<PathBuf>,

    /// Hardware encoding: auto, none, videotoolbox, nvenc, qsv, vaapi.
    #[arg(long, env = "REELHOUSE_HWACCEL", default_value = "auto")]
    hwaccel: String,

    /// Don't announce on the LAN (mDNS + UDP discovery).
    #[arg(long)]
    no_discovery: bool,
}

fn default_data_dir() -> PathBuf {
    directories::ProjectDirs::from("", "", "reelhouse")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("reelhouse-data"))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tower_http=warn".into()),
        )
        .init();
    let args = Args::parse();

    let data_dir = args.data_dir.clone().unwrap_or_else(default_data_dir);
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
    let name = match (args.name.clone(), db.setting("server_name")?) {
        (Some(n), _) => n,
        (None, Some(n)) => n,
        (None, None) => host.trim_end_matches(".local").to_string(),
    };
    let info = ServerInfo {
        id,
        name,
        version: env!("CARGO_PKG_VERSION").into(),
        hostname: host,
        port: args.port,
    };

    let (encoders, ffmpeg_version) = tokio::join!(
        media::Encoders::detect(&args.hwaccel),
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
    }));

    jobs::start(state.clone());
    hls::HlsSessions::start_reaper(state.clone());
    state.watcher.start(state.clone());
    for lib in state.db.libraries()? {
        state.watcher.watch(lib.id, Path::new(&lib.path));
        // Catch up on changes made while the server was off.
        jobs::enqueue_scan(&state, lib.id)?;
    }

    let mut app = Router::new()
        .nest("/api", api::router())
        .with_state(state.clone());
    // The build script puts the UI in `web/` next to the binary.
    let web_dir = args.web_dir.clone().or_else(|| {
        std::env::current_exe()
            .ok()?
            .parent()
            .map(|p| p.join("web"))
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
        // LAN-only server: the Tauri client's origin (http://tauri.localhost)
        // and browsers on any machine on the network may call the API.
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http());

    let _announcer = if args.no_discovery {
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
                args.port
            );
        }
        a
    };

    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, args.port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(name = %info.name, id = %info.id, data = %data_dir.display(), "listening on http://{addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    // Stop live transcodes now rather than leaving ffmpeg running.
    state.hls.stop_all().await;
    tracing::info!("stopped");
    Ok(())
}

/// Ctrl+C, or SIGTERM (what `kill`, launchd and systemd send).
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
