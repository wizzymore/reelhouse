use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use api_types::{AudioTrack, MediaInfo, SubtitleTrack, VideoInfo};
use serde::Deserialize;

#[derive(Deserialize)]
struct Output {
    #[serde(default)]
    streams: Vec<Stream>,
    #[serde(default)]
    chapters: Vec<RawChapter>,
    format: Option<Format>,
}

#[derive(Deserialize)]
struct RawChapter {
    start_time: Option<String>,
    end_time: Option<String>,
    #[serde(default)]
    tags: Tags,
}

#[derive(Deserialize)]
struct Format {
    format_name: Option<String>,
    duration: Option<String>,
    bit_rate: Option<String>,
    #[serde(default)]
    tags: Tags,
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

/// Metadata tags. Key case varies by format (`ARTIST` in FLAC/Ogg, `artist`
/// in MP3/MP4), so look them up with [`Tags::get`].
#[derive(Deserialize, Default)]
#[serde(transparent)]
struct Tags(BTreeMap<String, String>);

impl Tags {
    fn get(&self, key: &str) -> Option<String> {
        self.0
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }
}

/// Music tags of an audio file, from the container or the audio stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track: Option<u32>,
    pub disc: Option<u32>,
    pub year: Option<i32>,
    /// The file has embedded cover art.
    pub has_cover: bool,
}

/// `"3/12"` → 3.
fn leading_number(s: &str) -> Option<u32> {
    let digits: String = s
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok().filter(|n| *n > 0)
}

fn audio_tags(out: &Output) -> AudioTags {
    let fmt = out.format.as_ref().map(|f| &f.tags);
    let stream = out
        .streams
        .iter()
        .find(|s| s.codec_type == "audio")
        .map(|s| &s.tags);
    let get = |keys: &[&str]| {
        keys.iter().find_map(|k| {
            fmt.and_then(|t| t.get(k))
                .or_else(|| stream.and_then(|t| t.get(k)))
        })
    };
    AudioTags {
        title: get(&["title"]),
        artist: get(&["artist", "author"]),
        album: get(&["album"]),
        album_artist: get(&["album_artist", "albumartist", "album artist"]),
        track: get(&["track", "tracknumber"]).and_then(|t| leading_number(&t)),
        disc: get(&["disc", "discnumber"]).and_then(|d| leading_number(&d)),
        year: get(&["date", "year", "originaldate"])
            .and_then(|d| d.get(..4).and_then(|y| y.parse().ok())),
        has_cover: out
            .streams
            .iter()
            .any(|s| s.codec_type == "video" && s.disposition.attached_pic == 1),
    }
}

/// Run ffprobe on `path`.
pub async fn probe(path: &Path) -> Result<MediaInfo> {
    Ok(probe_with_tags(path).await?.0)
}

