use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use api_types::{OptimizeProfile, ServerEvent, ServerInfo};
use library::Db;
use media::Encoders;
use tokio::sync::broadcast;

use crate::hls::HlsSessions;
use crate::jobs::Jobs;
use crate::watch::Watcher;

#[derive(Clone)]
pub struct AppState(pub Arc<Inner>);

pub struct Inner {
    pub db: Db,
    pub info: RwLock<ServerInfo>,
    pub encoders: Encoders,
    pub ffmpeg_version: Option<String>,
    pub data_dir: PathBuf,
    pub thumbs_dir: PathBuf,
    pub optimized_dir: PathBuf,
    pub events: broadcast::Sender<ServerEvent>,
    pub jobs: Jobs,
    pub watcher: Watcher,
    pub hls: HlsSessions,
    /// Cancelled to stop the server (tray "Quit", `reelhouse-server stop`).
    pub shutdown: tokio_util::sync::CancellationToken,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl Inner {
    pub fn emit(&self, e: ServerEvent) {
        // No subscribers is fine.
        let _ = self.events.send(e);
    }

    pub fn default_profile(&self) -> OptimizeProfile {
        self.db
            .setting("default_optimize_profile")
            .ok()
            .flatten()
            .and_then(|s| OptimizeProfile::parse(&s))
            .unwrap_or(OptimizeProfile::H264Aac)
    }

    pub fn info(&self) -> ServerInfo {
        self.info.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
