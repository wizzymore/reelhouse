//! ffmpeg command lines. Kept as plain argument vectors so they are easy to
//! unit test and to log.

use std::path::Path;

use api_types::{MediaInfo, OptimizeProfile};

use crate::decide::{Hdr, Plan, StreamAction};
use crate::hw::{Encoders, ToneMapper, VAAPI_DEVICE, is_hw_encoder};

fn s(v: &str) -> String {
    v.to_string()
}

fn path_arg(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Bitrate budget for hardware encoders that don't do constant quality well.
/// This is LAN streaming, so be generous.
fn target_bitrate(height: u32) -> &'static str {
    match height {
        0..=576 => "6M",
        577..=720 => "10M",
        721..=1080 => "20M",
        1081..=1440 => "30M",
        _ => "45M",
    }
}

/// Arguments that must go *before* `-i` for a given encoder.
fn pre_input_args(video: &StreamAction) -> Vec<String> {
    match video {
        StreamAction::Encode { encoder, .. } if encoder.ends_with("vaapi") => {
            vec![s("-vaapi_device"), s(VAAPI_DEVICE)]
        }
        _ => vec![],
    }
}

/// HDR (PQ or HLG) → SDR BT.709 on the GPU with libplacebo (Vulkan): the
/// BT.2390 curve, as mpv uses. libplacebo opens its own Vulkan device and
/// hands back frames in `format`, so any encoder can take them. `scale`:
/// output `(width, height)`.
pub fn libplacebo_tonemap(scale: Option<(u32, u32)>, format: &str) -> String {
    let size = scale.map_or(String::new(), |(w, h)| format!("w={w}:h={h}:"));
    format!(
        "libplacebo={size}tonemapping=bt.2390:colorspace=bt709:color_primaries=bt709:\
         color_trc=bt709:range=tv:format={format}"
    )
}

/// HDR → SDR BT.709 on the CPU (zscale), for video: like
/// [`TONEMAP_TO_SDR`] but limited range, as video players expect.
const TONEMAP_VIDEO_CPU: &str = "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
     tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p";

/// The video stream's shape for [`video_encode_args`].
struct VideoOut<'a> {
    /// Source width and height.
    src: (u32, u32),
    /// Downscale to this height.
    scale: Option<u32>,
    ten_bit_src: bool,
    hdr: Hdr,
    /// The source's transfer (`smpte2084`, `arib-std-b67`), for [`Hdr::Keep`].
    transfer: Option<&'a str>,
}

impl VideoOut<'_> {
    fn of(info: &MediaInfo, scale: Option<u32>, hdr: Hdr) -> VideoOut<'_> {
        let v = info.video.as_ref();
        VideoOut {
            src: v.map_or((0, 0), |v| (v.width, v.height)),
            scale,
            ten_bit_src: v.is_some_and(|v| v.bit_depth.unwrap_or(8) > 8),
            hdr,
            transfer: v.and_then(|v| v.transfer.as_deref()),
        }
    }

    fn height(&self) -> u32 {
        self.scale.unwrap_or(self.src.1)
    }

    /// Output size when scaling, with an even width that keeps the aspect.
    fn scaled(&self) -> Option<(u32, u32)> {
        let h = self.scale?;
        let (w0, h0) = self.src;
        let w = (w0 * h).checked_div(h0).unwrap_or(h * 16 / 9);
        Some(((w + 1) & !1, h))
    }
}

