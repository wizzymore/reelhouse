//! Walk a library folder, probe new or changed files, make thumbnails and
//! drop items whose files are gone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use api_types::{Library, LibraryKind, MediaItem, MediaKind};
use futures::StreamExt;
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

fn walk(root: &Path, music: bool) -> Vec<Found> {
    let wanted = if music {
        media::is_audio_path
    } else {
        media::is_video_path
    };
    WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && wanted(e.path()))
        .filter(|e| {
            // Skip release "sample" clips.
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            music
                || !(n.contains("sample")
                    && e.metadata().is_ok_and(|m| m.len() < 300 * 1024 * 1024))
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

/// The library type a folder's name stands for (`Movies`, `TV Shows`, …).
fn kind_named(name: &str) -> Option<LibraryKind> {
    let n: String = name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    Some(match n.as_str() {
        "movies" | "movie" | "films" | "film" => LibraryKind::Movies,
        "tv" | "tvshows" | "tvseries" | "shows" | "series" => LibraryKind::Shows,
        "music" => LibraryKind::Music,
        "audiobooks" | "audiobook" | "books" => LibraryKind::Audiobooks,
        _ => return None,
    })
}

/// Guess a folder's library type from up to a few thousand file names:
/// audio → music (audiobooks if there are `.m4b` files or the folder is
/// named like it), video → shows when most
/// names look like episodes (`S01E02`, `1x02`), else movies.
///
/// No guess for a folder that holds folders named for different types
/// (`Videos/Movies` + `Videos/TV Shows`): it's the parent of libraries, and
/// whichever of them has the most files says nothing about the folder.
pub fn suggest_kind(root: &Path) -> Option<LibraryKind> {
    let mut named: Vec<LibraryKind> = Vec::new();
    for e in std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
    {
        if e.file_type().is_ok_and(|t| t.is_dir())
            && let Some(k) = kind_named(&e.file_name().to_string_lossy())
            && !named.contains(&k)
        {
            named.push(k);
        }
    }
    if named.len() > 1 {
        return None;
    }
    let (mut episodes, mut movies, mut audio, mut books) = (0usize, 0usize, 0usize, 0usize);
    for e in WalkDir::new(root)
        .max_depth(5)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .take(5000)
    {
        let p = e.path();
        if media::is_video_path(p) {
            match parse(p) {
                Parsed::Episode { .. } => episodes += 1,
                Parsed::Movie { .. } => movies += 1,
            }
        } else if media::is_audio_path(p) {
            audio += 1;
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("m4b")) {
                books += 1;
            }
        }
    }
    let video = episodes + movies;
    if video == 0 && audio == 0 {
        None
    } else if audio > video {
        // `.m4b` is only used for audiobooks; books in MP3 parts are told
        // apart by the folder's name.
        let named_books = root
            .file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("book"));
        Some(if books > 0 || named_books {
            LibraryKind::Audiobooks
        } else {
            LibraryKind::Music
        })
    } else if episodes * 2 > video {
        Some(LibraryKind::Shows)
    } else {
        Some(LibraryKind::Movies)
    }
}

/// The thumbnail (SDR JPEG) every item with a picture has.
pub fn thumbnail_path(thumbs_dir: &Path, item_id: i64) -> PathBuf {
    thumbs_dir.join(format!("{item_id}.jpg"))
}

/// HDR videos also get their thumbnail as an HDR AVIF, shown on HDR screens.
pub fn hdr_thumbnail_path(thumbs_dir: &Path, item_id: i64) -> PathBuf {
    thumbs_dir.join(format!("{item_id}.hdr.avif"))
}

/// Videos also get a portrait (2:3) thumbnail, cropped around the frame's
/// subject, for poster cards until there's a real poster.
pub fn portrait_thumbnail_path(thumbs_dir: &Path, item_id: i64) -> PathBuf {
    thumbs_dir.join(format!("{item_id}.portrait.jpg"))
}

/// The large frame the portrait is cut from (removed afterwards).
fn large_frame_path(thumbs_dir: &Path, item_id: i64) -> PathBuf {
    thumbs_dir.join(format!("{item_id}.frame.jpg"))
}

