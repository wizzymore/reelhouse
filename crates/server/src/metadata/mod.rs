//! Details and pictures looked up online:
//!
//! - movies and shows: The Movie Database (needs an API key: settings or
//!   `REELHOUSE_TMDB_KEY`);
//! - music albums: MusicBrainz, covers from the Cover Art Archive;
//! - audiobooks: Audible's catalogue (in the store chosen in the settings),
//!   else Open Library.
//!
//! Matching runs at the end of every library scan: what was never tried,
//! renamed since (its search changed) or not found a while ago is looked up;
//! the rest is left alone, as are matches chosen by hand ("Fix match").
//! Movies are searched by the title and year from the file name; episodes
//! through their show, then one request per season; albums and books by
//! title and artist/author from the tags. Pictures are downloaded next to
//! the thumbnails, so clients never contact these services themselves.
//! Everything can be turned off in the settings ("online metadata").

pub mod audible;
pub mod musicbrainz;
pub mod openlibrary;
pub mod tmdb;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use api_types::{
    GroupMeta, ItemMeta, LibraryKind, MatchCandidate, MatchRequest, MediaItem, MediaKind,
    ServerEvent,
};
use axum::Json;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::response::Response;
use futures::StreamExt;
use library::Db;
use library::db::{GroupKind, GroupState, MetaState, album_key};
use library::scan::{Artwork, artwork_path, group_artwork_path};
use serde::Deserialize;

use crate::api::{ApiError, ApiResult};
use crate::state::AppState;
use audible::Audible;
use musicbrainz::MusicBrainz;
use openlibrary::OpenLibrary;
use tmdb::{BadKey, Pictures, Tmdb};

const KEY_SETTING: &str = "tmdb_api_key";
const ENABLED_SETTING: &str = "online_metadata";
const KEY_ENV: &str = "REELHOUSE_TMDB_KEY";
/// What TMDB details include: 1 added cast, directors, collection and
/// related titles. Matches with less are fetched again (by id, no search).
pub const META_VERSION: u32 = 1;
/// What book details include: 1 added Audible (narrators, series, square
/// covers). Books matched with less (not by hand) are looked up again.
pub const BOOK_VERSION: u32 = 1;
/// "Not found" is tried again after this long (the sources keep growing).
const RETRY_NOT_FOUND: i64 = 7 * 24 * 60 * 60;
/// Movies looked up at once on TMDB.
const PARALLEL: usize = 4;
/// Lookups failing in a row (offline?) before giving up on a library until
/// the next scan.
const MAX_FAILURES: usize = 3;

// ---- settings ----

/// Online lookups are on (the default).
pub fn enabled(db: &Db) -> bool {
    db.setting(ENABLED_SETTING).ok().flatten().as_deref() != Some("0")
}

pub fn set_enabled(db: &Db, on: bool) -> Result<()> {
    db.set_setting(ENABLED_SETTING, if on { "1" } else { "0" })
}

const STORE_SETTING: &str = "audible_store";

/// The Audible store audiobooks are looked up in (`us` unless chosen).
pub fn audible_store(db: &Db) -> String {
    db.setting(STORE_SETTING)
        .ok()
        .flatten()
        .filter(|s| audible::is_store(s))
        .unwrap_or_else(|| "us".into())
}

pub fn set_audible_store(db: &Db, store: &str) -> ApiResult<()> {
    if !audible::is_store(store) {
        return Err(ApiError::bad_request(format!(
            "unknown Audible store {store}"
        )));
    }
    db.set_setting(STORE_SETTING, store)?;
    Ok(())
}

pub fn audible_stores() -> Vec<(String, String)> {
    audible::STORES
        .iter()
        .map(|(c, _, n)| (c.to_string(), n.to_string()))
        .collect()
}

/// The TMDB key from the environment, else from the settings.
pub fn key(db: &Db) -> Option<String> {
    std::env::var(KEY_ENV)
        .ok()
        .or_else(|| db.setting(KEY_SETTING).ok().flatten())
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
}

pub fn key_from_env() -> bool {
    std::env::var(KEY_ENV).is_ok_and(|k| !k.trim().is_empty())
}

/// Check and store a new TMDB key (`""` removes it).
pub async fn set_key(db: &Db, key: &str) -> ApiResult<()> {
    let key = key.trim();
    if !key.is_empty() {
        let tmdb = Tmdb::new(http()?, key.to_string());
        if let Err(e) = tmdb.check_key().await {
            return Err(ApiError::bad_request(if e.is::<BadKey>() {
                "TMDB didn't accept this key. Use the \"API Key\" or the \"API Read Access Token\" from themoviedb.org → Settings → API.".to_string()
            } else {
                format!("Couldn't check the key with TMDB: {e:#}")
            }));
        }
    }
    db.set_setting(KEY_SETTING, key)?;
    Ok(())
}