fn video_encode_args(encoder: &str, out: &VideoOut) -> Vec<String> {
    let mut a = Vec::new();
    let hw = is_hw_encoder(encoder);
    let vaapi = encoder.ends_with("vaapi");

    // Filters: downscale and HDR handling, then a pixel format the encoder
    // accepts (uploaded to the GPU for VAAPI).
    let mut vf = Vec::new();
    let sdr_format = if hw { "nv12" } else { "yuv420p" };
    match out.hdr {
        Hdr::ToneMap(ToneMapper::Gpu) => {
            // libplacebo scales too, on the GPU, and returns the final format.
            vf.push(libplacebo_tonemap(out.scaled(), sdr_format));
        }
        Hdr::ToneMap(_) => {
            if let Some(h) = out.scale {
                vf.push(format!("scale=-2:{h}"));
            }
            vf.push(s(TONEMAP_VIDEO_CPU));
            if hw {
                vf.push(s("format=nv12"));
            }
        }
        Hdr::Keep => {
            if let Some(h) = out.scale {
                vf.push(format!("scale=-2:{h}"));
            }
            vf.push(s(if vaapi {
                "format=p010"
            } else if hw {
                "format=p010le"
            } else {
                "format=yuv420p10le"
            }));
        }
        Hdr::None => {
            if let Some(h) = out.scale {
                vf.push(format!("scale=-2:{h}"));
            }
            if vaapi || hw || out.ten_bit_src || encoder == "libx264" {
                vf.push(format!("format={sdr_format}"));
            }
        }
    }
    if vaapi {
        vf.push(s("hwupload"));
    }
    if !vf.is_empty() {
        a.extend([s("-vf"), vf.join(",")]);
    }

    a.extend([s("-c:v"), s(encoder)]);
    let br = target_bitrate(out.height());
    match encoder {
        "libx264" => a.extend(["-preset", "veryfast", "-crf", "18", "-tune", "film"].map(s)),
        "libvpx-vp9" => a.extend(
            [
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-row-mt",
                "1",
                "-crf",
                "24",
                "-b:v",
                "0",
            ]
            .map(s),
        ),
        "libsvtav1" => a.extend(["-preset", "10", "-crf", "28"].map(s)),
        "libaom-av1" => {
            a.extend(["-cpu-used", "8", "-row-mt", "1", "-crf", "30", "-b:v", "0"].map(s))
        }
        e if e.ends_with("nvenc") => a.extend([
            s("-preset"),
            s("p4"),
            s("-rc"),
            s("vbr"),
            s("-cq"),
            s("21"),
            s("-b:v"),
            s(br),
        ]),
        e if e.ends_with("videotoolbox") => a.extend([s("-b:v"), s(br), s("-allow_sw"), s("1")]),
        e if e.ends_with("qsv") => a.extend([s("-global_quality"), s("21"), s("-b:v"), s(br)]),
        e if e.ends_with("vaapi") => a.extend([s("-b:v"), s(br)]),
        _ => {}
    }
    // Colour tags: hardware encoders don't always carry them over, and a
    // player shown HDR without them (or SDR with HDR ones) gets the colours
    // wrong.
    match out.hdr {
        Hdr::Keep => {
            let trc = out
                .transfer
                .filter(|t| *t == "arib-std-b67")
                .unwrap_or("smpte2084");
            a.extend([
                s("-color_primaries"),
                s("bt2020"),
                s("-color_trc"),
                s(trc),
                s("-colorspace"),
                s("bt2020nc"),
            ]);
        }
        Hdr::ToneMap(_) => a.extend(
            [
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-colorspace",
                "bt709",
            ]
            .map(s),
        ),
        Hdr::None => {}
    }
    // Regular keyframes keep fragments small so playback starts quickly.
    a.extend(["-g", "48", "-keyint_min", "48"].map(s));
    if encoder.starts_with("h264") || encoder == "libx264" {
        a.extend(["-profile:v", "high"].map(s));
    }
    a
}

fn audio_encode_args(encoder: &str, channels: u32) -> Vec<String> {
    match encoder {
        // Browsers downmix anyway; Opus multichannel layouts are fussy, so stereo.
        "libopus" => ["-c:a", "libopus", "-b:a", "192k", "-ac", "2"]
            .map(s)
            .to_vec(),
        _ => vec![
            s("-c:a"),
            s("aac"),
            s("-b:a"),
            s(if channels > 2 { "384k" } else { "192k" }),
            s("-ac"),
            channels.clamp(1, 6).to_string(),
        ],
    }
}

/// Where a live remux/transcode goes.
pub enum StreamOutput<'a> {
    /// Progressive fragmented MP4 / WebM on stdout. Fine for Chromium and
    /// Firefox; Apple's player rejects it (it needs byte ranges).
    Pipe,
    /// HLS with fMP4 segments written to `dir` (`index.m3u8`, `init.mp4`,
    /// `segNNNNN.m4s`). What Safari / WKWebView play natively.
    Hls { dir: &'a Path },
}

/// HLS segment length in seconds.
pub const HLS_SEGMENT_SECS: u32 = 4;

