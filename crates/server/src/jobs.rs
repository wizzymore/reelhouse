//! Background jobs: library scans and optimize (pre-transcode) jobs.

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use api_types::{Job, JobKind, JobStatus, OptimizeProfile, ServerEvent};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use crate::state::AppState;

enum Task {
    Scan {
        job_id: i64,
        library_id: i64,
    },
    Optimize {
        job_id: i64,
        item_id: i64,
        profile: OptimizeProfile,
    },
}

#[derive(Clone)]
pub struct Jobs {
    tx: mpsc::UnboundedSender<Task>,
    rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<Task>>>>,
    cancels: Arc<Mutex<HashMap<i64, CancellationToken>>>,
    scanning: Arc<Mutex<HashSet<i64>>>,
}

impl Jobs {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            tx,
            rx: Arc::new(Mutex::new(Some(rx))),
            cancels: Default::default(),
            scanning: Default::default(),
        }
    }

    fn register(&self, job_id: i64) -> CancellationToken {
        let t = CancellationToken::new();
        self.cancels.lock().unwrap().insert(job_id, t.clone());
        t
    }

    pub fn cancel(&self, job_id: i64) -> bool {
        match self.cancels.lock().unwrap().get(&job_id) {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }
}

fn publish(state: &AppState, job: Result<Job>) {
    match job {
        Ok(job) => state.emit(ServerEvent::Job { job }),
        Err(e) => tracing::warn!("updating job: {e:#}"),
    }
}

/// Queue a scan unless one is already pending for this library.
pub fn enqueue_scan(state: &AppState, library_id: i64) -> Result<Option<Job>> {
    if !state.jobs.scanning.lock().unwrap().insert(library_id) {
        return Ok(None);
    }
    let name = state
        .db
        .library(library_id)?
        .map_or_else(|| format!("library {library_id}"), |l| l.name);
    let job = state.db.create_job(
        JobKind::Scan,
        &format!("Scan {name}"),
        None,
        Some(library_id),
    )?;
    state.jobs.register(job.id);
    state.emit(ServerEvent::Job { job: job.clone() });
    let _ = state.jobs.tx.send(Task::Scan {
        job_id: job.id,
        library_id,
    });
    Ok(Some(job))
}

pub fn enqueue_optimize(state: &AppState, item_id: i64, profile: OptimizeProfile) -> Result<Job> {
    if let Some(id) = state.db.active_optimize_job(item_id)? {
        return state.db.job(id)?.context("job vanished");
    }
    let title = state.db.item_files(item_id)?.context("no such item")?.title;
    let job = state.db.create_job(
        JobKind::Optimize,
        &format!("Optimize {title} ({})", profile.as_str()),
        Some(item_id),
        None,
    )?;
    state.jobs.register(job.id);
    state.emit(ServerEvent::Job { job: job.clone() });
    let _ = state.jobs.tx.send(Task::Optimize {
        job_id: job.id,
        item_id,
        profile,
    });
    Ok(job)
}

/// Start the dispatcher. Scans run in parallel with optimize jobs. Optimize
/// jobs run one at a time (they saturate the CPU/GPU on their own), and so do
/// the file passes of scans: each probes several files at once and makes
/// thumbnails, so scanning every library at startup ran a dozen or more
/// ffmpeg/ffprobe processes together. The online lookup that follows a
/// scan's file pass doesn't hold the slot.
pub fn start(state: AppState) {
    let mut rx = state
        .jobs
        .rx
        .lock()
        .unwrap()
        .take()
        .expect("jobs started twice");
    let optimize_slots = Arc::new(Semaphore::new(1));
    let scan_slots = Arc::new(Semaphore::new(1));
    tokio::spawn(async move {
        while let Some(task) = rx.recv().await {
            let state = state.clone();
            match task {
                Task::Scan { job_id, library_id } => {
                    let slots = scan_slots.clone();
                    tokio::spawn(async move {
                        run_scan(&state, &slots, job_id, library_id).await;
                        state.jobs.scanning.lock().unwrap().remove(&library_id);
                        state.jobs.cancels.lock().unwrap().remove(&job_id);
                    });
                }
                Task::Optimize {
                    job_id,
                    item_id,
                    profile,
                } => {
                    let slots = optimize_slots.clone();
                    tokio::spawn(async move {
                        let Ok(_permit) = slots.acquire_owned().await else {
                            return;
                        };
                        run_optimize(&state, job_id, item_id, profile).await;
                        state.jobs.cancels.lock().unwrap().remove(&job_id);
                    });
                }
            }
        }
    });
}

