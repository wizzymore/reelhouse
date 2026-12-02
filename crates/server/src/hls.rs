//! Live HLS sessions, for Apple's player (Safari, WKWebView), which refuses
//! progressive streams without byte-range support.
//!
//! `GET /api/items/{id}/hls?…` returns the playlist of the session for that
//! exact URL, starting ffmpeg (writing fMP4 segments into
//! `<data>/hls/<session>/`) the first time. Apple's player re-requests the
//! original URL on every playlist refresh, so the session is keyed by the URL
//! rather than handed out via a redirect. Segment URLs in the playlist point
//! at `/api/hls/<session>/<file>`. Sessions nobody has asked for in a while
//! are killed and deleted.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, RawQuery, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use media::ffmpeg::StreamOutput;
use tokio::io::AsyncReadExt;
use tokio::process::Child;

use crate::api::{ApiError, ApiResult};
use crate::state::AppState;
use crate::stream::{StreamQuery, plan_from_query, serve_file};

/// A session no request has touched for this long is stopped.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long to wait for ffmpeg to produce the first segment.
const START_TIMEOUT: Duration = Duration::from_secs(30);

struct Session {
    dir: PathBuf,
    last_seen: Instant,
    // Dropping the session kills ffmpeg (kill_on_drop).
    _child: Child,
}

pub struct HlsSessions {
    root: PathBuf,
    sessions: Mutex<HashMap<String, Session>>,
    /// Serializes session start-up, so two requests for the same URL arriving
    /// together don't both start ffmpeg.
    starting: tokio::sync::Mutex<()>,
}

impl HlsSessions {
    /// Sessions don't survive a restart, so start from an empty directory.
    pub fn new(root: PathBuf) -> std::io::Result<Self> {
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            root,
            sessions: Mutex::default(),
            starting: tokio::sync::Mutex::default(),
        })
    }

    /// Mark a session as in use and return its directory.
    fn touch(&self, sid: &str) -> Option<PathBuf> {
        let mut map = self.sessions.lock().unwrap();
        let s = map.get_mut(sid)?;
        s.last_seen = Instant::now();
        Some(s.dir.clone())
    }

    /// Stop every session (server shutdown).
    pub async fn stop_all(&self) {
        let all: Vec<Session> = self
            .sessions
            .lock()
            .unwrap()
            .drain()
            .map(|(_, s)| s)
            .collect();
        drop(all); // kills ffmpeg
        let _ = tokio::fs::remove_dir_all(&self.root).await;
    }

    /// Stop idle sessions every few seconds.
    pub fn start_reaper(state: AppState) {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(10));
            loop {
                tick.tick().await;
                let idle: Vec<Session> = {
                    let mut map = state.hls.sessions.lock().unwrap();
                    let ids: Vec<String> = map
                        .iter()
                        .filter(|(_, s)| s.last_seen.elapsed() > IDLE_TIMEOUT)
                        .map(|(id, _)| id.clone())
                        .collect();
                    ids.iter().filter_map(|id| map.remove(id)).collect()
                };
                for s in idle {
                    tracing::debug!(dir = %s.dir.display(), "stopping idle HLS session");
                    let dir = s.dir.clone();
                    drop(s); // kills ffmpeg
                    let _ = tokio::fs::remove_dir_all(dir).await;
                }
            }
        });
    }
}

