//! Walk a library folder, probe new or changed files, make thumbnails and
//! drop items whose files are gone.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use api_types::{Library, LibraryKind, MediaKind};
use futures::StreamExt;
use tokio::process::Command;
use walkdir::WalkDir;

use crate::db::{Db, ItemRow};
use crate::names::{Parsed, parse};

#[derive(Debug, Default, Clone)]
pub struct ScanReport {
    pub added_or_updated: usize,
    pub removed: usize,
    pub failed: usize,
    pub unchanged: usize,
}

struct Found {
    path: PathBuf,
    size: i64,
    mtime: i64,
}

fn walk(root: &Path) -> Vec<Found> {
    WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && media::is_video_path(e.path()))
        .filter(|e| {
            // Skip release "sample" clips.
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            !(n.contains("sample") && e.metadata().is_ok_and(|m| m.len() < 300 * 1024 * 1024))
        })
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let mtime = m
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs() as i64;
            Some(Found {
                path: e.into_path(),
                size: m.len() as i64,
                mtime,
            })
        })
        .collect()
}

pub fn thumbnail_path(thumbs_dir: &Path, item_id: i64) -> PathBuf {
    thumbs_dir.join(format!("{item_id}.jpg"))
}

pub async fn make_thumbnail(input: &Path, duration: Option<f64>, output: &Path) -> Result<()> {
    let at = duration.map_or(10.0, |d| (d * 0.15).min(300.0));
    let out = Command::new("ffmpeg")
        .args(media::ffmpeg::thumbnail_args(input, at, output))
        .kill_on_drop(true)
        .output()
        .await
        .context("running ffmpeg")?;
    anyhow::ensure!(
        out.status.success(),
        "thumbnail failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

/// Scan one library. `progress` is called with a 0–1 fraction.
pub async fn scan_library(
    db: &Db,
    lib: &Library,
    thumbs_dir: &Path,
    progress: impl Fn(f32),
) -> Result<ScanReport> {
    let root = PathBuf::from(&lib.path);
    anyhow::ensure!(
        root.is_dir(),
        "library folder {} does not exist",
        root.display()
    );
    let files = tokio::task::spawn_blocking(move || walk(&root)).await?;
    let mut known = db.known_files(lib.id)?;
    let mut report = ScanReport::default();

    let mut todo = Vec::new();
    for f in files {
        let key = f.path.to_string_lossy().into_owned();
        match known.remove(&key) {
            Some(k) if k.size == f.size && k.mtime == f.mtime && k.probed => report.unchanged += 1,
            _ => todo.push(f),
        }
    }

    // Whatever is left in `known` no longer exists on disk.
    let gone: Vec<i64> = known.values().map(|k| k.id).collect();
    for id in &gone {
        let _ = tokio::fs::remove_file(thumbnail_path(thumbs_dir, *id)).await;
    }
    db.delete_items(&gone)?;
    report.removed = gone.len();

    let total = todo.len().max(1);
    let mut done = 0usize;
    let mut results = futures::stream::iter(todo)
        .map(|f| async move {
            let info = media::probe(&f.path).await;
            (f, info)
        })
        .buffer_unordered(4);

    while let Some((f, info)) = results.next().await {
        done += 1;
        progress(done as f32 / total as f32);
        let info = match info {
            Ok(i) => i,
            Err(e) => {
                tracing::warn!(path = %f.path.display(), "probe failed: {e:#}");
                report.failed += 1;
                continue;
            }
        };
        if info.video.is_none() {
            continue; // audio-only or broken file
        }
        let parsed = parse(&f.path);
        // The library kind wins: in a movie library an "S01E01" name is still a
        // movie; in a shows library everything is an episode (season 1 if the
        // name has no episode number).
        let row = match (lib.kind, parsed) {
            (
                LibraryKind::Shows,
                Parsed::Episode {
                    show,
                    season,
                    episode,
                    title,
                },
            ) => ItemRow {
                kind: MediaKind::Episode,
                title: title.unwrap_or_else(|| format!("Episode {episode}")),
                year: None,
                show_title: Some(show),
                season: Some(season),
                episode: Some(episode),
                ..base_row(lib.id, &f, info)
            },
            (LibraryKind::Shows, Parsed::Movie { title, .. }) => ItemRow {
                kind: MediaKind::Episode,
                show_title: Some(
                    f.path
                        .parent()
                        .and_then(|p| p.file_name())
                        .map_or("Unknown show".into(), |n| n.to_string_lossy().into_owned()),
                ),
                season: Some(1),
                episode: None,
                year: None,
                title,
                ..base_row(lib.id, &f, info)
            },
            (LibraryKind::Movies, Parsed::Movie { title, year }) => ItemRow {
                title,
                year,
                ..base_row(lib.id, &f, info)
            },
            (
                LibraryKind::Movies,
                Parsed::Episode {
                    show,
                    season,
                    episode,
                    ..
                },
            ) => ItemRow {
                title: format!("{show} S{season:02}E{episode:02}"),
                ..base_row(lib.id, &f, info)
            },
        };
        let duration = row.info.as_ref().and_then(|i| i.duration_secs);
        let id = db.upsert_item(&row)?;
        let thumb = thumbnail_path(thumbs_dir, id);
        let ok = match make_thumbnail(&f.path, duration, &thumb).await {
            Ok(()) => true,
            Err(e) => {
                tracing::debug!("thumbnail for {}: {e:#}", f.path.display());
                false
            }
        };
        db.set_thumbnail(id, ok)?;
        report.added_or_updated += 1;
    }
    progress(1.0);
    Ok(report)
}

fn base_row(library_id: i64, f: &Found, info: api_types::MediaInfo) -> ItemRow {
    ItemRow {
        library_id,
        path: f.path.to_string_lossy().into_owned(),
        kind: MediaKind::Movie,
        title: String::new(),
        year: None,
        show_title: None,
        season: None,
        episode: None,
        size: f.size,
        mtime: f.mtime,
        info: Some(info),
    }
}