/// Live remux/transcode. `start` seeks the input.
///
/// `keyframe` is where copied video really begins when seeking to `start`
/// ([`crate::probe::copy_stream_start`]: the keyframe's decode time). When
/// the video is copied, the input is seeked to that keyframe instead, and
/// `-copypriorss 0` drops the packets ffmpeg reads before it. The demuxer
/// lands on the index entry at or before the seek point, which in a Matroska
/// file can be seconds earlier; without dropping, those audio packets were
/// copied too, so the audio began before the keyframe while the player and
/// the subtitles took the keyframe as time 0. Now every track's time 0 is
/// exactly `keyframe`: the video starts on it, the audio within a frame.
pub fn stream_args(
    input: &Path,
    start: f64,
    keyframe: Option<f64>,
    plan: &Plan,
    info: &MediaInfo,
    output: StreamOutput,
) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"]
        .map(s)
        .to_vec();
    let hls = matches!(output, StreamOutput::Hls { .. });
    let copy_seek = !plan.audio_only && plan.video == StreamAction::Copy && start > 0.0;
    // Copied video can only begin on a keyframe: seek right to it.
    let seek = match keyframe {
        Some(k) if copy_seek => k,
        _ => start,
    };
    a.extend(pre_input_args(&plan.video));
    if hls {
        // Segments go to disk instead of a socket, so nothing slows ffmpeg
        // down: cap it at 2x realtime after a 30 s head start, so a stopped
        // or seeked-away session doesn't remux the whole film.
        a.extend(["-readrate", "2", "-readrate_initial_burst", "30"].map(s));
    }
    if seek > 0.0 {
        a.extend([s("-ss"), format!("{seek:.3}")]);
    }
    a.extend([s("-i"), path_arg(input)]);
    if !plan.audio_only {
        a.extend(["-map", "0:v:0"].map(s));
    }
    if plan.audio.is_some() {
        a.extend([s("-map"), format!("0:a:{}", plan.audio_track)]);
    }
    a.extend(["-sn", "-dn", "-map_chapters", "-1"].map(s));

    match &plan.video {
        // Music: no video (cover art isn't streamed).
        _ if plan.audio_only => a.push(s("-vn")),
        StreamAction::Copy => {
            a.extend(["-c:v", "copy"].map(s));
            if copy_seek {
                // Drop what the demuxer read before the seek point (see above).
                a.extend(["-copypriorss", "0"].map(s));
            }
            if plan.video_codec == "hevc" && plan.container == "mp4" {
                a.extend(["-tag:v", "hvc1"].map(s));
            }
        }
        StreamAction::Encode { encoder, .. } => {
            a.extend(video_encode_args(
                encoder,
                &VideoOut::of(info, plan.scale_height, plan.hdr),
            ));
        }
    }
    match &plan.audio {
        Some(StreamAction::Copy) => a.extend(["-c:a", "copy"].map(s)),
        Some(StreamAction::Encode { encoder, .. }) => {
            let ch = info
                .audio_tracks
                .get(plan.audio_track as usize)
                .map_or(2, |t| t.channels);
            a.extend(audio_encode_args(encoder, ch));
        }
        None => {}
    }

    match output {
        StreamOutput::Hls { dir } => {
            a.extend(["-f", "hls", "-hls_time"].map(s));
            a.push(HLS_SEGMENT_SECS.to_string());
            a.extend(
                [
                    "-hls_segment_type",
                    "fmp4",
                    "-hls_fmp4_init_filename",
                    "init.mp4",
                    // EVENT: segments are only ever appended, so the player can
                    // seek back within what has been produced so far.
                    "-hls_playlist_type",
                    "event",
                    // temp_file: a segment appears in the playlist only once complete.
                    "-hls_flags",
                    "independent_segments+temp_file",
                    "-hls_segment_filename",
                ]
                .map(s),
            );
            a.push(path_arg(&dir.join("seg%05d.m4s")));
            a.push(path_arg(&dir.join("index.m3u8")));
        }
        StreamOutput::Pipe if plan.container == "webm" => {
            a.extend(["-f", "webm", "-cluster_time_limit", "2000", "-live", "1"].map(s));
            a.push(s("pipe:1"));
        }
        StreamOutput::Pipe => {
            // Fragmented MP4 so the browser can start playing before the end. delay_moov:
            // write the header after the first packets, which AC-3/E-AC-3 need.
            a.extend(["-f", "mp4", "-movflags"].map(s));
            if plan.audio_only {
                // Every audio frame is a keyframe: cut fragments by time instead.
                a.extend(
                    [
                        "empty_moov+default_base_moof+delay_moov",
                        "-frag_duration",
                        "1000000",
                    ]
                    .map(s),
                );
            } else {
                a.push(s("frag_keyframe+empty_moov+default_base_moof+delay_moov"));
            }
            a.push(s("pipe:1"));
        }
    }
    a
}