/// After turning lookups on or adding a key: scan (and so look up) every
/// library.
pub fn refresh_all(state: &AppState) {
    let Ok(libs) = state.db.libraries() else {
        return;
    };
    for l in libs {
        if let Err(e) = crate::jobs::enqueue_scan(state, l.id) {
            tracing::warn!("scan for metadata: {e:#}");
        }
    }
}

// ---- clients ----

/// One HTTP client for all sources. MusicBrainz and Open Library ask for a
/// User-Agent naming the application and where to find out about it.
fn http() -> Result<reqwest::Client> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c.clone());
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let c = reqwest::Client::builder()
        .user_agent(format!(
            "Reelhouse/{} ( https://releases.eptic.ro/reelhouse )",
            env!("CARGO_PKG_VERSION")
        ))
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(60))
        .build()?;
    Ok(CLIENT.get_or_init(|| c).clone())
}

fn tmdb(db: &Db) -> Result<Option<Tmdb>> {
    match key(db) {
        Some(k) => Ok(Some(Tmdb::new(http()?, k))),
        None => Ok(None),
    }
}

/// Shared by every task, so the one-request-per-second rule holds across
/// libraries.
fn musicbrainz() -> Result<MusicBrainz> {
    static MB: OnceLock<MusicBrainz> = OnceLock::new();
    if let Some(m) = MB.get() {
        return Ok(m.clone());
    }
    let m = MusicBrainz::new(http()?);
    Ok(MB.get_or_init(|| m).clone())
}

fn open_library() -> Result<OpenLibrary> {
    Ok(OpenLibrary::new(http()?))
}

fn audible_client(db: &Db) -> Result<Audible> {
    Ok(Audible::new(http()?, &audible_store(db)))
}

/// Write a downloaded picture (via a temporary file, so a half-written one
/// is never served).
pub(crate) async fn save(dest: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = dest.with_extension("part");
    tokio::fs::write(&tmp, bytes).await?;
    tokio::fs::rename(&tmp, dest).await?;
    Ok(())
}

// ---- matching ----

fn movie_query(item: &MediaItem) -> String {
    format!(
        "{}|{}",
        item.title,
        item.year.map_or(String::new(), |y| y.to_string())
    )
}

fn episode_query(show_tmdb_id: &str, item: &MediaItem) -> String {
    format!(
        "{show_tmdb_id}|S{}E{}",
        item.season.unwrap_or(0),
        item.episode.map_or(-1, i64::from)
    )
}

fn stale(fetched_at: i64) -> bool {
    library::now() - fetched_at > RETRY_NOT_FOUND
}

/// Whether an item should be looked up (again).
fn item_needs(state: Option<&MetaState>, query: &str) -> bool {
    match state {
        None => true,
        Some(s) if s.locked => false,
        Some(s) if s.query != query => true,
        Some(s) => s.status == "not_found" && stale(s.fetched_at),
    }
}

/// Whether a show, album or book should be looked up (again).
fn group_needs(state: Option<&GroupState>) -> bool {
    match state {
        None => true,
        Some(s) => s.status == "not_found" && !s.locked && stale(s.fetched_at),
    }
}

/// Counts failures in a row; too many and the library waits for the next
/// scan (the network or the service is probably down).
#[derive(Default)]
struct Failures(usize);

impl Failures {
    fn ok(&mut self) {
        self.0 = 0;
    }

    fn failed(&mut self, what: &str, e: &anyhow::Error) -> Result<()> {
        if e.is::<BadKey>() {
            bail!("{e}");
        }
        tracing::warn!("{what}: {e:#}");
        self.0 += 1;
        if self.0 >= MAX_FAILURES {
            bail!("{MAX_FAILURES} lookups failed in a row; trying again at the next scan");
        }
        Ok(())
    }
}

