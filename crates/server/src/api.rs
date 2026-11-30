//! JSON API handlers.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;

use api_types::{
    FsEntry, FsListing, HomeResponse, Job, Library, LibraryUpdate, MediaItem, MediaKind,
    NewLibrary, OptimizeRequest, ProgressUpdate, ServerEvent, ServerInfo, ServerStatus,
    SettingsUpdate, ShowSubtitlePref, TrackPrefs, UpdateStatus,
};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing};
use futures::{Stream, StreamExt};
use serde::Deserialize;
use tokio_stream::wrappers::BroadcastStream;

use crate::hls;
use crate::jobs;
use crate::metadata;
use crate::state::AppState;
use crate::stream;

pub struct ApiError(pub StatusCode, pub String);

impl ApiError {
    pub fn not_found(what: &str) -> Self {
        Self(StatusCode::NOT_FOUND, format!("{what} not found"))
    }
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, msg.into())
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        let e = e.into();
        tracing::warn!("request failed: {e:#}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

pub fn router() -> Router<AppState> {
    use routing::{delete, get, post, put};
    Router::new()
        .route("/info", get(info))
        .route("/status", get(status))
        .route("/settings", put(update_settings))
        .route("/events", get(events))
        .route("/fs", get(fs_list))
        .route("/home", get(home))
        .route("/search", get(search))
        .route("/libraries", get(libraries).post(create_library))
        .route(
            "/libraries/{id}",
            delete(delete_library).put(update_library),
        )
        .route("/libraries/{id}/scan", post(scan_library))
        .route("/libraries/{id}/items", get(library_items))
        .route("/items/{id}", get(item))
        .route("/items/{id}/next", get(next_episode))
        .route("/items/{id}/thumbnail", get(stream::thumbnail))
        .route("/items/{id}/thumbnail/hdr", get(stream::hdr_thumbnail))
        .route(
            "/items/{id}/thumbnail/portrait",
            get(stream::portrait_thumbnail),
        )
        .route("/items/{id}/poster", get(metadata::item_poster))
        .route("/items/{id}/backdrop", get(metadata::item_backdrop))
        .route(
            "/items/{id}/match",
            get(metadata::search).post(metadata::set_match),
        )
        .route("/items/{id}/similar", get(metadata::similar))
        .route("/tmdb/{size}/{file}", get(metadata::tmdb_image))
        .route("/groups/{id}/poster", get(metadata::group_poster))
        .route("/groups/{id}/backdrop", get(metadata::group_backdrop))
        .route("/items/{id}/playback", post(stream::playback))
        .route("/items/{id}/file", get(stream::original_file))
        .route("/items/{id}/optimized/file", get(stream::optimized_file))
        .route("/items/{id}/stream", get(stream::live_stream))
        .route("/items/{id}/hls", get(hls::start))
        .route("/items/{id}/seek", get(stream::seek_point))
        .route("/hls/{sid}/{file}", get(hls::serve))
        .route("/items/{id}/subtitles/{index}", get(stream::subtitles))
        .route("/items/{id}/progress", put(set_progress))
        .route("/items/{id}/tracks", put(set_track_prefs))
        .route("/items/{id}/optimize", post(optimize_item))
        .route("/items/{id}/optimized", delete(delete_optimized))
        .route("/admin/shutdown", post(admin_shutdown))
        .route("/update", get(update_status))
        .route("/update/check", post(update_check))
        .route("/update/install", post(update_install))
        .route("/jobs", get(list_jobs))
        .route("/jobs/{id}/cancel", post(cancel_job))
}

/// Stop the server. Used by `reelhouse-server stop`; only accepted from the
/// server machine itself, so nobody else on the LAN can shut it down.
async fn admin_shutdown(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> ApiResult<StatusCode> {
    if !peer.ip().is_loopback() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "only allowed from the server machine".into(),
        ));
    }
    tracing::info!("shutdown requested from the command line");
    s.shutdown.cancel();
    Ok(StatusCode::ACCEPTED)
}

async fn update_status() -> Json<UpdateStatus> {
    Json(crate::update::status())
}

async fn update_check() -> ApiResult<Json<UpdateStatus>> {
    if !crate::update::enabled() {
        return Err(ApiError::bad_request(
            "self-update is disabled for this build",
        ));
    }
    // Errors are recorded in the status.
    let _ = crate::update::check().await;
    Ok(Json(crate::update::status()))
}