/// HDR (PQ or HLG) → SDR BT.709, for stills: to linear light, BT.2020 →
/// BT.709 primaries, Mobius tone curve, back to BT.709 gamma. Without it an
/// HDR frame saved as JPEG looks grey and flat. Mobius keeps the picture's
/// contrast and colour; Hable came out too dark and Reinhard too flat on test
/// films. Needs `zscale` (zimg).
pub const TONEMAP_TO_SDR: &str = "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
     tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuvj420p";

/// Pick the frame and shrink it first: the rest of the chain works on 640 px.
const THUMBNAIL_FRAME: &str = "scale=640:-2,thumbnail=50";
/// With a large frame too (for the portrait thumbnail): picked at up to
/// 1600 px wide, then shrunk for the thumbnail.
const LARGE_FRAME: &str = "scale='min(1600,iw)':-2,thumbnail=50";
const THUMBNAIL_SIZE: &str = "scale=640:-2";

/// The frame, kept HDR, as an AVIF.
#[derive(Debug, Clone, Copy)]
pub struct HdrThumbnail<'a> {
    pub output: &'a Path,
    /// `libaom-av1` or `libsvtav1` (see [`crate::thumbnail_support`]).
    pub encoder: &'a str,
}

/// A representative frame near `at`, 640 px wide, as a JPEG at `output`.
/// `tonemap`: the video is HDR, so convert the JPEG to SDR. `hdr`: also save
/// the same frame as a 10-bit AVIF that stays HDR (its colour tags, PQ or HLG
/// and BT.2020, come from the video). `large`: also save the frame up to
/// 1600 px wide (SDR), to crop a portrait thumbnail from.
pub fn thumbnail_args(
    input: &Path,
    at: f64,
    output: &Path,
    tonemap: bool,
    hdr: Option<HdrThumbnail>,
    large: Option<&Path>,
) -> Vec<String> {
    let mut a = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
        .map(s)
        .to_vec();
    a.extend([s("-ss"), format!("{at:.2}"), s("-i"), path_arg(input)]);
    let sdr = if tonemap {
        format!(",{TONEMAP_TO_SDR}")
    } else {
        String::new()
    };
    if hdr.is_none() && large.is_none() {
        a.extend([
            s("-frames:v"),
            s("1"),
            s("-vf"),
            format!("{THUMBNAIL_FRAME}{sdr}"),
            s("-q:v"),
            s("4"),
            path_arg(output),
        ]);
        return a;
    }
    // One decode, several pictures of the same frame: the HDR branch splits
    // off before the conversion to SDR, the large one after it.
    let (pick, thumb) = if large.is_some() {
        (LARGE_FRAME, format!(",{THUMBNAIL_SIZE}"))
    } else {
        (THUMBNAIL_FRAME, String::new())
    };
    let mut graph = format!("[0:v:0]{pick}");
    let sdr_in = if hdr.is_some() {
        graph.push_str(&format!(
            ",split=2[s][h];[h]null{thumb},format=yuv420p10le[hdr];[s]"
        ));
        ""
    } else {
        ","
    };
    if large.is_some() {
        graph.push_str(&format!(
            "{sdr_in}null{sdr},split=2[t][large];[t]null{thumb}[sdr]"
        ));
    } else {
        graph.push_str(&format!("{sdr_in}null{sdr}[sdr]"));
    }
    a.extend([s("-filter_complex"), graph]);
    a.extend(["-map", "[sdr]", "-frames:v", "1", "-q:v", "4"].map(s));
    a.push(path_arg(output));
    if let Some(large) = large {
        a.extend(["-map", "[large]", "-frames:v", "1", "-q:v", "2"].map(s));
        a.push(path_arg(large));
    }
    if let Some(hdr) = hdr {
        a.extend(["-map", "[hdr]", "-frames:v", "1", "-c:v"].map(s));
        a.push(s(hdr.encoder));
        match hdr.encoder {
            "libaom-av1" => {
                a.extend(["-still-picture", "1", "-crf", "28", "-cpu-used", "6"].map(s))
            }
            _ => a.extend(["-crf", "30", "-preset", "8"].map(s)),
        }
        a.extend([s("-f"), s("avif"), path_arg(hdr.output)]);
    }
    a
}

/// Album art: the first picture of `input` (an audio file's embedded cover, or
/// an image file like `cover.jpg`) as a JPEG of at most 640 px wide.
pub fn cover_args(input: &Path, output: &Path) -> Vec<String> {
    let mut a = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
        .map(s)
        .to_vec();
    a.extend([s("-i"), path_arg(input)]);
    a.extend(
        [
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            "scale='min(640,iw)':-2",
            "-q:v",
            "3",
        ]
        .map(s),
    );
    a.push(path_arg(output));
    a
}