/// Look up what's missing in a library. `progress` gets 0–1. Returns how
/// many items, shows, albums or books were looked up.
pub async fn refresh_library(
    state: &AppState,
    library_id: i64,
    progress: impl Fn(f32),
) -> Result<usize> {
    if !enabled(&state.db) {
        return Ok(0);
    }
    let Some(lib) = state.db.library(library_id)? else {
        return Ok(0);
    };
    for id in state.db.delete_orphan_groups(library_id)? {
        library::scan::remove_group_artwork(&state.thumbs_dir, id).await;
    }
    match lib.kind {
        LibraryKind::Music | LibraryKind::Audiobooks => {
            refresh_albums(state, library_id, lib.kind, progress).await
        }
        LibraryKind::Movies | LibraryKind::Shows => match tmdb(&state.db)? {
            Some(tmdb) => refresh_videos(state, &tmdb, library_id, progress).await,
            None => Ok(0),
        },
    }
}

async fn refresh_videos(
    state: &AppState,
    tmdb: &Tmdb,
    library_id: i64,
    progress: impl Fn(f32),
) -> Result<usize> {
    let items = state.db.items(library_id)?;
    let states = state.db.meta_states(library_id)?;
    let movies: Vec<MediaItem> = items
        .iter()
        .filter(|i| i.kind == MediaKind::Movie && item_needs(states.get(&i.id), &movie_query(i)))
        .cloned()
        .collect();
    let mut shows: BTreeMap<String, Vec<&MediaItem>> = BTreeMap::new();
    for i in items.iter().filter(|i| i.kind == MediaKind::Episode) {
        shows
            .entry(
                i.show_title
                    .clone()
                    .unwrap_or_else(|| "Unknown show".into()),
            )
            .or_default()
            .push(i);
    }
    // Matched with older details: fetched again by id, keeping the match.
    let outdated: Vec<(&MediaItem, &MetaState, &ItemMeta)> = items
        .iter()
        .filter(|i| i.kind == MediaKind::Movie)
        .filter_map(|i| {
            let s = states.get(&i.id)?;
            let m = s.meta.as_ref().filter(|m| m.version < META_VERSION)?;
            Some((i, s, m))
        })
        .collect();
    let total = (movies.len() + outdated.len() + shows.len()).max(1) as f32;
    let (mut done, mut looked_up) = (0usize, 0usize);
    let mut failures = Failures::default();

    let mut lookups = futures::stream::iter(movies)
        .map(|item| {
            let tmdb = tmdb.clone();
            async move {
                let found = match_movie(&tmdb, &item).await;
                (item, found)
            }
        })
        .buffer_unordered(PARALLEL);
    while let Some((item, result)) = lookups.next().await {
        done += 1;
        progress(done as f32 / total);
        match result {
            Ok(found) => {
                failures.ok();
                store_movie(state, tmdb, item.id, &movie_query(&item), found).await?;
                looked_up += 1;
            }
            Err(e) => failures.failed(&format!("TMDB lookup of {}", item.title), &e)?,
        }
    }
    drop(lookups);

    for (item, s, old) in outdated {
        done += 1;
        progress(done as f32 / total);
        match tmdb.movie(old.tmdb_id).await {
            Ok((mut meta, pictures)) => {
                failures.ok();
                meta.locked = old.locked;
                store_movie(state, tmdb, item.id, &s.query, Some((meta, pictures))).await?;
                looked_up += 1;
            }
            Err(e) => failures.failed(&format!("TMDB details of {}", item.title), &e)?,
        }
    }

    let show_states = state.db.group_states(library_id, GroupKind::Show)?;
    for (name, episodes) in shows {
        done += 1;
        progress(done as f32 / total);
        match refresh_show(
            state,
            tmdb,
            library_id,
            &name,
            &episodes,
            show_states.get(&name),
            &states,
        )
        .await
        {
            Ok(n) => {
                failures.ok();
                looked_up += n;
            }
            Err(e) => failures.failed(&format!("TMDB lookup of {name}"), &e)?,
        }
    }
    Ok(looked_up)
}

/// Search, then details of the best result. `None`: nothing found.
async fn match_movie(tmdb: &Tmdb, item: &MediaItem) -> Result<Option<(ItemMeta, Pictures)>> {
    let results = tmdb.search_movies(&item.title, item.year).await?;
    match tmdb::pick(&results, item.year) {
        Some(r) => Ok(Some(tmdb.movie(r.id).await?)),
        None => Ok(None),
    }
}

async fn store_movie(
    state: &AppState,
    tmdb: &Tmdb,
    item_id: i64,
    query: &str,
    found: Option<(ItemMeta, Pictures)>,
) -> Result<()> {
    let Some((mut meta, pictures)) = found else {
        state.db.set_item_meta(item_id, query, None)?;
        return Ok(());
    };
    let (poster, backdrop) = download_tmdb(tmdb, &pictures, |art| {
        artwork_path(&state.thumbs_dir, item_id, art)
    })
    .await;
    (meta.has_poster, meta.has_backdrop) = (poster, backdrop);
    state.db.set_item_meta(item_id, query, Some(&meta))
}