/// Pictures from TMDB: `poster` (portrait) or `backdrop` (landscape; an
/// episode's still).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Artwork {
    Poster,
    Backdrop,
}

impl Artwork {
    fn name(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Backdrop => "backdrop",
        }
    }
}

/// A movie's or episode's picture from TMDB.
pub fn artwork_path(thumbs_dir: &Path, item_id: i64, art: Artwork) -> PathBuf {
    thumbs_dir.join(format!("{item_id}.{}.jpg", art.name()))
}

/// A show's, album's or book's picture (`id`: the group's id).
pub fn group_artwork_path(thumbs_dir: &Path, group_id: i64, art: Artwork) -> PathBuf {
    thumbs_dir
        .join("groups")
        .join(format!("{group_id}.{}.jpg", art.name()))
}

/// Every picture of an item: thumbnails and artwork.
pub async fn remove_thumbnails(thumbs_dir: &Path, item_id: i64) {
    let _ = tokio::fs::remove_file(thumbnail_path(thumbs_dir, item_id)).await;
    let _ = tokio::fs::remove_file(hdr_thumbnail_path(thumbs_dir, item_id)).await;
    let _ = tokio::fs::remove_file(portrait_thumbnail_path(thumbs_dir, item_id)).await;
    for art in [Artwork::Poster, Artwork::Backdrop] {
        let _ = tokio::fs::remove_file(artwork_path(thumbs_dir, item_id, art)).await;
    }
}

pub async fn remove_group_artwork(thumbs_dir: &Path, group_id: i64) {
    for art in [Artwork::Poster, Artwork::Backdrop] {
        let _ = tokio::fs::remove_file(group_artwork_path(thumbs_dir, group_id, art)).await;
    }
}

/// A video's thumbnails: the frame as a JPEG, a portrait crop of it, and for
/// HDR videos an HDR AVIF. The JPEG of an HDR video is converted to SDR
/// (when ffmpeg has the filters for it); the AVIF needs an AV1 encoder.
pub async fn make_thumbnail(
    input: &Path,
    duration: Option<f64>,
    hdr: bool,
    thumbs_dir: &Path,
    item_id: i64,
) -> Result<()> {
    let at = duration.map_or(10.0, |d| (d * 0.15).min(300.0));
    let support = media::thumbnail_support().await;
    let tonemap = hdr && support.tonemap;
    let jpg = thumbnail_path(thumbs_dir, item_id);
    let avif = hdr_thumbnail_path(thumbs_dir, item_id);
    let large = large_frame_path(thumbs_dir, item_id);
    // Older ones would show another frame than the new JPEG.
    let _ = tokio::fs::remove_file(&avif).await;
    let _ = tokio::fs::remove_file(portrait_thumbnail_path(thumbs_dir, item_id)).await;
    let mut made = false;
    if hdr && let Some(encoder) = support.avif_encoder {
        let hdr_thumb = media::ffmpeg::HdrThumbnail {
            output: &avif,
            encoder,
        };
        let args =
            media::ffmpeg::thumbnail_args(input, at, &jpg, tonemap, Some(hdr_thumb), Some(&large));
        match run_ffmpeg(args).await {
            Ok(()) => made = true,
            Err(e) => {
                tracing::debug!(
                    "HDR thumbnail for {}: {e:#}; making the SDR one only",
                    input.display()
                );
                let _ = tokio::fs::remove_file(&avif).await;
            }
        }
    }
    if !made {
        run_ffmpeg(media::ffmpeg::thumbnail_args(
            input,
            at,
            &jpg,
            tonemap,
            None,
            Some(&large),
        ))
        .await?;
    }
    let portrait = portrait_thumbnail_path(thumbs_dir, item_id);
    let (src, dest) = (large.clone(), portrait.clone());
    match tokio::task::spawn_blocking(move || crate::portrait::make_portrait(&src, &dest)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::debug!("portrait for {}: {e:#}", input.display()),
        Err(e) => tracing::debug!("portrait for {}: {e}", input.display()),
    }
    let _ = tokio::fs::remove_file(&large).await;
    Ok(())
}