/// Convert subtitle stream `index` to WebVTT on stdout. Shift it with
/// [`shift_vtt`]: ffmpeg's input seeking does not move text subtitle
/// timestamps reliably.
pub fn subtitle_args(input: &Path, index: u32) -> Vec<String> {
    let mut a = ["-hide_banner", "-loglevel", "error", "-nostdin"]
        .map(s)
        .to_vec();
    a.extend([s("-i"), path_arg(input), s("-map"), format!("0:s:{index}")]);
    a.extend(["-f", "webvtt", "pipe:1"].map(s));
    a
}

fn parse_vtt_time(t: &str) -> Option<f64> {
    let t = t.trim().replace(',', ".");
    let parts: Vec<&str> = t.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<f64>().ok()?,
            m.parse::<f64>().ok()?,
            s.parse::<f64>().ok()?,
        ),
        [m, s] => (0.0, m.parse::<f64>().ok()?, s.parse::<f64>().ok()?),
        _ => return None,
    };
    Some(h * 3600.0 + m * 60.0 + sec)
}

fn fmt_vtt_time(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// Move every cue `start` seconds earlier, dropping cues that end before 0.
/// Used for live streams that begin at an offset (the player's clock starts at 0).
pub fn shift_vtt(vtt: &str, start: f64) -> String {
    if start <= 0.0 {
        return vtt.to_string();
    }
    let mut out = String::with_capacity(vtt.len());
    let mut blocks = vtt.split("\n\n");
    if let Some(header) = blocks.next() {
        out.push_str(header);
    }
    for block in blocks {
        let mut lines = block.lines();
        let mut kept = Vec::new();
        let mut drop = false;
        for line in lines.by_ref() {
            if let Some((a, rest)) = line.split_once("-->") {
                let (b, settings) = rest
                    .trim_start()
                    .split_once(' ')
                    .unwrap_or((rest.trim(), ""));
                match (parse_vtt_time(a), parse_vtt_time(b)) {
                    (Some(a), Some(b)) if b - start > 0.0 => {
                        let mut l = format!(
                            "{} --> {}",
                            fmt_vtt_time(a - start),
                            fmt_vtt_time(b - start)
                        );
                        if !settings.is_empty() {
                            l.push(' ');
                            l.push_str(settings);
                        }
                        kept.push(l);
                    }
                    _ => drop = true,
                }
            } else {
                kept.push(line.to_string());
            }
        }
        if !drop && !kept.is_empty() {
            out.push_str("\n\n");
            out.push_str(&kept.join("\n"));
        }
    }
    out.push('\n');
    out
}

/// Output file extension for an optimize profile.
pub fn optimize_extension(profile: OptimizeProfile) -> &'static str {
    match profile {
        OptimizeProfile::H264Aac => "mp4",
        OptimizeProfile::Av1Opus => "webm",
    }
}