/// This machine or the local network: loopback, private IPv4 (10/8,
/// 172.16/12, 192.168/16), link-local, IPv6 unique-local (fc00::/7) and
/// link-local (fe80::/10), also as IPv4-mapped IPv6. Not public addresses,
/// i.e. not someone reaching a forwarded port from the internet.
fn is_local_network(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local_network(IpAddr::V4(v4));
            }
            v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local()
        }
    }
}

/// Install the available update and restart. Accepted from the local
/// network, not only the server machine: there are no accounts, but the
/// worst anyone can do is install the latest official release (fixed
/// source, SHA-256 checked, newer versions only), which restarts the server.
async fn update_install(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> ApiResult<StatusCode> {
    if !is_local_network(peer.ip()) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "updates can only be installed from the local network".into(),
        ));
    }
    if !crate::update::enabled() {
        return Err(ApiError::bad_request(
            "self-update is disabled for this build",
        ));
    }
    let s2 = s.clone();
    tokio::spawn(async move {
        match crate::update::install(&s2.data_dir).await {
            // Stop; the background process starts the new version.
            Ok(_) => s2.shutdown.cancel(),
            Err(e) => tracing::warn!("update failed: {e:#}"),
        }
    });
    Ok(StatusCode::ACCEPTED)
}

async fn info(State(s): State<AppState>) -> Json<ServerInfo> {
    Json(s.info())
}

async fn status(State(s): State<AppState>) -> Json<ServerStatus> {
    Json(ServerStatus {
        info: s.info(),
        ffmpeg_version: s.ffmpeg_version.clone(),
        hw: s.encoders.info(),
        default_optimize_profile: s.default_profile(),
        data_dir: s.data_dir.display().to_string(),
        online_metadata: metadata::enabled(&s.db),
        tmdb: metadata::key(&s.db).is_some(),
        tmdb_from_env: metadata::key_from_env(),
        audible_store: metadata::audible_store(&s.db),
        audible_stores: metadata::audible_stores(),
    })
}

async fn update_settings(
    State(s): State<AppState>,
    Json(u): Json<SettingsUpdate>,
) -> ApiResult<Json<ServerStatus>> {
    if let Some(name) = u
        .name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
    {
        s.db.set_setting("server_name", &name)?;
        // Takes effect in mDNS on the next restart; the API reflects it now.
        s.info.write().unwrap_or_else(|e| e.into_inner()).name = name;
    }
    if let Some(p) = u.default_optimize_profile {
        s.db.set_setting("default_optimize_profile", p.as_str())?;
    }
    let mut look_up = false;
    if let Some(key) = &u.tmdb_api_key {
        if metadata::key_from_env() {
            return Err(ApiError::bad_request(
                "The TMDB key is set with REELHOUSE_TMDB_KEY on the server; change it there.",
            ));
        }
        metadata::set_key(&s.db, key).await?;
        look_up |= !key.trim().is_empty();
    }
    if let Some(store) = u.audible_store.as_deref() {
        metadata::set_audible_store(&s.db, store)?;
    }
    if let Some(on) = u.online_metadata {
        look_up |= on && !metadata::enabled(&s.db);
        metadata::set_enabled(&s.db, on)?;
    }
    if look_up && metadata::enabled(&s.db) {
        metadata::refresh_all(&s);
    }
    Ok(status(State(s)).await)
}

