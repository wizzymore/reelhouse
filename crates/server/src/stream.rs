//! Playback: decisions, direct file serving, live remux/transcode streams,
//! subtitles and thumbnails.

use std::path::PathBuf;
use std::process::Stdio;

use api_types::{
    MediaInfo, PlaybackDecision, PlaybackMode, PlaybackRequest, SeekPoint, SubtitleRef,
};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use futures::StreamExt;
use media::ffmpeg::StreamOutput;
use media::{Plan, StreamAction};
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::api::{ApiError, ApiResult};
use crate::state::AppState;

pub async fn playback(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<PlaybackRequest>,
) -> ApiResult<Json<PlaybackDecision>> {
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    let info = files
        .info
        .clone()
        .ok_or_else(|| ApiError::bad_request("item has not been probed yet"))?;

    let subtitles: Vec<SubtitleRef> = info
        .subtitle_tracks
        .iter()
        .filter(|t| t.text_based)
        .map(|t| SubtitleRef {
            index: t.index,
            label: t
                .title
                .clone()
                .or_else(|| t.language.clone())
                .unwrap_or_else(|| format!("Track {}", t.index + 1)),
            language: t.language.clone(),
            url: format!("/api/items/{id}/subtitles/{}", t.index),
        })
        .collect();

    // An optimized copy that plays directly beats anything we'd do live.
    if !req.force_transcode
        && let Some((_, _, oinfo)) = &files.optimized
    {
        let plan = media::decide(oinfo, &req.caps, req.audio_track, false, &s.encoders);
        if plan.mode == PlaybackMode::Direct {
            return Ok(Json(decision(
                &plan,
                format!("/api/items/{id}/optimized/file"),
                oinfo.duration_secs,
                "optimized copy plays natively".into(),
                subtitles,
            )));
        }
    }

    let plan = media::decide(
        &info,
        &req.caps,
        req.audio_track,
        req.force_transcode,
        &s.encoders,
    );
    let url = if plan.mode == PlaybackMode::Direct {
        format!("/api/items/{id}/file")
    } else {
        let v = match &plan.video {
            StreamAction::Copy => "copy",
            StreamAction::Encode { codec, .. } => codec,
        };
        let a = match &plan.audio {
            None => "none",
            Some(StreamAction::Copy) => "copy",
            Some(StreamAction::Encode { codec, .. }) => codec,
        };
        // Apple's player only plays live streams as HLS.
        let endpoint = if req.caps.hls && plan.container == "mp4" {
            "hls"
        } else {
            "stream"
        };
        let mut url = format!(
            "/api/items/{id}/{endpoint}?c={}&v={v}&a={a}&t={}",
            plan.container, plan.audio_track
        );
        if let Some(h) = plan.scale_height {
            url.push_str(&format!("&h={h}"));
        }
        url
    };
    tracing::info!(item = id, mode = ?plan.mode, "{}", plan.reason);
    let mut d = decision(
        &plan,
        url,
        info.duration_secs,
        plan.reason.clone(),
        subtitles,
    );
    if d.url.contains("/hls?") {
        d.mime = "application/vnd.apple.mpegurl".into();
    }
    Ok(Json(d))
}

fn decision(
    plan: &Plan,
    url: String,
    duration: Option<f64>,
    reason: String,
    subtitles: Vec<SubtitleRef>,
) -> PlaybackDecision {
    PlaybackDecision {
        mode: plan.mode,
        url,
        mime: plan.mime(),
        container: plan.container.clone(),
        video_codec: plan.video_codec.clone(),
        audio_codec: plan.audio_codec.clone(),
        native_seek: plan.mode == PlaybackMode::Direct,
        duration_secs: duration,
        reason,
        subtitles,
        audio_track: plan.audio_track,
    }
}

pub async fn serve_file(path: PathBuf, req: Request) -> Response {
    // Audiobooks: `.m4b` is MP4; the guessed `audio/m4b` isn't a type
    // browsers know.
    let m4b = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m4b"));
    // ServeFile never fails (its error type is `Infallible`); I/O errors
    // come back as responses.
    let Ok(mut res) = ServeFile::new(path).oneshot(req).await;
    if m4b {
        res.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mp4"));
    }
    res.into_response()
}

pub async fn original_file(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    req: Request,
) -> ApiResult<Response> {
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    Ok(serve_file(files.path, req).await)
}

pub async fn optimized_file(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    req: Request,
) -> ApiResult<Response> {
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    let (path, _, _) = files
        .optimized
        .ok_or_else(|| ApiError::not_found("optimized version"))?;
    Ok(serve_file(path, req).await)
}

