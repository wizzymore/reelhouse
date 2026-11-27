//! Rescan a library a few seconds after files in it change.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::state::AppState;

const QUIET_PERIOD: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Watcher {
    inner: Arc<Mutex<Option<RecommendedWatcher>>>,
    roots: Arc<Mutex<HashMap<PathBuf, i64>>>,
    tx: mpsc::UnboundedSender<PathBuf>,
    rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<PathBuf>>>>,
}

impl Watcher {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let events_tx = tx.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && (ev.kind.is_create() || ev.kind.is_remove() || ev.kind.is_modify())
            {
                for p in ev.paths {
                    let _ = events_tx.send(p);
                }
            }
        })
        .map_err(|e| tracing::warn!("file watching disabled: {e}"))
        .ok();
        Self {
            inner: Arc::new(Mutex::new(watcher)),
            roots: Default::default(),
            tx,
            rx: Arc::new(Mutex::new(Some(rx))),
        }
    }

    pub fn watch(&self, library_id: i64, path: &Path) {
        if let Some(w) = self.inner.lock().unwrap().as_mut()
            && let Err(e) = w.watch(path, RecursiveMode::Recursive)
        {
            tracing::warn!("cannot watch {}: {e}", path.display());
            return;
        }
        self.roots
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), library_id);
    }

    pub fn unwatch(&self, path: &Path) {
        if let Some(w) = self.inner.lock().unwrap().as_mut() {
            let _ = w.unwatch(path);
        }
        self.roots.lock().unwrap().remove(path);
    }

    fn library_for(&self, p: &Path) -> Option<i64> {
        self.roots
            .lock()
            .unwrap()
            .iter()
            .find(|(root, _)| p.starts_with(root))
            .map(|(_, id)| *id)
    }

    /// Debounce change events and enqueue scans.
    pub fn start(&self, state: AppState) {
        let mut rx = self
            .rx
            .lock()
            .unwrap()
            .take()
            .expect("watcher started twice");
        let _keep_sender_alive = self.tx.clone();
        let this = self.clone();
        tokio::spawn(async move {
            let _keep = _keep_sender_alive;
            let mut pending: HashMap<i64, Instant> = HashMap::new();
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    Some(path) = rx.recv() => {
                        let relevant = media::is_video_path(&path) || path.extension().is_none();
                        if let (true, Some(id)) = (relevant, this.library_for(&path)) {
                            pending.insert(id, Instant::now());
                        }
                    }
                    _ = tick.tick() => {
                        let ready: Vec<i64> = pending.iter().filter(|(_, t)| t.elapsed() >= QUIET_PERIOD).map(|(id, _)| *id).collect();
                        for id in ready {
                            pending.remove(&id);
                            tracing::info!(library_id = id, "files changed; rescanning");
                            if let Err(e) = crate::jobs::enqueue_scan(&state, id) {
                                tracing::warn!("enqueue scan: {e:#}");
                            }
                        }
                    }
                }
            }
        });
    }
}