async fn run_ffmpeg(args: Vec<String>) -> Result<()> {
    let out = media::command("ffmpeg")
        .args(args)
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

/// What thumbnails are made like now: bumped when that changes, so older
/// ones are made again (1: portrait thumbnails, 2: portraits cropped by
/// saliency).
const THUMBNAILS_VERSION: u32 = 2;

/// Make thumbnails again where older versions (or an older ffmpeg) made
/// lesser ones: videos without a portrait thumbnail, and HDR videos (washed
/// out before HDR conversion, no HDR version before AV1 encoding). Once per
/// library, thumbnail version and set of ffmpeg capabilities; `skip` are
/// items this scan has just made.
async fn refresh_thumbnails(
    db: &Db,
    lib: &Library,
    thumbs_dir: &Path,
    skip: &HashSet<i64>,
) -> Result<()> {
    let support = media::thumbnail_support().await;
    let key = format!("thumbnails:{}", lib.id);
    let wanted = format!("v{THUMBNAILS_VERSION};{}", support.key());
    let stored = db.setting(&key)?;
    if stored.as_deref() == Some(wanted.as_str()) {
        return Ok(());
    }
    // A new thumbnail version: all of them. Only ffmpeg changed: the ones
    // that depend on it.
    let older = stored
        .as_deref()
        .and_then(|s| s.strip_prefix('v')?.split(';').next()?.parse::<u32>().ok())
        .is_none_or(|v| v < THUMBNAILS_VERSION);
    let hdr = |i: &MediaItem| {
        i.info
            .as_ref()
            .and_then(|i| i.video.as_ref())
            .is_some_and(|v| v.hdr)
    };
    let todo: Vec<MediaItem> = db
        .items(lib.id)?
        .into_iter()
        .filter(|i| !skip.contains(&i.id) && i.info.as_ref().is_some_and(|i| i.video.is_some()))
        .filter(|i| older || hdr(i) || !portrait_thumbnail_path(thumbs_dir, i.id).exists())
        .collect();
    if !todo.is_empty() {
        tracing::info!(library = %lib.name, "making {} thumbnails again", todo.len());
    }
    for item in todo {
        let Some(files) = db.item_files(item.id)? else {
            continue;
        };
        let duration = item.info.as_ref().and_then(|i| i.duration_secs);
        match make_thumbnail(&files.path, duration, hdr(&item), thumbs_dir, item.id).await {
            Ok(()) => db.set_thumbnail(item.id, true)?,
            // The previous thumbnail (if any) stays.
            Err(e) => tracing::debug!("thumbnail for {}: {e:#}", files.path.display()),
        }
    }
    db.set_setting(&key, &wanted)?;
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
    let music = lib.kind.is_audio();
    let files = {
        let root = root.clone();
        tokio::task::spawn_blocking(move || walk(&root, music)).await?
    };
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
        remove_thumbnails(thumbs_dir, *id).await;
    }
    db.delete_items(&gone)?;
    report.removed = gone.len();

    let total = todo.len().max(1);
    let mut done = 0usize;
    let mut thumbnailed = HashSet::new();
    let mut results = futures::stream::iter(todo)
        .map(|f| async move {
            let info = media::probe_with_tags(&f.path).await;
            (f, info)
        })
        .buffer_unordered(4);

    while let Some((f, info)) = results.next().await {
        done += 1;
        progress(done as f32 / total as f32);
        let (info, tags) = match info {
            Ok(i) => i,
            Err(e) => {
                tracing::warn!(path = %f.path.display(), "probe failed: {e:#}");
                report.failed += 1;
                continue;
            }
        };
        if music {
            if info.audio_tracks.is_empty() {
                continue; // broken file
            }
            let has_cover = tags.has_cover;
            let row = track_row(lib, &root, &f, info, tags);
            let id = db.upsert_item(&row)?;
            let ok = match make_cover(&f.path, has_cover, &thumbnail_path(thumbs_dir, id)).await {
                Ok(ok) => ok,
                Err(e) => {
                    tracing::debug!("cover for {}: {e:#}", f.path.display());
                    false
                }
            };
            db.set_thumbnail(id, ok)?;
            report.added_or_updated += 1;
            continue;
        }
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
            (_, Parsed::Movie { title, year }) => ItemRow {
                title,
                year,
                ..base_row(lib.id, &f, info)
            },
            (
                _,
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
        let hdr = row
            .info
            .as_ref()
            .and_then(|i| i.video.as_ref())
            .is_some_and(|v| v.hdr);
        let id = db.upsert_item(&row)?;
        thumbnailed.insert(id);
        let ok = match make_thumbnail(&f.path, duration, hdr, thumbs_dir, id).await {
            Ok(()) => true,
            Err(e) => {
                tracing::debug!("thumbnail for {}: {e:#}", f.path.display());
                false
            }
        };
        db.set_thumbnail(id, ok)?;
        report.added_or_updated += 1;
    }
    if !music {
        refresh_thumbnails(db, lib, thumbs_dir, &thumbnailed).await?;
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
        artist: None,
        album: None,
        album_artist: None,
        track: None,
        disc: None,
        size: f.size,
        mtime: f.mtime,
        info: Some(info),
    }
}

/// Image files in an album folder used as its cover, in order of preference.
const COVER_FILES: &[&str] = &["cover", "folder", "front", "album", "albumart"];

/// Album art for a track: the file's embedded cover, else an image in its
/// folder. `Ok(false)` when there's none.
async fn make_cover(input: &Path, embedded: bool, output: &Path) -> Result<bool> {
    let source = if embedded {
        Some(input.to_path_buf())
    } else {
        // A "CD2" folder's cover is usually in the album folder above it.
        input.parent().and_then(|d| {
            folder_cover(d).or_else(|| {
                let name = d.file_name()?.to_string_lossy();
                disc_folder_number(&name).and_then(|_| d.parent().and_then(folder_cover))
            })
        })
    };
    let Some(source) = source else {
        return Ok(false);
    };
    let out = media::command("ffmpeg")
        .args(media::ffmpeg::cover_args(&source, output))
        .kill_on_drop(true)
        .output()
        .await
        .context("running ffmpeg")?;
    anyhow::ensure!(
        out.status.success(),
        "cover failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(true)
}

fn folder_cover(dir: &Path) -> Option<PathBuf> {
    let images: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "png" | "webp"
                )
            })
        })
        .collect();
    let stem = |p: &PathBuf| {
        p.file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    COVER_FILES
        .iter()
        .find_map(|name| images.iter().find(|p| stem(p) == *name))
        .or(if images.len() == 1 {
            images.first()
        } else {
            None
        })
        .cloned()
}