pub async fn thumbnail(State(s): State<AppState>, Path(id): Path<i64>, req: Request) -> Response {
    let res = serve_file(library::scan::thumbnail_path(&s.thumbs_dir, id), req).await;
    thumbnail_response(res, None)
}

/// The HDR version of an HDR video's thumbnail (AVIF). Falls back to the
/// JPEG while there is none (not made yet, or ffmpeg can't), so the UI can
/// ask for it whenever the video is HDR.
pub async fn hdr_thumbnail(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    req: Request,
) -> Response {
    let avif = library::scan::hdr_thumbnail_path(&s.thumbs_dir, id);
    if tokio::fs::try_exists(&avif).await.unwrap_or(false) {
        let res = serve_file(avif, req).await;
        return thumbnail_response(res, Some("image/avif"));
    }
    thumbnail(State(s), Path(id), req).await
}

/// The portrait (2:3) thumbnail of a video, for poster cards without a
/// poster. Falls back to the normal one while there is none.
pub async fn portrait_thumbnail(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    req: Request,
) -> Response {
    let portrait = library::scan::portrait_thumbnail_path(&s.thumbs_dir, id);
    if tokio::fs::try_exists(&portrait).await.unwrap_or(false) {
        return no_cache(serve_file(portrait, req).await);
    }
    thumbnail(State(s), Path(id), req).await
}

fn thumbnail_response(mut res: Response, mime: Option<&'static str>) -> Response {
    if let Some(mime) = mime
        && res.headers().contains_key(header::CONTENT_TYPE)
    {
        res.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    }
    no_cache(res)
}

/// Pictures that can change at the same URL (thumbnails made again, a new
/// match's poster): revalidated each time, a cheap 304 on the LAN.
pub fn no_cache(mut res: Response) -> Response {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    res
}

#[derive(Deserialize)]
pub struct StreamQuery {
    /// Output container: `mp4` or `webm`.
    c: String,
    /// `copy` or a target codec (`h264`, `vp9`, `av1`).
    v: String,
    /// `none`, `copy`, `aac` or `opus`.
    a: String,
    /// Audio track index.
    #[serde(default)]
    t: u32,
    /// Downscale height.
    h: Option<u32>,
    /// Start offset in seconds.
    #[serde(default)]
    start: f64,
}

impl StreamQuery {
    pub fn start(&self) -> f64 {
        self.start.max(0.0)
    }
}

/// Load an item and rebuild the stream plan described by the query string.
pub fn plan_from_query(
    s: &AppState,
    id: i64,
    q: &StreamQuery,
) -> ApiResult<(library::db::ItemFiles, MediaInfo, Plan)> {
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    let info = files
        .info
        .clone()
        .ok_or_else(|| ApiError::bad_request("item has not been probed yet"))?;
    if !matches!(q.c.as_str(), "mp4" | "webm") {
        return Err(ApiError::bad_request("container must be mp4 or webm"));
    }
    let src_v = info
        .video
        .as_ref()
        .map(|v| v.codec.clone())
        .unwrap_or_default();
    let video = match q.v.as_str() {
        "copy" => StreamAction::Copy,
        codec @ ("h264" | "vp9" | "av1") => StreamAction::Encode {
            codec: codec.into(),
            encoder: s
                .encoders
                .video_encoder(codec)
                .ok_or_else(|| ApiError::bad_request(format!("no {codec} encoder available")))?
                .into(),
        },
        other => {
            return Err(ApiError::bad_request(format!(
                "unsupported video target {other}"
            )));
        }
    };
    let audio = match q.a.as_str() {
        "none" => None,
        "copy" => Some(StreamAction::Copy),
        "aac" => Some(StreamAction::Encode {
            codec: "aac".into(),
            encoder: "aac".into(),
        }),
        "opus" => Some(StreamAction::Encode {
            codec: "opus".into(),
            encoder: "libopus".into(),
        }),
        other => {
            return Err(ApiError::bad_request(format!(
                "unsupported audio target {other}"
            )));
        }
    };
    let audio = audio.filter(|_| !info.audio_tracks.is_empty());
    // Same HDR handling as when the stream was decided (it follows from the
    // source, the target codec and this machine's encoders).
    let hdr = match &video {
        StreamAction::Encode { codec, encoder } => {
            media::decide::hdr_for(&info, codec, encoder, &s.encoders)
        }
        StreamAction::Copy => media::Hdr::None,
    };
    let plan = Plan {
        audio_only: info.video.is_none(),
        mode: PlaybackMode::Transcode,
        container: q.c.clone(),
        video_codec: if q.v == "copy" { src_v } else { q.v.clone() },
        audio_codec: q.a.clone(),
        video,
        audio,
        audio_track: q.t.min(info.audio_tracks.len().saturating_sub(1) as u32),
        scale_height: q.h,
        hdr,
        reason: String::new(),
    };
    Ok((files, info, plan))
}