/// Produce a browser friendly copy, re-encoding only what's needed.
/// Progress is written to stdout in ffmpeg's `-progress` key=value format.
pub fn optimize_args(
    input: &Path,
    output: &Path,
    profile: OptimizeProfile,
    info: &MediaInfo,
    enc: &Encoders,
) -> Vec<String> {
    let video = info.video.clone().unwrap_or_default();
    let eight_bit = video.bit_depth.unwrap_or(8) <= 8;
    let (vcodec, acodec, aenc) = match profile {
        OptimizeProfile::H264Aac => ("h264", "aac", "aac"),
        OptimizeProfile::Av1Opus => ("av1", "opus", "libopus"),
    };
    // H.264 must be 8-bit to play everywhere; AV1 10-bit is fine.
    let copy_video = video.codec == vcodec && (eight_bit || vcodec == "av1");
    let video_action = if copy_video {
        StreamAction::Copy
    } else {
        StreamAction::Encode {
            codec: vcodec.into(),
            encoder: enc
                .video_encoder(vcodec)
                .unwrap_or(if vcodec == "h264" {
                    "libx264"
                } else {
                    "libsvtav1"
                })
                .into(),
        }
    };

    let mut a = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
        .map(s)
        .to_vec();
    a.extend(pre_input_args(&video_action));
    a.extend([s("-i"), path_arg(input)]);
    a.extend(["-map", "0:v:0", "-map", "0:a?", "-sn", "-dn"].map(s));
    match &video_action {
        StreamAction::Copy => a.extend(["-c:v", "copy"].map(s)),
        StreamAction::Encode { codec, encoder } => {
            // An offline job has time: AV1 keeps HDR (10-bit), H.264 is
            // tone-mapped at full resolution, even on the CPU.
            let hdr = crate::decide::hdr_for(info, codec, encoder, enc);
            let mut v = video_encode_args(encoder, &VideoOut::of(info, None, hdr));
            // Offline job: trade speed for quality where the encoder allows it.
            if encoder == "libx264"
                && let Some(i) = v.iter().position(|x| x == "veryfast")
            {
                v[i] = s("slow");
            }
            if encoder == "libsvtav1"
                && let Some(i) = v.iter().position(|x| x == "10")
            {
                v[i] = s("6");
            }
            a.extend(v);
        }
    }
    // Per-track audio: copy if already the right codec, else convert.
    for t in &info.audio_tracks {
        let i = t.index;
        if t.codec == acodec {
            a.extend([format!("-c:a:{i}"), s("copy")]);
        } else {
            let mut args = audio_encode_args(aenc, t.channels);
            // Rewrite "-c:a" → "-c:a:i" etc. so each track is configured separately.
            for x in args.iter_mut() {
                if x.starts_with('-') {
                    *x = format!("{x}:{i}");
                }
            }
            a.extend(args);
        }
    }
    if profile == OptimizeProfile::H264Aac {
        a.extend(["-movflags", "+faststart"].map(s));
    }
    a.extend(["-progress", "pipe:1", "-nostats"].map(s));
    a.push(path_arg(output));
    a
}