/// Download what exists; a failure only leaves that picture out. Returns
/// `(poster, backdrop)` present.
async fn download_tmdb(
    tmdb: &Tmdb,
    p: &Pictures,
    path: impl Fn(Artwork) -> PathBuf,
) -> (bool, bool) {
    let mut got = [false, false];
    for (i, (art, src, size)) in [
        (Artwork::Poster, &p.poster, "w500"),
        (Artwork::Backdrop, &p.backdrop, "w1280"),
    ]
    .into_iter()
    .enumerate()
    {
        let dest = path(art);
        got[i] = match src {
            Some(src) => match tmdb.download(src, size, &dest).await {
                Ok(()) => true,
                Err(e) => {
                    tracing::debug!("picture {src}: {e:#}");
                    false
                }
            },
            None => false,
        };
        if !got[i] {
            let _ = tokio::fs::remove_file(&dest).await;
        }
    }
    (got[0], got[1])
}

/// Match a show (if needed), then its episodes that need it.
async fn refresh_show(
    state: &AppState,
    tmdb: &Tmdb,
    library_id: i64,
    name: &str,
    episodes: &[&MediaItem],
    show_state: Option<&GroupState>,
    states: &HashMap<i64, MetaState>,
) -> Result<usize> {
    let mut looked_up = 0;
    let show = if group_needs(show_state) {
        looked_up += 1;
        let results = tmdb.search_shows(name, None).await?;
        match tmdb::pick(&results, None) {
            Some(r) => Some(store_show(state, tmdb, library_id, name, r.id, false).await?),
            None => {
                state
                    .db
                    .set_group_meta(library_id, GroupKind::Show, name, None)?;
                None
            }
        }
    } else {
        match show_state.and_then(|s| s.meta.clone()) {
            // Older details: fetched again by id, keeping the match.
            Some(old) if old.version < META_VERSION => {
                looked_up += 1;
                let tv_id = old.source_id.parse().context("TMDB show id")?;
                Some(store_show(state, tmdb, library_id, name, tv_id, old.locked).await?)
            }
            current => current,
        }
    };
    let Some(show) = show else {
        return Ok(looked_up);
    };
    let todo: Vec<&MediaItem> = episodes
        .iter()
        .copied()
        .filter(|e| item_needs(states.get(&e.id), &episode_query(&show.source_id, e)))
        .collect();
    looked_up += match_episodes(state, tmdb, &show.source_id, &todo).await?;
    Ok(looked_up)
}

/// Details and pictures of TMDB show `tmdb_id`, stored for `name`.
async fn store_show(
    state: &AppState,
    tmdb: &Tmdb,
    library_id: i64,
    name: &str,
    tmdb_id: i64,
    locked: bool,
) -> Result<GroupMeta> {
    let (mut meta, pictures) = tmdb.show(tmdb_id).await?;
    meta.locked = locked;
    // Stored first for its id (the picture paths), then with the pictures.
    let id = state
        .db
        .set_group_meta(library_id, GroupKind::Show, name, Some(&meta))?;
    meta.id = id;
    (meta.has_poster, meta.has_backdrop) = download_tmdb(tmdb, &pictures, |art| {
        group_artwork_path(&state.thumbs_dir, id, art)
    })
    .await;
    state
        .db
        .set_group_meta(library_id, GroupKind::Show, name, Some(&meta))?;
    Ok(meta)
}

/// One request per season, then each episode's details and still.
async fn match_episodes(
    state: &AppState,
    tmdb: &Tmdb,
    show_tmdb_id: &str,
    episodes: &[&MediaItem],
) -> Result<usize> {
    let tv_id: i64 = show_tmdb_id.parse().context("TMDB show id")?;
    let mut by_season: BTreeMap<u32, Vec<&MediaItem>> = BTreeMap::new();
    for e in episodes {
        by_season.entry(e.season.unwrap_or(0)).or_default().push(e);
    }
    let mut n = 0;
    for (season, eps) in by_season {
        let details = tmdb.season(tv_id, season).await?;
        for e in eps {
            let query = episode_query(show_tmdb_id, e);
            match e
                .episode
                .and_then(|num| details.iter().find(|d| d.episode_number == num))
            {
                Some(d) => {
                    let (mut meta, pictures) = d.meta(tv_id);
                    (meta.has_poster, meta.has_backdrop) = download_tmdb(tmdb, &pictures, |art| {
                        artwork_path(&state.thumbs_dir, e.id, art)
                    })
                    .await;
                    state.db.set_item_meta(e.id, &query, Some(&meta))?;
                }
                None => state.db.set_item_meta(e.id, &query, None)?,
            }
            n += 1;
        }
    }
    Ok(n)
}

