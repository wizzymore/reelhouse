use std::path::Path;

use anyhow::{Context, Result, bail};
use api_types::{AudioTrack, MediaInfo, SubtitleTrack, VideoInfo};
use serde::Deserialize;
use tokio::process::Command;

#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    streams: Vec<Stream>,
    format: Option<Format>,
}

#[derive(Deserialize)]
struct Format {
    format_name: Option<String>,
    duration: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Stream {
    codec_type: String,
    codec_name: Option<String>,
    profile: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    bits_per_raw_sample: Option<String>,
    color_transfer: Option<String>,
    avg_frame_rate: Option<String>,
    channels: Option<u32>,
    disposition: Disposition,
    tags: Tags,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Disposition {
    default: u8,
    forced: u8,
    attached_pic: u8,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Tags {
    language: Option<String>,
    title: Option<String>,
}

/// Run ffprobe on `path`.
pub async fn probe(path: &Path) -> Result<MediaInfo> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .kill_on_drop(true)
        .output()
        .await
        .context("running ffprobe (is ffmpeg installed and on PATH?)")?;
    if !out.status.success() {
        bail!(
            "ffprobe failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    parse(&out.stdout, ext)
}

pub fn parse(json: &[u8], extension: &str) -> Result<MediaInfo> {
    let out: Output = serde_json::from_slice(json).context("parsing ffprobe output")?;
    let format = out.format.as_ref();
    let mut info = MediaInfo {
        container: normalize_container(
            format
                .and_then(|f| f.format_name.as_deref())
                .unwrap_or_default(),
            extension,
        ),
        duration_secs: format.and_then(|f| f.duration.as_deref()?.parse().ok()),
        bitrate: format.and_then(|f| f.bit_rate.as_deref()?.parse().ok()),
        ..Default::default()
    };

    for s in out.streams {
        let codec = s.codec_name.clone().unwrap_or_default();
        match s.codec_type.as_str() {
            // Cover art in MKV/MP4 shows up as a video stream; skip it.
            "video" if info.video.is_none() && s.disposition.attached_pic == 0 => {
                let bit_depth = s
                    .bits_per_raw_sample
                    .as_deref()
                    .and_then(|b| b.parse().ok())
                    .or_else(|| s.pix_fmt.as_deref().map(pix_fmt_depth));
                let hdr = matches!(
                    s.color_transfer.as_deref(),
                    Some("smpte2084" | "arib-std-b67")
                );
                info.video = Some(VideoInfo {
                    codec,
                    profile: s.profile,
                    width: s.width.unwrap_or(0),
                    height: s.height.unwrap_or(0),
                    pix_fmt: s.pix_fmt,
                    bit_depth,
                    hdr,
                    frame_rate: s.avg_frame_rate.as_deref().and_then(parse_rate),
                });
            }
            "audio" => info.audio_tracks.push(AudioTrack {
                index: info.audio_tracks.len() as u32,
                codec,
                channels: s.channels.unwrap_or(2),
                language: s.tags.language,
                title: s.tags.title,
                default: s.disposition.default == 1,
            }),
            "subtitle" => info.subtitle_tracks.push(SubtitleTrack {
                index: info.subtitle_tracks.len() as u32,
                text_based: is_text_subtitle(&codec),
                codec,
                language: s.tags.language,
                title: s.tags.title,
                default: s.disposition.default == 1,
                forced: s.disposition.forced == 1,
            }),
            _ => {}
        }
    }
    Ok(info)
}

fn normalize_container(format_name: &str, ext: &str) -> String {
    let ext = ext.to_ascii_lowercase();
    let c = match format_name {
        f if f.starts_with("mov,mp4") => {
            if ext == "mov" {
                "mov"
            } else {
                "mp4"
            }
        }
        // ffprobe reports "matroska,webm" for both; the extension tells them apart.
        f if f.starts_with("matroska") => {
            if ext == "webm" {
                "webm"
            } else {
                "mkv"
            }
        }
        "mpegts" => "ts",
        "avi" => "avi",
        "asf" => "wmv",
        "flv" => "flv",
        "ogg" => "ogg",
        f if f.starts_with("mpeg") => "mpeg",
        _ => {
            return if ext.is_empty() {
                format_name.to_string()
            } else {
                ext
            };
        }
    };
    c.to_string()
}

fn pix_fmt_depth(pix_fmt: &str) -> u32 {
    if pix_fmt.contains("10") {
        10
    } else if pix_fmt.contains("12") {
        12
    } else {
        8
    }
}

fn parse_rate(r: &str) -> Option<f64> {
    let (n, d) = r.split_once('/')?;
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (d > 0.0 && n > 0.0).then(|| n / d)
}

pub fn is_text_subtitle(codec: &str) -> bool {
    matches!(
        codec,
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text" | "ttml"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "streams": [
        {"codec_type":"video","codec_name":"hevc","profile":"Main 10","width":3840,"height":2160,
         "pix_fmt":"yuv420p10le","color_transfer":"smpte2084","avg_frame_rate":"24000/1001",
         "disposition":{"default":1}},
        {"codec_type":"audio","codec_name":"truehd","channels":8,"tags":{"language":"eng"},
         "disposition":{"default":1}},
        {"codec_type":"audio","codec_name":"ac3","channels":6,"tags":{"language":"fre"}},
        {"codec_type":"subtitle","codec_name":"subrip","tags":{"language":"eng"}},
        {"codec_type":"subtitle","codec_name":"hdmv_pgs_subtitle"},
        {"codec_type":"video","codec_name":"mjpeg","disposition":{"attached_pic":1}}
      ],
      "format": {"format_name":"matroska,webm","duration":"7200.5","bit_rate":"50000000"}
    }"#;

    #[test]
    fn parses_ffprobe_json() {
        let info = parse(SAMPLE.as_bytes(), "mkv").unwrap();
        assert_eq!(info.container, "mkv");
        assert_eq!(info.duration_secs, Some(7200.5));
        let v = info.video.unwrap();
        assert_eq!(
            (v.codec.as_str(), v.width, v.bit_depth, v.hdr),
            ("hevc", 3840, Some(10), true)
        );
        assert!((v.frame_rate.unwrap() - 23.976).abs() < 0.01);
        assert_eq!(info.audio_tracks.len(), 2);
        assert_eq!(info.audio_tracks[1].index, 1);
        assert!(info.subtitle_tracks[0].text_based);
        assert!(!info.subtitle_tracks[1].text_based);
    }

    #[test]
    fn containers() {
        assert_eq!(normalize_container("matroska,webm", "webm"), "webm");
        assert_eq!(normalize_container("mov,mp4,m4a,3gp,3g2,mj2", "m4v"), "mp4");
        assert_eq!(normalize_container("mpegts", "m2ts"), "ts");
    }
}