/// Parse `out_time_us=` lines from ffmpeg's `-progress` output.
pub fn parse_progress_line(line: &str) -> Option<f64> {
    let v = line
        .strip_prefix("out_time_us=")
        .or_else(|| line.strip_prefix("out_time_ms="))?;
    v.trim().parse::<f64>().ok().map(|us| us / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use api_types::{AudioTrack, PlaybackMode, VideoInfo};

    #[test]
    fn thumbnails() {
        let (input, jpg, avif) = (Path::new("in.mkv"), Path::new("1.jpg"), Path::new("1.avif"));
        let arg = |a: &[String], flag: &str| {
            let i = a.iter().position(|x| x == flag).expect(flag);
            a[i + 1].clone()
        };

        // SDR video: frame, scaled, as before.
        let a = thumbnail_args(input, 12.0, jpg, false, None, None);
        assert_eq!(arg(&a, "-vf"), "scale=640:-2,thumbnail=50");
        assert_eq!(a.last().unwrap(), "1.jpg");

        // HDR video, no AV1 encoder: the JPEG is converted to SDR.
        let a = thumbnail_args(input, 12.0, jpg, true, None, None);
        assert_eq!(
            arg(&a, "-vf"),
            format!("scale=640:-2,thumbnail=50,{TONEMAP_TO_SDR}")
        );

        // HDR video with AVIF: one decode, SDR JPEG + 10-bit AVIF.
        let hdr = HdrThumbnail {
            output: avif,
            encoder: "libaom-av1",
        };
        let a = thumbnail_args(input, 12.0, jpg, true, Some(hdr), None);
        let graph = arg(&a, "-filter_complex");
        assert_eq!(
            graph,
            format!(
                "[0:v:0]scale=640:-2,thumbnail=50,split=2[s][h];[h]null,format=yuv420p10le[hdr];[s]null,{TONEMAP_TO_SDR}[sdr]"
            )
        );
        assert_eq!(arg(&a, "-c:v"), "libaom-av1");
        assert_eq!(arg(&a, "-f"), "avif");
        assert_eq!(a.last().unwrap(), "1.avif");
        let jpg_at = a.iter().position(|x| x == "1.jpg").unwrap();
        assert!(jpg_at < a.iter().position(|x| x == "[hdr]").unwrap());

        // With the large frame: picked at 1600 px; thumbnails shrunk after.
        let large = Path::new("1.frame.jpg");
        let a = thumbnail_args(input, 12.0, jpg, false, None, Some(large));
        assert_eq!(
            arg(&a, "-filter_complex"),
            "[0:v:0]scale='min(1600,iw)':-2,thumbnail=50,null,split=2[t][large];[t]null,scale=640:-2[sdr]"
        );
        assert_eq!(arg(&a, "[large]"), "-frames:v");
        assert!(a.iter().any(|x| x == "1.frame.jpg"));

        // All three: HDR split off before the SDR conversion.
        let a = thumbnail_args(input, 12.0, jpg, true, Some(hdr), Some(large));
        assert_eq!(
            arg(&a, "-filter_complex"),
            format!(
                "[0:v:0]scale='min(1600,iw)':-2,thumbnail=50,split=2[s][h];[h]null,scale=640:-2,format=yuv420p10le[hdr];\
                 [s]null,{TONEMAP_TO_SDR},split=2[t][large];[t]null,scale=640:-2[sdr]"
            )
        );
    }

    fn info() -> MediaInfo {
        MediaInfo {
            container: "mkv".into(),
            video: Some(VideoInfo {
                codec: "hevc".into(),
                height: 2160,
                bit_depth: Some(10),
                ..Default::default()
            }),
            audio_tracks: vec![
                AudioTrack {
                    index: 0,
                    codec: "truehd".into(),
                    channels: 8,
                    language: None,
                    title: None,
                    default: true,
                },
                AudioTrack {
                    index: 1,
                    codec: "aac".into(),
                    channels: 2,
                    language: None,
                    title: None,
                    default: false,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn remux_hevc_to_mp4_tags_hvc1() {
        let plan = Plan {
            audio_only: false,
            mode: PlaybackMode::AudioTranscode,
            container: "mp4".into(),
            video: StreamAction::Copy,
            audio: Some(StreamAction::Encode {
                codec: "aac".into(),
                encoder: "aac".into(),
            }),
            video_codec: "hevc".into(),
            audio_codec: "aac".into(),
            audio_track: 0,
            scale_height: None,
            hdr: Hdr::None,
            reason: String::new(),
        };
        let a = stream_args(
            Path::new("/m/x.mkv"),
            61.5,
            Some(59.625),
            &plan,
            &info(),
            StreamOutput::Pipe,
        )
        .join(" ");
        // One input, seeked to the keyframe the copied video starts on, and
        // nothing from before it, so that keyframe is time 0 for every track.
        assert!(a.contains("-ss 59.625 -i /m/x.mkv -map 0:v:0 -map 0:a:0"));
        assert!(!a.contains("-copyts"));
        assert!(a.contains("-c:v copy -copypriorss 0 -tag:v hvc1"));
        assert!(a.contains("-c:a aac -b:a 384k -ac 6"));
        assert!(a.ends_with("frag_keyframe+empty_moov+default_base_moof+delay_moov pipe:1"));
        assert!(!a.contains("-readrate"));

        let hls = stream_args(
            Path::new("/m/x.mkv"),
            0.0,
            None,
            &plan,
            &info(),
            StreamOutput::Hls {
                dir: Path::new("/tmp/s1"),
            },
        )
        .join(" ");
        assert!(
            hls.contains(
                "-readrate 2 -readrate_initial_burst 30 -i /m/x.mkv -map 0:v:0 -map 0:a:0"
            )
        );
        assert!(!hls.contains("-copyts"));
        assert!(hls.contains("-c:v copy -tag:v hvc1"));
        assert!(hls.contains("-hls_segment_type fmp4"));
        // Joined with the platform's separator (`\` on Windows).
        let (seg, index) = (
            Path::new("/tmp/s1").join("seg%05d.m4s"),
            Path::new("/tmp/s1").join("index.m3u8"),
        );
        assert!(hls.ends_with(&format!(
            "-hls_segment_filename {} {}",
            seg.display(),
            index.display()
        )));
    }

    fn hdr_info() -> MediaInfo {
        let mut i = info();
        let v = i.video.get_or_insert_with(Default::default);
        (v.codec, v.width, v.height, v.bit_depth, v.hdr) =
            ("hevc".into(), 3840, 2160, Some(10), true);
        v.transfer = Some("smpte2084".into());
        i
    }

    fn encode_plan(codec: &str, encoder: &str, scale: Option<u32>, hdr: Hdr) -> Plan {
        Plan {
            audio_only: false,
            mode: PlaybackMode::Transcode,
            container: "mp4".into(),
            video: StreamAction::Encode {
                codec: codec.into(),
                encoder: encoder.into(),
            },
            audio: None,
            video_codec: codec.into(),
            audio_codec: String::new(),
            audio_track: 0,
            scale_height: scale,
            hdr,
            reason: String::new(),
        }
    }

    fn live(plan: &Plan, info: &MediaInfo) -> String {
        stream_args(
            Path::new("/m/x.mkv"),
            0.0,
            None,
            plan,
            info,
            StreamOutput::Pipe,
        )
        .join(" ")
    }

    #[test]
    fn kept_hdr_is_10_bit_with_hdr10_tags() {
        let a = live(
            &encode_plan("av1", "av1_vaapi", None, Hdr::Keep),
            &hdr_info(),
        );
        assert!(a.contains("-vf format=p010,hwupload"), "{a}");
        assert!(
            a.contains("-color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc"),
            "{a}"
        );
    }

    #[test]
    fn kept_hlg_stays_hlg() {
        let mut i = hdr_info();
        i.video.as_mut().unwrap().transfer = Some("arib-std-b67".into());
        let a = live(&encode_plan("av1", "libsvtav1", None, Hdr::Keep), &i);
        assert!(
            a.contains("format=yuv420p10le") && a.contains("-color_trc arib-std-b67"),
            "{a}"
        );
    }

    #[test]
    fn gpu_tone_mapping_scales_in_libplacebo_and_tags_sdr() {
        let plan = encode_plan(
            "h264",
            "h264_vaapi",
            Some(1080),
            Hdr::ToneMap(ToneMapper::Gpu),
        );
        let a = live(&plan, &hdr_info());
        assert!(
            a.contains("-vf libplacebo=w=1920:h=1080:tonemapping=bt.2390:"),
            "{a}"
        );
        assert!(a.contains("format=nv12,hwupload "), "{a}");
        assert!(!a.contains("scale=-2"), "{a}");
        assert!(
            a.contains("-color_primaries bt709 -color_trc bt709 -colorspace bt709"),
            "{a}"
        );
    }

    #[test]
    fn cpu_tone_mapping_scales_first() {
        let plan = encode_plan("h264", "libx264", Some(1080), Hdr::ToneMap(ToneMapper::Cpu));
        let a = live(&plan, &hdr_info());
        assert!(a.contains("-vf scale=-2:1080,zscale=t=linear"), "{a}");
        assert!(a.contains("tonemap=mobius"), "{a}");
    }

    #[test]
    fn optimize_keeps_hdr_in_av1_and_tone_maps_h264() {
        let enc = Encoders {
            backend: "none".into(),
            working: ["libx264", "libsvtav1", "aac", "libopus"]
                .map(String::from)
                .into(),
            tonemap: ToneMapper::Gpu,
            ..Default::default()
        };
        let i = hdr_info();
        let av1 = optimize_args(
            Path::new("in.mkv"),
            Path::new("o.webm"),
            OptimizeProfile::Av1Opus,
            &i,
            &enc,
        )
        .join(" ");
        assert!(
            av1.contains("format=yuv420p10le") && av1.contains("-color_trc smpte2084"),
            "{av1}"
        );
        let h264 = optimize_args(
            Path::new("in.mkv"),
            Path::new("o.mp4"),
            OptimizeProfile::H264Aac,
            &i,
            &enc,
        )
        .join(" ");
        assert!(h264.contains("libplacebo=tonemapping=bt.2390"), "{h264}");
    }

    #[test]
    fn optimize_converts_audio_per_track() {
        let enc = Encoders {
            backend: "none".into(),
            working: ["libx264", "aac"].map(String::from).into(),
            ..Default::default()
        };
        let a = optimize_args(
            Path::new("in.mkv"),
            Path::new("out.mp4"),
            OptimizeProfile::H264Aac,
            &info(),
            &enc,
        )
        .join(" ");
        assert!(a.contains("-c:v libx264"));
        assert!(a.contains("-preset slow"));
        assert!(a.contains("-c:a:0 aac -b:a:0 384k -ac:0 6"));
        assert!(a.contains("-c:a:1 copy"));
        assert!(a.contains("+faststart"));
    }

    #[test]
    fn vtt_shift() {
        let vtt = "WEBVTT\n\n00:01.000 --> 00:04.000\nGone\n\n00:20.000 --> 00:24.000 line:90%\nKept\n\n01:00:00.500 --> 01:00:01.000\nLate\n";
        let out = shift_vtt(vtt, 10.0);
        assert_eq!(
            out,
            "WEBVTT\n\n00:00:10.000 --> 00:00:14.000 line:90%\nKept\n\n00:59:50.500 --> 00:59:51.000\nLate\n"
        );
        assert_eq!(shift_vtt(vtt, 0.0), vtt);
    }

    #[test]
    fn progress() {
        assert_eq!(parse_progress_line("out_time_us=1500000"), Some(1.5));
        assert_eq!(parse_progress_line("frame=10"), None);
    }
}