/// Albums (MusicBrainz) or books (Audible, else Open Library) of an audio
/// library.
async fn refresh_albums(
    state: &AppState,
    library_id: i64,
    kind: LibraryKind,
    progress: impl Fn(f32),
) -> Result<usize> {
    let books = kind == LibraryKind::Audiobooks;
    let mut albums: BTreeMap<String, MediaItem> = BTreeMap::new();
    for t in state.db.items(library_id)? {
        albums
            .entry(album_key(t.album_artist.as_deref(), t.album.as_deref()))
            .or_insert(t);
    }
    let states = state.db.group_states(library_id, GroupKind::Album)?;
    let todo: Vec<(String, MediaItem)> = albums
        .into_iter()
        .filter(|(key, _)| {
            let s = states.get(key);
            group_needs(s)
                // Books matched before Audible: looked up again.
                || books
                    && s.and_then(|s| s.meta.as_ref())
                        .is_some_and(|m| !m.locked && m.version < BOOK_VERSION)
        })
        .collect();
    let total = todo.len().max(1) as f32;
    let mut failures = Failures::default();
    let mut looked_up = 0;
    for (i, (key, track)) in todo.iter().enumerate() {
        progress((i + 1) as f32 / total);
        let title = track.album.clone().unwrap_or_default();
        if title.trim().is_empty() {
            continue;
        }
        let creator = track.album_artist.as_deref();
        let found = if books {
            find_book(&state.db, &title, creator).await
        } else {
            find_album(&title, creator).await
        };
        match found {
            Ok(found) => {
                failures.ok();
                store_album(state, library_id, key, found, false).await?;
                looked_up += 1;
            }
            Err(e) => failures.failed(&format!("lookup of {title}"), &e)?,
        }
    }
    Ok(looked_up)
}

/// A match for an album or book, and where its cover comes from.
enum Cover {
    MusicBrainz(String),
    OpenLibrary(i64),
    Audible(Box<audible::Product>),
}

async fn find_album(
    title: &str,
    artist: Option<&str>,
) -> Result<Option<(GroupMeta, Option<Cover>)>> {
    let mb = musicbrainz()?;
    let results = mb.search(title, artist).await?;
    Ok(musicbrainz::pick(&results).map(|rg| (rg.meta(), Some(Cover::MusicBrainz(rg.id.clone())))))
}

/// Audible first (narrators, series, square covers); Open Library when
/// Audible has nothing or can't be reached.
async fn find_book(
    db: &Db,
    title: &str,
    author: Option<&str>,
) -> Result<Option<(GroupMeta, Option<Cover>)>> {
    match audible_client(db)?.search(title, author).await {
        Ok(products) => {
            if let Some(p) = audible::pick(&products, title) {
                return Ok(Some((p.meta(), Some(Cover::Audible(Box::new(p.clone()))))));
            }
        }
        Err(e) => tracing::debug!("Audible lookup of {title}: {e:#}; trying Open Library"),
    }
    let ol = open_library()?;
    let docs = ol.search(title, author).await?;
    let Some(doc) = openlibrary::pick(&docs) else {
        return Ok(None);
    };
    let (meta, cover) = ol.work(&doc.key, Some(doc)).await?;
    Ok(Some((meta, cover.map(Cover::OpenLibrary))))
}

async fn store_album(
    state: &AppState,
    library_id: i64,
    key: &str,
    found: Option<(GroupMeta, Option<Cover>)>,
    locked: bool,
) -> Result<()> {
    let Some((mut meta, cover)) = found else {
        state
            .db
            .set_group_meta(library_id, GroupKind::Album, key, None)?;
        return Ok(());
    };
    meta.locked = locked;
    let id = state
        .db
        .set_group_meta(library_id, GroupKind::Album, key, Some(&meta))?;
    meta.id = id;
    let dest = group_artwork_path(&state.thumbs_dir, id, Artwork::Poster);
    let got = match cover {
        Some(Cover::MusicBrainz(rg)) => musicbrainz()?.download_cover(&rg, &dest).await,
        Some(Cover::OpenLibrary(c)) => open_library()?.download_cover(c, &dest).await,
        Some(Cover::Audible(p)) => audible_client(&state.db)?.download_cover(&p, &dest).await,
        None => Ok(false),
    };
    meta.has_poster = got.unwrap_or_else(|e| {
        tracing::debug!("cover: {e:#}");
        false
    });
    if !meta.has_poster {
        let _ = tokio::fs::remove_file(&dest).await;
    }
    state
        .db
        .set_group_meta(library_id, GroupKind::Album, key, Some(&meta))?;
    Ok(())
}