/// Progressive fMP4/WebM stream on the response body (Chromium, Firefox).
pub async fn live_stream(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<StreamQuery>,
) -> ApiResult<Response> {
    let (files, info, plan) = plan_from_query(&s, id, &q)?;
    let keyframe = stream_keyframe(&files.path, q.start(), &plan).await;
    let args = media::ffmpeg::stream_args(
        &files.path,
        q.start(),
        keyframe,
        &plan,
        &info,
        StreamOutput::Pipe,
    );
    tracing::debug!("stream {id}: ffmpeg {}", args.join(" "));
    let mut child = media::command("ffmpeg")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // The client closing the connection drops the body, which drops the
        // child, which kills ffmpeg.
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow::anyhow!("starting ffmpeg: {e}"))?;
    let stdout = child.stdout.take().expect("piped");
    if let Some(mut stderr) = child.stderr.take() {
        tokio::spawn(async move {
            let mut msg = String::new();
            let _ = stderr.read_to_string(&mut msg).await;
            let msg = msg.trim();
            // A client hanging up shows up as a broken pipe; that's normal.
            if !msg.is_empty() && !msg.contains("Broken pipe") {
                tracing::warn!(item = id, "ffmpeg: {msg}");
            }
        });
    }
    let body = ReaderStream::with_capacity(stdout, 256 * 1024).map(move |chunk| {
        let _owned = &child;
        chunk
    });
    let mime = plan.mime();
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        Body::from_stream(body),
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct SeekQuery {
    t: f64,
}

/// For a stream that copies the video and starts past 0: the source time the
/// stream's time 0 will correspond to (see `stream_args`).
pub async fn stream_keyframe(path: &std::path::Path, start: f64, plan: &Plan) -> Option<f64> {
    if plan.audio_only || plan.video != StreamAction::Copy || start <= 0.0 {
        return None;
    }
    media::probe::copy_stream_start(path, start)
        .await
        .map_err(|e| tracing::warn!("keyframe lookup failed: {e:#}"))
        .ok()
}

/// Where a stream that copies the video and is asked to start at `t` really
/// starts. Players request the stream with `start=t`, and use this as their
/// clock offset and for shifting subtitles.
pub async fn seek_point(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<SeekQuery>,
) -> ApiResult<Json<SeekPoint>> {
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    // Same rounding as the stream's `-ss`, so the same keyframe is found.
    let t = (q.t.max(0.0) * 1000.0).round() / 1000.0;
    let start = match media::probe::copy_stream_start(&files.path, t).await {
        Ok(k) => k,
        Err(e) => {
            tracing::warn!(item = id, "keyframe lookup failed: {e:#}");
            t
        }
    };
    Ok(Json(SeekPoint { start }))
}

#[derive(Deserialize)]
pub struct SubQuery {
    #[serde(default)]
    start: f64,
}

pub async fn subtitles(
    State(s): State<AppState>,
    Path((id, index)): Path<(i64, String)>,
    Query(q): Query<SubQuery>,
) -> ApiResult<Response> {
    let index: u32 = index
        .trim_end_matches(".vtt")
        .parse()
        .map_err(|_| ApiError::bad_request("bad subtitle index"))?;
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    let track = files
        .info
        .as_ref()
        .and_then(|i| i.subtitle_tracks.iter().find(|t| t.index == index))
        .ok_or_else(|| ApiError::not_found("subtitle track"))?;
    if !track.text_based {
        return Err(ApiError::bad_request(
            "image-based subtitles cannot be converted to WebVTT",
        ));
    }
    let out = media::command("ffmpeg")
        .args(media::ffmpeg::subtitle_args(&files.path, index))
        .kill_on_drop(true)
        .output()
        .await?;
    if !out.status.success() {
        return Err(
            anyhow::anyhow!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).trim()).into(),
        );
    }
    let vtt = media::ffmpeg::shift_vtt(&String::from_utf8_lossy(&out.stdout), q.start.max(0.0));
    Ok(([(header::CONTENT_TYPE, "text/vtt; charset=utf-8")], vtt).into_response())
}