/// Session id for a stream URL: the same item and query always map to the
/// same session.
fn session_id(item: i64, query: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (item, query).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The playlist for this stream URL, starting the session if needed.
pub async fn start(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    RawQuery(raw): RawQuery,
    Query(q): Query<StreamQuery>,
) -> ApiResult<Response> {
    let sid = session_id(id, raw.as_deref().unwrap_or_default());
    let _guard = s.hls.starting.lock().await;
    if s.hls.touch(&sid).is_none() {
        start_session(&s, id, &q, &sid).await?;
    }
    drop(_guard);
    playlist_response(&s, &sid).await
}

async fn start_session(s: &AppState, id: i64, q: &StreamQuery, sid: &str) -> ApiResult<()> {
    let (files, info, plan) = plan_from_query(s, id, q)?;
    if plan.container != "mp4" {
        return Err(ApiError::bad_request("HLS output needs the mp4 container"));
    }
    let dir = s.hls.root.join(sid);
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::create_dir_all(&dir).await?;

    let keyframe = crate::stream::stream_keyframe(&files.path, q.start(), &plan).await;
    let args = media::ffmpeg::stream_args(
        &files.path,
        q.start(),
        keyframe,
        &plan,
        &info,
        StreamOutput::Hls { dir: &dir },
    );
    tracing::debug!("hls {id}: ffmpeg {}", args.join(" "));
    let mut child = media::command("ffmpeg")
        .args(&args)
        // ffmpeg puts the fMP4 init segment next to the playlist by looking for
        // the last `/` in its path. A Windows path has none, so `init.mp4` went
        // to ffmpeg's working directory, every session's init request was a 404,
        // and players fell back to progressive streams. Run it in the session dir.
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow::anyhow!("starting ffmpeg: {e}"))?;
    let mut stderr = child.stderr.take().expect("piped");

    // Wait until the playlist lists at least one segment.
    let playlist = dir.join("index.m3u8");
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if tokio::fs::read_to_string(&playlist)
            .await
            .is_ok_and(|p| p.contains("#EXTINF"))
        {
            break;
        }
        if let Some(status) = child.try_wait()? {
            // ffmpeg finished: either a very short file (fine, the playlist
            // check above passes next round) or a failure.
            if tokio::fs::metadata(&playlist).await.is_ok() {
                continue;
            }
            let mut msg = String::new();
            let _ = stderr.read_to_string(&mut msg).await;
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(anyhow::anyhow!("ffmpeg exited ({status}): {}", msg.trim()).into());
        }
        if Instant::now() > deadline {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(anyhow::anyhow!("timed out waiting for the first HLS segment").into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Log ffmpeg errors that happen later in the session.
    tokio::spawn(async move {
        let mut msg = String::new();
        let _ = stderr.read_to_string(&mut msg).await;
        let msg = msg.trim();
        if !msg.is_empty() {
            tracing::warn!(item = id, "ffmpeg (hls): {msg}");
        }
    });

    s.hls.sessions.lock().unwrap().insert(
        sid.to_string(),
        Session {
            dir,
            last_seen: Instant::now(),
            _child: child,
        },
    );
    Ok(())
}

async fn playlist_response(s: &AppState, sid: &str) -> ApiResult<Response> {
    let dir = s
        .hls
        .touch(sid)
        .ok_or_else(|| ApiError::not_found("HLS session"))?;
    let playlist = tokio::fs::read_to_string(dir.join("index.m3u8")).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        rewrite_playlist(&playlist, &format!("/api/hls/{sid}/")),
    )
        .into_response())
}

/// Serve a session's playlist or segment.
pub async fn serve(
    State(s): State<AppState>,
    Path((sid, file)): Path<(String, String)>,
    req: Request,
) -> ApiResult<Response> {
    let safe = |n: &str| {
        !n.is_empty()
            && !n.starts_with('.')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
    };
    if !safe(&sid) || !safe(&file) {
        return Err(ApiError::bad_request("bad HLS path"));
    }
    let dir = s
        .hls
        .touch(&sid)
        .ok_or_else(|| ApiError::not_found("HLS session"))?;

    if file == "index.m3u8" {
        return playlist_response(&s, &sid).await;
    }

    let mut res = serve_file(FsPath::new(&dir).join(&file), req).await;
    if file.ends_with(".m4s") {
        res.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("video/iso.segment"),
        );
    }
    Ok(res)
}

/// Point segment and init URIs at `base`, and add `#EXT-X-START` at 0: a
/// playlist without `#EXT-X-ENDLIST` looks live, and players would otherwise
/// start near the live edge instead of where the user asked.
fn rewrite_playlist(playlist: &str, base: &str) -> String {
    let mut out = String::with_capacity(playlist.len() + 256);
    for line in playlist.lines() {
        if line.is_empty() {
            continue;
        } else if line == "#EXTM3U" {
            out.push_str("#EXTM3U\n#EXT-X-START:TIME-OFFSET=0,PRECISE=YES\n");
            continue;
        } else if line.starts_with("#EXT-X-START") {
            continue;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:URI=\"") {
            out.push_str(&format!("#EXT-X-MAP:URI=\"{base}{rest}"));
        } else if line.starts_with('#') {
            out.push_str(line);
        } else {
            out.push_str(base);
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_rewrite() {
        let p =
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4.0,\nseg00000.m4s\n";
        assert_eq!(
            rewrite_playlist(p, "/api/hls/ab/"),
            "#EXTM3U\n#EXT-X-START:TIME-OFFSET=0,PRECISE=YES\n#EXT-X-VERSION:7\n\
             #EXT-X-MAP:URI=\"/api/hls/ab/init.mp4\"\n#EXTINF:4.0,\n/api/hls/ab/seg00000.m4s\n"
        );
    }

    #[test]
    fn same_url_same_session() {
        assert_eq!(session_id(3, "c=mp4&v=copy"), session_id(3, "c=mp4&v=copy"));
        assert_ne!(
            session_id(3, "c=mp4&v=copy"),
            session_id(3, "c=mp4&v=copy&start=10")
        );
        assert_ne!(session_id(3, "c=mp4"), session_id(4, "c=mp4"));
    }
}