// ---- API ----

#[derive(Deserialize)]
pub struct SearchQuery {
    q: String,
    year: Option<i32>,
    /// Artist (albums) or author (books).
    creator: Option<String>,
}

fn is_books(db: &Db, item: &MediaItem) -> Result<bool> {
    Ok(db
        .library(item.library_id)?
        .is_some_and(|l| l.kind == LibraryKind::Audiobooks))
}

fn need_tmdb(db: &Db) -> ApiResult<Tmdb> {
    tmdb(db)?.ok_or_else(|| {
        ApiError::bad_request("Add a TMDB API key in Settings to match movies and shows.")
    })
}

/// `GET /api/items/{id}/match?q=&year=&creator=`: candidates for "Fix
/// match": movies, or the show / album / book the item belongs to.
pub async fn search(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<i64>,
    Query(q): Query<SearchQuery>,
) -> ApiResult<Json<Vec<MatchCandidate>>> {
    let item = s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?;
    let query = q.q.trim();
    if query.is_empty() {
        return Ok(Json(vec![]));
    }
    let creator = q
        .creator
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    let found: Vec<MatchCandidate> = match item.kind {
        MediaKind::Movie => need_tmdb(&s.db)?
            .search_movies(query, q.year)
            .await?
            .iter()
            .map(|r| r.candidate())
            .collect(),
        MediaKind::Episode => need_tmdb(&s.db)?
            .search_shows(query, q.year)
            .await?
            .iter()
            .map(|r| r.candidate())
            .collect(),
        MediaKind::Track if is_books(&s.db, &item)? => {
            // Both sources: Audible's results first.
            let (a, o) = tokio::join!(
                async { audible_client(&s.db)?.search(query, creator).await },
                async { open_library()?.search(query, creator).await }
            );
            if let (Err(e), Err(_)) = (&a, &o) {
                return Err(ApiError::from(anyhow::anyhow!("{e:#}")));
            }
            a.unwrap_or_default()
                .iter()
                .take(8)
                .map(|p| p.candidate())
                .chain(o.unwrap_or_default().iter().take(4).map(|d| d.candidate()))
                .collect()
        }
        MediaKind::Track => musicbrainz()?
            .search(query, creator)
            .await?
            .iter()
            .map(|r| r.candidate())
            .collect(),
    };
    Ok(Json(found.into_iter().take(12).collect()))
}

/// `POST /api/items/{id}/match`: use this match from now on (for an
/// episode, song or audiobook part: for its whole show, album or book).
pub async fn set_match(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<i64>,
    Json(m): Json<MatchRequest>,
) -> ApiResult<Json<MediaItem>> {
    let item = s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?;
    let bad_id = || ApiError::bad_request("not a valid id for this source");
    match item.kind {
        MediaKind::Movie => {
            let tmdb = need_tmdb(&s.db)?;
            let (mut meta, pictures) = tmdb.movie(m.id.parse().map_err(|_| bad_id())?).await?;
            meta.locked = true;
            store_movie(&s, &tmdb, id, &movie_query(&item), Some((meta, pictures))).await?;
        }
        MediaKind::Episode => {
            let tmdb = need_tmdb(&s.db)?;
            let name = item
                .show_title
                .clone()
                .unwrap_or_else(|| "Unknown show".into());
            let tv_id = m.id.parse().map_err(|_| bad_id())?;
            let show = store_show(&s, &tmdb, item.library_id, &name, tv_id, true).await?;
            let episodes: Vec<MediaItem> = s
                .db
                .items(item.library_id)?
                .into_iter()
                .filter(|e| {
                    e.kind == MediaKind::Episode && e.show_title.as_deref() == Some(name.as_str())
                })
                .collect();
            let refs: Vec<&MediaItem> = episodes.iter().collect();
            match_episodes(&s, &tmdb, &show.source_id, &refs).await?;
        }
        MediaKind::Track => {
            let key = album_key(item.album_artist.as_deref(), item.album.as_deref());
            let found = if let Some(asin) = m.id.strip_prefix(audible::ID_PREFIX) {
                let p = audible_client(&s.db)?
                    .product(asin)
                    .await
                    .map_err(|_| bad_id())?;
                (p.meta(), Some(Cover::Audible(Box::new(p))))
            } else if is_books(&s.db, &item)? {
                let (meta, cover) = open_library()?
                    .work(&m.id, None)
                    .await
                    .map_err(|_| bad_id())?;
                (meta, cover.map(Cover::OpenLibrary))
            } else {
                let rg = musicbrainz()?
                    .release_group(&m.id)
                    .await
                    .map_err(|_| bad_id())?;
                (rg.meta(), Some(Cover::MusicBrainz(rg.id.clone())))
            };
            store_album(&s, item.library_id, &key, Some(found), true).await?;
        }
    }
    s.emit(ServerEvent::LibraryChanged {
        library_id: item.library_id,
    });
    Ok(Json(
        s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?,
    ))
}