async fn run_scan(state: &AppState, slots: &Semaphore, job_id: i64, library_id: i64) {
    // Stays queued while another library's files are being scanned.
    let Ok(permit) = slots.acquire().await else {
        return;
    };
    let Ok(Some(lib)) = state.db.library(library_id) else {
        publish(
            state,
            state
                .db
                .update_job(job_id, JobStatus::Failed, 0.0, Some("library not found")),
        );
        return;
    };
    publish(
        state,
        state.db.update_job(job_id, JobStatus::Running, 0.0, None),
    );
    let last = Mutex::new(0.0f32);
    let progress = |p: f32| {
        let mut l = last.lock().unwrap();
        if p - *l >= 0.02 || p >= 1.0 {
            *l = p;
            publish(
                state,
                state.db.update_job(job_id, JobStatus::Running, p, None),
            );
        }
    };
    let scanned = library::scan_library(&state.db, &lib, &state.thumbs_dir, progress).await;
    drop(permit);
    match scanned {
        Ok(r) => {
            let mut msg = format!(
                "{} new/updated, {} removed, {} unchanged, {} failed",
                r.added_or_updated, r.removed, r.unchanged, r.failed
            );
            tracing::info!(library = %lib.name, "scan done: {msg}");
            // Show the files now; details and pictures follow.
            state.emit(ServerEvent::LibraryChanged { library_id });
            let lookup_progress = |p: f32| {
                publish(
                    state,
                    state.db.update_job(
                        job_id,
                        JobStatus::Running,
                        p,
                        Some("Looking up details and pictures…"),
                    ),
                );
            };
            match crate::metadata::refresh_library(state, library_id, lookup_progress).await {
                Ok(0) => {}
                Ok(n) => {
                    tracing::info!(library = %lib.name, "looked up {n} online");
                    msg.push_str(&format!(", {n} looked up online"));
                }
                Err(e) => {
                    tracing::warn!(library = %lib.name, "online lookup stopped: {e:#}");
                    msg.push_str(&format!("; online lookup stopped: {e:#}"));
                }
            }
            publish(
                state,
                state
                    .db
                    .update_job(job_id, JobStatus::Done, 1.0, Some(&msg)),
            );
        }
        Err(e) => {
            tracing::warn!(library = %lib.name, "scan failed: {e:#}");
            publish(
                state,
                state
                    .db
                    .update_job(job_id, JobStatus::Failed, 0.0, Some(&format!("{e:#}"))),
            );
        }
    }
    state.emit(ServerEvent::LibraryChanged { library_id });
}

async fn run_optimize(state: &AppState, job_id: i64, item_id: i64, profile: OptimizeProfile) {
    let cancel = state
        .jobs
        .cancels
        .lock()
        .unwrap()
        .get(&job_id)
        .cloned()
        .unwrap_or_default();
    if cancel.is_cancelled() {
        publish(
            state,
            state.db.update_job(job_id, JobStatus::Cancelled, 0.0, None),
        );
        return;
    }
    publish(
        state,
        state.db.update_job(job_id, JobStatus::Running, 0.0, None),
    );
    let result = optimize(state, job_id, item_id, profile, &cancel).await;
    let (status, msg) = match result {
        Ok(()) => (JobStatus::Done, None),
        Err(_) if cancel.is_cancelled() => (JobStatus::Cancelled, None),
        Err(e) => (JobStatus::Failed, Some(format!("{e:#}"))),
    };
    let p = if status == JobStatus::Done { 1.0 } else { 0.0 };
    publish(
        state,
        state.db.update_job(job_id, status, p, msg.as_deref()),
    );
    if let Ok(Some(item)) = state.db.item(item_id) {
        state.emit(ServerEvent::LibraryChanged {
            library_id: item.library_id,
        });
    }
}

async fn optimize(
    state: &AppState,
    job_id: i64,
    item_id: i64,
    profile: OptimizeProfile,
    cancel: &CancellationToken,
) -> Result<()> {
    let files = state.db.item_files(item_id)?.context("item not found")?;
    let info = files.info.clone().context("item has not been probed")?;
    let duration = info.duration_secs.unwrap_or(0.0);
    let ext = media::ffmpeg::optimize_extension(profile);
    tokio::fs::create_dir_all(&state.optimized_dir).await?;
    let tmp = state.optimized_dir.join(format!("{item_id}.tmp.{ext}"));
    let out = state.optimized_dir.join(format!("{item_id}.{ext}"));

    let args = media::ffmpeg::optimize_args(&files.path, &tmp, profile, &info, &state.encoders);
    tracing::info!("optimize {item_id}: ffmpeg {}", args.join(" "));
    let mut child = media::command("ffmpeg")
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("starting ffmpeg")?;
    let stdout = child.stdout.take().context("no stdout")?;
    let mut stderr = child.stderr.take().context("no stderr")?;
    let stderr_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = tokio::io::AsyncReadExt::read_to_string(&mut stderr, &mut s).await;
        s
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut last = 0.0f32;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = tokio::fs::remove_file(&tmp).await;
                anyhow::bail!("cancelled");
            }
            line = lines.next_line() => match line? {
                Some(line) => {
                    if let (Some(t), true) = (media::ffmpeg::parse_progress_line(&line), duration > 0.0) {
                        let p = (t / duration).clamp(0.0, 0.999) as f32;
                        if p - last >= 0.005 {
                            last = p;
                            publish(state, state.db.update_job(job_id, JobStatus::Running, p, None));
                        }
                    }
                }
                None => break,
            }
        }
    }
    let status = child.wait().await?;
    let err = stderr_task.await.unwrap_or_default();
    if !status.success() {
        let _ = tokio::fs::remove_file(&tmp).await;
        anyhow::bail!(
            "ffmpeg failed: {}",
            err.trim().lines().last().unwrap_or("unknown error")
        );
    }

    // Replace any previous optimized version (possibly another profile).
    if let Some((old, _, _)) = &files.optimized {
        let _ = tokio::fs::remove_file(old).await;
    }
    tokio::fs::rename(&tmp, &out).await?;
    let new_info = media::probe(&out).await?;
    let size = tokio::fs::metadata(&out).await?.len() as i64;
    state
        .db
        .set_optimized(item_id, Some((&out, profile, size, &new_info)))?;
    Ok(())
}