async fn events(State(s): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // Ends when the server stops: an open event stream (any browser tab)
    // would otherwise keep the graceful shutdown waiting forever, and an
    // installed update would never restart. Browsers reconnect by themselves.
    let shutdown = s.shutdown.clone();
    let stream = BroadcastStream::new(s.events.subscribe())
        .filter_map(|e| async move {
            let e = e.ok()?;
            Some(Ok(Event::default().json_data(e).ok()?))
        })
        .take_until(async move { shutdown.cancelled().await });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct FsQuery {
    path: Option<String>,
}

/// Places to start browsing from; see [`FsListing::roots`].
fn fs_roots() -> Vec<FsEntry> {
    #[cfg(windows)]
    {
        // A drive without media (an empty card reader or DVD drive) doesn't
        // exist as a path, so it is left out.
        ('A'..='Z')
            .map(|d| format!(r"{d}:\"))
            .filter(|p| std::path::Path::new(p).is_dir())
            .map(|p| FsEntry {
                name: p.trim_end_matches('\\').to_string(),
                path: p,
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        let mut roots = vec![FsEntry {
            name: "/".into(),
            path: "/".into(),
        }];
        if cfg!(target_os = "macos")
            && let Ok(entries) = std::fs::read_dir("/Volumes")
        {
            let mut volumes: Vec<FsEntry> = entries
                .filter_map(Result::ok)
                // The startup disk appears here as a link to `/`.
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| FsEntry {
                    name: e.file_name().to_string_lossy().into_owned(),
                    path: e.path().display().to_string(),
                })
                .collect();
            volumes.sort_by_key(|v| v.name.to_lowercase());
            roots.extend(volumes);
        }
        roots
    }
}

async fn fs_list(Query(q): Query<FsQuery>) -> ApiResult<Json<FsListing>> {
    let path = match q.path.filter(|p| !p.is_empty()) {
        // `D:` alone means "the current folder on D:"; the user means `D:\`.
        Some(p) if cfg!(windows) && p.len() == 2 && p.ends_with(':') => PathBuf::from(p + "\\"),
        Some(p) => PathBuf::from(p),
        None => directories::UserDirs::new()
            .map_or_else(|| PathBuf::from("/"), |u| u.home_dir().to_path_buf()),
    };
    let mut dirs: Vec<FsEntry> = std::fs::read_dir(&path)
        .map_err(|e| ApiError::bad_request(format!("{}: {e}", path.display())))?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()) && e.path().is_dir())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| FsEntry {
            name: e.file_name().to_string_lossy().into_owned(),
            path: e.path().display().to_string(),
        })
        .collect();
    dirs.sort_by_key(|d| d.name.to_lowercase());
    let suggested_kind = {
        let path = path.clone();
        tokio::task::spawn_blocking(move || library::scan::suggest_kind(&path))
            .await
            .ok()
            .flatten()
    };
    // Checking drives can be slow (e.g. a sleeping network drive).
    let roots = tokio::task::spawn_blocking(fs_roots)
        .await
        .unwrap_or_default();
    Ok(Json(FsListing {
        suggested_kind,
        roots,
        parent: path.parent().map(|p| p.display().to_string()),
        path: path.display().to_string(),
        dirs,
    }))
}

async fn home(State(s): State<AppState>) -> ApiResult<Json<HomeResponse>> {
    Ok(Json(HomeResponse {
        continue_watching: s.db.continue_watching(20)?,
        recently_added: s.db.recently_added(30)?,
    }))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(
    State(s): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> ApiResult<Json<Vec<MediaItem>>> {
    Ok(Json(s.db.search(q.q.trim(), 100)?))
}

async fn libraries(State(s): State<AppState>) -> ApiResult<Json<Vec<Library>>> {
    Ok(Json(s.db.libraries()?))
}

async fn create_library(
    State(s): State<AppState>,
    Json(mut l): Json<NewLibrary>,
) -> ApiResult<Json<Library>> {
    l.name = l.name.trim().to_string();
    let path = PathBuf::from(l.path.trim());
    if l.name.is_empty() {
        return Err(ApiError::bad_request("name is required"));
    }
    if !path.is_dir() {
        return Err(ApiError::bad_request(format!(
            "{} is not a folder on the server",
            path.display()
        )));
    }
    l.path = library::plain_path(&path.canonicalize()?.display().to_string());
    let id = s.db.create_library(&l)?;
    s.watcher.watch(id, std::path::Path::new(&l.path));
    jobs::enqueue_scan(&s, id)?;
    Ok(Json(
        s.db.library(id)?
            .ok_or_else(|| ApiError::not_found("library"))?,
    ))
}

async fn delete_library(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    let lib =
        s.db.library(id)?
            .ok_or_else(|| ApiError::not_found("library"))?;
    s.watcher.unwatch(std::path::Path::new(&lib.path));
    // Clean up generated files for its items before the rows cascade away.
    for item in s.db.items(id)? {
        library::scan::remove_thumbnails(&s.thumbs_dir, item.id).await;
        if let Ok(Some(f)) = s.db.item_files(item.id)
            && let Some((p, _, _)) = f.optimized
        {
            let _ = tokio::fs::remove_file(p).await;
        }
    }
    for kind in [library::db::GroupKind::Show, library::db::GroupKind::Album] {
        for g in s.db.group_states(id, kind)?.into_values() {
            library::scan::remove_group_artwork(&s.thumbs_dir, g.id).await;
        }
    }
    s.db.delete_library(id)?;
    // DLNA clients list libraries at their root.
    s.emit(ServerEvent::LibraryChanged { library_id: id });
    Ok(StatusCode::NO_CONTENT)
}

async fn update_library(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(u): Json<LibraryUpdate>,
) -> ApiResult<Json<Library>> {
    let before =
        s.db.library(id)?
            .ok_or_else(|| ApiError::not_found("library"))?;
    let name = u.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    s.db.update_library(id, name, u.kind)?;
    if u.kind.is_some_and(|k| k != before.kind) {
        // Sort the files again under the new type.
        jobs::enqueue_scan(&s, id)?;
    }
    s.emit(ServerEvent::LibraryChanged { library_id: id });
    Ok(Json(
        s.db.library(id)?
            .ok_or_else(|| ApiError::not_found("library"))?,
    ))
}

async fn scan_library(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    s.db.library(id)?
        .ok_or_else(|| ApiError::not_found("library"))?;
    jobs::enqueue_scan(&s, id)?;
    Ok(StatusCode::ACCEPTED)
}

async fn library_items(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Vec<MediaItem>>> {
    Ok(Json(s.db.items(id)?))
}

async fn item(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<MediaItem>> {
    let mut item = s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?;
    if item.kind == MediaKind::Episode
        && let Some(show) = &item.show_title
    {
        item.show_subtitle = s.db.show_subtitle(item.library_id, show)?;
    }
    Ok(Json(item))
}

/// `GET /api/items/{id}/next`: the episode after this one (`null` if none).
async fn next_episode(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Option<MediaItem>>> {
    Ok(Json(s.db.next_episode(id)?))
}

async fn set_progress(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(p): Json<ProgressUpdate>,
) -> ApiResult<StatusCode> {
    s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?;
    // Within the last 5% (or 2 minutes for long films) counts as watched.
    let auto_watched = p.duration_secs.is_some_and(|d| {
        d > 0.0 && (p.position_secs / d > 0.95 || d - p.position_secs < 120.0 && d > 1200.0)
    });
    let watched = p.watched.unwrap_or(auto_watched);
    let position = if p.watched == Some(true) {
        0.0
    } else {
        p.position_secs.max(0.0)
    };
    s.db.set_progress(id, position, watched)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remember the subtitle / audio track chosen in the player.
async fn set_track_prefs(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(p): Json<TrackPrefs>,
) -> ApiResult<StatusCode> {
    let item = s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?;
    if p.subtitle.is_some_and(|i| i < -1) {
        return Err(ApiError::bad_request(
            "subtitle must be a track index or -1 (off)",
        ));
    }
    s.db.set_track_prefs(id, &p)?;
    // An episode's choice also becomes the show's: its other episodes start
    // with the same kind of subtitles (or none).
    if item.kind == MediaKind::Episode
        && let (Some(show), Some(sub)) = (&item.show_title, p.subtitle)
    {
        let pref = if sub == -1 {
            Some(ShowSubtitlePref {
                off: true,
                language: None,
                forced: false,
                title: None,
            })
        } else {
            item.info.as_ref().and_then(|info| {
                info.subtitle_tracks
                    .iter()
                    .find(|t| t.index as i32 == sub)
                    .map(|t| ShowSubtitlePref {
                        off: false,
                        language: t.language.clone(),
                        forced: t.forced,
                        title: t.title.clone(),
                    })
            })
        };
        if let Some(pref) = pref {
            s.db.set_show_subtitle(item.library_id, show, &pref)?;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn optimize_item(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    body: Option<Json<OptimizeRequest>>,
) -> ApiResult<Json<Job>> {
    s.db.item(id)?.ok_or_else(|| ApiError::not_found("item"))?;
    let profile = body
        .and_then(|b| b.0.profile)
        .unwrap_or_else(|| s.default_profile());
    Ok(Json(jobs::enqueue_optimize(&s, id, profile)?))
}

async fn delete_optimized(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    if let Some((p, _, _)) = files.optimized {
        let _ = tokio::fs::remove_file(p).await;
    }
    s.db.set_optimized(id, None)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_jobs(State(s): State<AppState>) -> ApiResult<Json<Vec<Job>>> {
    Ok(Json(s.db.jobs(50)?))
}

async fn cancel_job(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    if s.jobs.cancel(id) {
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(ApiError::not_found("running job"))
    }
}

#[cfg(test)]
mod tests {
    use super::is_local_network;

    #[test]
    fn local_network_addresses() {
        for ip in [
            "127.0.0.1",
            "192.168.1.128",
            "10.0.0.5",
            "172.20.1.1",
            "169.254.3.4",
            "::1",
            "fe80::18f8:9916:5c1e:3b7",
            "fd12:3456::1",
            "::ffff:192.168.1.7",
        ] {
            assert!(is_local_network(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "172.32.0.1",
            "2a02:2f01:7211:dd00:181f:5f34:2839:7e91",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_local_network(ip.parse().unwrap()), "{ip}");
        }
    }
}