/// `GET /api/tmdb/{size}/{file}`: a TMDB picture (cast photos), fetched by
/// the server on first use and kept, so browsers never contact TMDB.
pub async fn tmdb_image(
    State(s): State<AppState>,
    UrlPath((size, file)): UrlPath<(String, String)>,
    req: Request,
) -> ApiResult<Response> {
    const SIZES: &[&str] = &["w92", "w185", "h632"];
    let path = format!("/{file}");
    if !SIZES.contains(&size.as_str()) || !tmdb::is_image_file(&path) {
        return Err(ApiError::not_found("picture"));
    }
    let dest = s.thumbs_dir.join("tmdb").join(&size).join(&file);
    if !tokio::fs::try_exists(&dest).await.unwrap_or(false) {
        if !enabled(&s.db) {
            return Err(ApiError::not_found("picture"));
        }
        tmdb::download_image(&http()?, &path, &size, &dest)
            .await
            .map_err(|e| ApiError(axum::http::StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    }
    let mut res = crate::stream::serve_file(dest, req).await;
    // TMDB file names change when the picture does.
    res.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    Ok(res)
}

/// How alike two movies are: same series, recommended by TMDB, same
/// director, shared cast and genres. 0: not alike.
fn likeness(a: &ItemMeta, b: &ItemMeta) -> u32 {
    let mut score = 0;
    if a.collection_id.is_some() && a.collection_id == b.collection_id {
        score += 6;
    }
    if a.related.contains(&b.tmdb_id) || b.related.contains(&a.tmdb_id) {
        score += 4;
    }
    if a.directors.iter().any(|d| b.directors.contains(d)) {
        score += 2;
    }
    let actors = |m: &ItemMeta| {
        m.cast
            .iter()
            .take(8)
            .map(|c| c.name.clone())
            .collect::<Vec<_>>()
    };
    let (ca, cb) = (actors(a), actors(b));
    score += ca.iter().filter(|n| cb.contains(n)).count().min(3) as u32;
    score += a
        .genres
        .iter()
        .filter(|g| b.genres.contains(g))
        .count()
        .min(3) as u32;
    score
}

/// Below this, two movies only share a genre or so: not worth suggesting.
const MIN_LIKENESS: u32 = 2;

/// `GET /api/items/{id}/similar`: movies in the libraries most like this one.
pub async fn similar(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<i64>,
) -> ApiResult<Json<Vec<MediaItem>>> {
    let item = s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?;
    let Some(meta) = item.meta.as_ref().filter(|_| item.kind == MediaKind::Movie) else {
        return Ok(Json(vec![]));
    };
    let mut scored: Vec<(u32, MediaItem)> = Vec::new();
    for lib in
        s.db.libraries()?
            .into_iter()
            .filter(|l| l.kind == LibraryKind::Movies)
    {
        for other in s.db.items(lib.id)? {
            if other.id == id || other.kind != MediaKind::Movie {
                continue;
            }
            // The same movie twice (another edition or copy) isn't a suggestion.
            let score = match &other.meta {
                Some(m) if m.tmdb_id != meta.tmdb_id => likeness(meta, m),
                _ => 0,
            };
            if score >= MIN_LIKENESS {
                scored.push((score, other));
            }
        }
    }
    // Best first; within a series, in release order.
    scored.sort_by(|(sa, a), (sb, b)| {
        sb.cmp(sa).then_with(|| {
            a.meta
                .as_ref()
                .and_then(|m| m.year)
                .cmp(&b.meta.as_ref().and_then(|m| m.year))
        })
    });
    Ok(Json(scored.into_iter().take(12).map(|(_, i)| i).collect()))
}

async fn artwork(path: PathBuf, req: Request) -> Response {
    crate::stream::no_cache(crate::stream::serve_file(path, req).await)
}

pub async fn item_poster(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<i64>,
    req: Request,
) -> Response {
    artwork(artwork_path(&s.thumbs_dir, id, Artwork::Poster), req).await
}

pub async fn item_backdrop(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<i64>,
    req: Request,
) -> Response {
    artwork(artwork_path(&s.thumbs_dir, id, Artwork::Backdrop), req).await
}

pub async fn group_poster(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<i64>,
    req: Request,
) -> Response {
    artwork(group_artwork_path(&s.thumbs_dir, id, Artwork::Poster), req).await
}

pub async fn group_backdrop(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<i64>,
    req: Request,
) -> Response {
    artwork(
        group_artwork_path(&s.thumbs_dir, id, Artwork::Backdrop),
        req,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(status: &str, query: &str, age: i64, locked: bool) -> MetaState {
        MetaState {
            status: status.into(),
            query: query.into(),
            fetched_at: library::now() - age,
            locked,
            meta: None,
        }
    }

    #[test]
    fn what_gets_looked_up_again() {
        let week = RETRY_NOT_FOUND + 1;
        assert!(item_needs(None, "A|2001"));
        assert!(!item_needs(
            Some(&st("matched", "A|2001", week, false)),
            "A|2001"
        ));
        assert!(
            item_needs(Some(&st("matched", "A|2001", 0, false)), "B|2001"),
            "renamed"
        );
        assert!(
            !item_needs(Some(&st("matched", "A|2001", 0, true)), "B|2001"),
            "chosen by hand"
        );
        assert!(
            !item_needs(Some(&st("not_found", "A|", 60, false)), "A|"),
            "recently tried"
        );
        assert!(item_needs(Some(&st("not_found", "A|", week, false)), "A|"));

        let g = |status: &str, age: i64, locked: bool| GroupState {
            id: 1,
            status: status.into(),
            fetched_at: library::now() - age,
            locked,
            meta: None,
        };
        assert!(group_needs(None));
        assert!(!group_needs(Some(&g("matched", week, false))));
        assert!(!group_needs(Some(&g("not_found", 60, false))));
        assert!(group_needs(Some(&g("not_found", week, false))));
    }

    #[test]
    fn likeness_of_movies() {
        let m = |id: i64,
                 coll: Option<i64>,
                 related: &[i64],
                 genres: &[&str],
                 cast: &[&str],
                 dir: &str| ItemMeta {
            tmdb_id: id,
            collection_id: coll,
            related: related.to_vec(),
            genres: genres.iter().map(|g| g.to_string()).collect(),
            cast: cast
                .iter()
                .map(|n| api_types::CastMember {
                    name: n.to_string(),
                    ..Default::default()
                })
                .collect(),
            directors: vec![dir.to_string()],
            ..Default::default()
        };
        let fellowship = m(
            120,
            Some(119),
            &[121, 122],
            &["Adventure", "Fantasy"],
            &["Elijah Wood", "Ian McKellen"],
            "Peter Jackson",
        );
        let towers = m(
            121,
            Some(119),
            &[],
            &["Adventure", "Fantasy"],
            &["Elijah Wood", "Ian McKellen"],
            "Peter Jackson",
        );
        let hollow = m(
            2668,
            None,
            &[],
            &["Fantasy", "Horror"],
            &["Johnny Depp"],
            "Tim Burton",
        );
        let rudy = m(
            14534,
            None,
            &[],
            &["Drama"],
            &["Sean Astin"],
            "David Anspaugh",
        );
        // Same series, recommended, same director, 2 actors, 2 genres.
        assert_eq!(likeness(&fellowship, &towers), 6 + 4 + 2 + 2 + 2);
        assert_eq!(
            likeness(&towers, &fellowship),
            likeness(&fellowship, &towers),
            "symmetric"
        );
        assert!(
            likeness(&fellowship, &hollow) < MIN_LIKENESS,
            "one genre isn't enough"
        );
        assert_eq!(likeness(&fellowship, &rudy), 0);
    }

    #[test]
    fn gives_up_after_failures_in_a_row() {
        let mut f = Failures::default();
        let e = anyhow::anyhow!("offline");
        assert!(f.failed("x", &e).is_ok());
        f.ok();
        assert!(f.failed("x", &e).is_ok());
        assert!(f.failed("x", &e).is_ok());
        assert!(f.failed("x", &e).is_err());
        assert!(
            Failures::default().failed("x", &BadKey.into()).is_err(),
            "a bad key stops at once"
        );
    }
}