/// A track from its tags, falling back to `Artist/Album/01 - Title.ext`.
fn track_row(
    lib: &Library,
    root: &Path,
    f: &Found,
    info: api_types::MediaInfo,
    tags: media::AudioTags,
) -> ItemRow {
    let books = lib.kind == LibraryKind::Audiobooks;
    let names = track_from_path(root, &f.path);
    let artist = tags.artist.or_else(|| names.artist.clone());
    let title = tags.title.unwrap_or(names.title);
    let (album, artist) = match tags.album {
        Some(a) => (a, artist),
        None if !books => (
            names.album.unwrap_or_else(|| "Unknown album".into()),
            artist,
        ),
        // Books without tags: `Author/Book/part.mp3`, `Book/part.mp3`,
        // `Author/Book.m4b` (one file: the folder is the author) or a loose
        // `Book.m4b`.
        None => match names.album {
            Some(dir) if names.artist.is_none() && is_single_file(&f.path) => {
                (title.clone(), artist.or(Some(dir)))
            }
            Some(dir) => (dir, artist),
            None => (title.clone(), artist),
        },
    };
    let unknown = if books {
        "Unknown author"
    } else {
        "Unknown artist"
    };
    ItemRow {
        kind: MediaKind::Track,
        title,
        year: tags.year,
        album: Some(album),
        album_artist: tags
            .album_artist
            .or_else(|| artist.clone())
            .or(Some(unknown.into())),
        artist,
        track: tags.track.or(names.track),
        disc: tags.disc.or(names.disc),
        ..base_row(lib.id, f, info)
    }
}