/// ffprobe, plus the music tags (for music libraries).
pub async fn probe_with_tags(path: &Path) -> Result<(MediaInfo, AudioTags)> {
    let out = crate::command("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-show_chapters",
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
    let parsed: Output = serde_json::from_slice(&out.stdout).context("parsing ffprobe output")?;
    Ok((parse_output(&parsed, ext), audio_tags(&parsed)))
}

/// Where a stream that copies the video and seeks to `start` really begins.
///
/// Copied video can only begin on a keyframe, and which one ffmpeg lands on
/// depends on the container's seek index (in MKV, often a keyframe several
/// seconds earlier, and not always the nearest one). So ask ffmpeg itself,
/// with the same seek the stream will use, for its first video packet.
/// Returns that packet's decode time: the time the stream's timeline begins at
/// (see `-avoid_negative_ts make_zero` in [`crate::ffmpeg::stream_args`]).
pub async fn copy_stream_start(path: &Path, start: f64) -> Result<f64> {
    if start <= 0.0 {
        return Ok(0.0);
    }
    let out = crate::command("ffmpeg")
        .args(["-v", "error", "-nostdin", "-ss"])
        .arg(format!("{start:.3}"))
        .args(["-copyts", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-frames:v",
            "1",
            "-f",
            "framecrc",
            "-",
        ])
        .kill_on_drop(true)
        .output()
        .await
        .context("running ffmpeg")?;
    parse_first_dts(&String::from_utf8_lossy(&out.stdout))
        .context("ffmpeg reported no video packet")
}

/// First packet's decode time from ffmpeg's `framecrc` output
/// (`#tb 0: 1/1000` header, then `0, dts, pts, duration, size, crc` lines).
fn parse_first_dts(framecrc: &str) -> Option<f64> {
    let tb = framecrc
        .lines()
        .find_map(|l| l.strip_prefix("#tb 0:"))
        .and_then(|r| {
            let (n, d) = r.trim().split_once('/')?;
            Some(n.trim().parse::<f64>().ok()? / d.trim().parse::<f64>().ok()?)
        })?;
    let line = framecrc
        .lines()
        .find(|l| !l.starts_with('#') && !l.trim().is_empty())?;
    let dts: f64 = line.split(',').nth(1)?.trim().parse().ok()?;
    Some(dts * tb)
}

pub fn parse(json: &[u8], extension: &str) -> Result<MediaInfo> {
    let out: Output = serde_json::from_slice(json).context("parsing ffprobe output")?;
    Ok(parse_output(&out, extension))
}

fn parse_output(out: &Output, extension: &str) -> MediaInfo {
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
        chapters: out
            .chapters
            .iter()
            .filter_map(|c| {
                Some(api_types::Chapter {
                    start_secs: c.start_time.as_deref()?.parse().ok()?,
                    end_secs: c.end_time.as_deref()?.parse().ok()?,
                    title: c.tags.get("title"),
                })
            })
            .collect(),
        ..Default::default()
    };

    for s in &out.streams {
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
                    profile: s.profile.clone(),
                    width: s.width.unwrap_or(0),
                    height: s.height.unwrap_or(0),
                    pix_fmt: s.pix_fmt.clone(),
                    bit_depth,
                    hdr,
                    frame_rate: s.avg_frame_rate.as_deref().and_then(parse_rate),
                    transfer: s.color_transfer.clone(),
                });
            }
            "audio" => info.audio_tracks.push(AudioTrack {
                index: info.audio_tracks.len() as u32,
                codec,
                channels: s.channels.unwrap_or(2),
                language: s.tags.get("language"),
                title: s.tags.get("title"),
                default: s.disposition.default == 1,
            }),
            "subtitle" => info.subtitle_tracks.push(SubtitleTrack {
                index: info.subtitle_tracks.len() as u32,
                text_based: is_text_subtitle(&codec),
                codec,
                language: s.tags.get("language"),
                title: s.tags.get("title"),
                default: s.disposition.default == 1,
                forced: s.disposition.forced == 1,
            }),
            _ => {}
        }
    }
    info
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
        "asf" => {
            if ext == "wma" {
                "wma"
            } else {
                "wmv"
            }
        }
        "flv" => "flv",
        "ogg" => "ogg",
        "aiff" => "aiff",
        "wav" => "wav",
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
    fn framecrc_first_dts() {
        let out = "#tb 0: 1/1000\n#media_type 0: video\n#codec_id 0: h264\n#dimensions 0: 1920x804\n\
                   #sar 0: 1/1\n#stream#, dts,    pts, duration,     size, hash\n\
                   0,     597625,     597708,       42,    81920, 0x1234abcd, F=0x1\n";
        assert_eq!(parse_first_dts(out), Some(597.625));
        assert_eq!(parse_first_dts("#tb 0: 1/1000\n"), None);
    }

    #[test]
    fn containers() {
        assert_eq!(normalize_container("matroska,webm", "webm"), "webm");
        assert_eq!(normalize_container("mov,mp4,m4a,3gp,3g2,mj2", "m4v"), "mp4");
        assert_eq!(normalize_container("mpegts", "m2ts"), "ts");
    }
}