/// The only audio file in its folder.
fn is_single_file(path: &Path) -> bool {
    path.parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .is_some_and(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| media::is_audio_path(&e.path()))
                .count()
                == 1
        })
}

/// "CD1", "Disc 2", "disk3" → the disc number.
fn disc_folder_number(name: &str) -> Option<u32> {
    let l = name.to_ascii_lowercase();
    if !(l.starts_with("cd") || l.starts_with("disc") || l.starts_with("disk")) {
        return None;
    }
    l.trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .trim()
        .parse()
        .ok()
}

#[derive(Debug, PartialEq)]
struct TrackNames {
    artist: Option<String>,
    album: Option<String>,
    disc: Option<u32>,
    track: Option<u32>,
    title: String,
}

fn track_from_path(root: &Path, path: &Path) -> TrackNames {
    let dirs: Vec<String> = path
        .parent()
        .and_then(|p| p.strip_prefix(root).ok())
        .map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    // Ignore "CD1"/"Disc 2" folders inside an album.
    let disc = dirs.last().and_then(|d| disc_folder_number(d));
    let dirs: Vec<&String> = dirs
        .iter()
        .filter(|d| disc_folder_number(d).is_none())
        .collect();
    let (artist, album) = match dirs.as_slice() {
        [] => (None, None),
        [album] => (None, Some((*album).clone())),
        [.., artist, album] => (Some((*artist).clone()), Some((*album).clone())),
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let digits: String = stem.chars().take_while(|c| c.is_ascii_digit()).collect();
    let (track, title) = if !digits.is_empty() && digits.len() <= 3 {
        let rest = stem[digits.len()..]
            .trim_start_matches([' ', '-', '.', '_'])
            .trim();
        (
            digits.parse().ok().filter(|n| *n > 0),
            if rest.is_empty() {
                stem.clone()
            } else {
                rest.to_string()
            },
        )
    } else {
        (None, stem.clone())
    };
    TrackNames {
        artist,
        album,
        disc,
        track,
        title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_kind_suggested_for_a_folder_of_libraries() {
        let root = std::env::temp_dir().join(format!("reelhouse-suggest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let show = root.join("TV Shows/Show/Season 1");
        std::fs::create_dir_all(&show).unwrap();
        std::fs::create_dir_all(root.join("Movies")).unwrap();
        std::fs::write(show.join("Show S01E01.mkv"), b"").unwrap();
        std::fs::write(show.join("Show S01E02.mkv"), b"").unwrap();
        let parent = suggest_kind(&root);
        let shows = suggest_kind(&root.join("TV Shows"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(parent, None);
        assert_eq!(shows, Some(LibraryKind::Shows));
    }

    #[test]
    fn track_names_from_folders() {
        let root = Path::new("/music");
        assert_eq!(
            track_from_path(root, Path::new("/music/Artist/Album/03 - Song Name.flac")),
            TrackNames {
                artist: Some("Artist".into()),
                album: Some("Album".into()),
                disc: None,
                track: Some(3),
                title: "Song Name".into(),
            }
        );
        assert_eq!(
            track_from_path(root, Path::new("/music/Artist/Album/CD2/1. Intro.mp3")),
            TrackNames {
                artist: Some("Artist".into()),
                album: Some("Album".into()),
                disc: Some(2),
                track: Some(1),
                title: "Intro".into(),
            }
        );
        assert_eq!(
            track_from_path(root, Path::new("/music/Loose Song.mp3")),
            TrackNames {
                artist: None,
                album: None,
                disc: None,
                track: None,
                title: "Loose Song".into(),
            }
        );
        // A year-like or long number is part of the title.
        assert_eq!(
            track_from_path(root, Path::new("/music/A/1999.mp3")).title,
            "1999"
        );
    }
}
