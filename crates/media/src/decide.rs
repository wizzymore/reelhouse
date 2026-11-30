//! Decide how a given client should play a given file: direct play, remux,
//! audio-only transcode or full transcode. Pure logic, no I/O.

use api_types::{ClientCaps, MediaInfo, PlaybackMode};

use crate::hw::{Encoders, ToneMapper};

#[derive(Debug, Clone, PartialEq)]
pub enum StreamAction {
    Copy,
    Encode { codec: String, encoder: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// Audio-only file (music): no video stream to map or encode.
    pub audio_only: bool,
    pub mode: PlaybackMode,
    /// Output container (`mp4`/`webm`), or the source container for direct play.
    pub container: String,
    pub video: StreamAction,
    /// `None` when the file has no audio.
    pub audio: Option<StreamAction>,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_track: u32,
    /// Downscale to this height (keeps aspect ratio).
    pub scale_height: Option<u32>,
    /// What happens to an HDR source's picture when the video is encoded.
    pub hdr: Hdr,
    pub reason: String,
}

/// HDR handling for an encoded video stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hdr {
    /// Not HDR, or the video is copied: nothing to do.
    #[default]
    None,
    /// Stays HDR: encoded 10-bit with the source's colour tags (AV1).
    Keep,
    /// Converted to SDR (BT.709) by this tone mapper.
    ToneMap(ToneMapper),
}

/// The highest resolution the CPU tone mapper keeps up with in real time.
pub const CPU_TONEMAP_MAX_HEIGHT: u32 = 1080;

/// How an HDR source is handled when encoded to `codec` with `encoder`: kept
/// HDR when the output is AV1 and the encoder writes 10-bit, else tone-mapped
/// to SDR if this machine can. Used both when deciding and when a stream URL
/// is turned back into a plan, so both agree.
pub fn hdr_for(info: &MediaInfo, codec: &str, encoder: &str, enc: &Encoders) -> Hdr {
    if !info.video.as_ref().is_some_and(|v| v.hdr) {
        Hdr::None
    } else if codec == "av1" && enc.can_10bit(encoder) {
        Hdr::Keep
    } else if enc.tonemap == ToneMapper::None {
        Hdr::None
    } else {
        Hdr::ToneMap(enc.tonemap)
    }
}

/// Output height for an encode: the client's limit, and for CPU tone
/// mapping at most [`CPU_TONEMAP_MAX_HEIGHT`] so it stays real time.
fn encode_height(src: u32, client_max: Option<u32>, hdr: Hdr) -> Option<u32> {
    let mut h = client_max.filter(|m| src > *m);
    if hdr == Hdr::ToneMap(ToneMapper::Cpu) && h.unwrap_or(src) > CPU_TONEMAP_MAX_HEIGHT {
        h = Some(CPU_TONEMAP_MAX_HEIGHT);
    }
    h
}

impl Plan {
    pub fn mime(&self) -> String {
        if self.audio_only {
            return match self.container.as_str() {
                "mp3" => "audio/mpeg".into(),
                "mp4" => "audio/mp4".into(),
                "wav" => "audio/wav".into(),
                other => format!("audio/{other}"),
            };
        }
        match self.container.as_str() {
            "webm" => "video/webm".into(),
            "mp4" | "mov" => "video/mp4".into(),
            "mkv" => "video/x-matroska".into(),
            other => format!("video/{other}"),
        }
    }
}

const MP4_VIDEO: &[&str] = &["h264", "hevc", "av1"];
const MP4_AUDIO: &[&str] = &["aac", "mp3", "opus", "flac", "ac3", "eac3"];
const WEBM_VIDEO: &[&str] = &["vp8", "vp9", "av1"];
const WEBM_AUDIO: &[&str] = &["opus", "vorbis"];

/// Can `video` (and `audio`, if any) be carried in `container` for a browser?
fn fits(container: &str, video: &str, audio: Option<&str>) -> bool {
    let v = match container {
        "mp4" | "mov" => MP4_VIDEO,
        "webm" => WEBM_VIDEO,
        _ => return false,
    };
    v.contains(&video) && audio.is_none_or(|a| audio_list(container).contains(&a))
}

fn audio_list(container: &str) -> &'static [&'static str] {
    match container {
        "webm" => WEBM_AUDIO,
        _ => MP4_AUDIO,
    }
}

fn has(list: &[String], item: &str) -> bool {
    list.iter().any(|x| x.eq_ignore_ascii_case(item))
}

/// The audio track a browser picks by itself: the default one, else the first.
fn browser_default_track(info: &MediaInfo) -> u32 {
    info.audio_tracks
        .iter()
        .find(|a| a.default)
        .map_or(0, |a| a.index)
}

/// When the default audio track can't be played here, another one in the
/// same language that can (most channels first): discs often carry Dolby
/// TrueHD or DTS-HD alongside a Dolby Digital track. Playing that one beats
/// converting the default.
fn playable_alternative(info: &MediaInfo, caps: &ClientCaps) -> Option<u32> {
    let default = info
        .audio_tracks
        .get(browser_default_track(info) as usize)?;
    if has(&caps.audio_codecs, &default.codec) {
        return None;
    }
    let lang = default.language.as_deref();
    info.audio_tracks
        .iter()
        .filter(|a| a.index != default.index && has(&caps.audio_codecs, &a.codec))
        .filter(|a| lang.is_none() || a.language.as_deref() == lang)
        .max_by_key(|a| a.channels)
        .map(|a| a.index)
}

pub fn decide(
    info: &MediaInfo,
    caps: &ClientCaps,
    audio_track: Option<u32>,
    force_transcode: bool,
    enc: &Encoders,
) -> Plan {
    let chosen = audio_track.filter(|t| (*t as usize) < info.audio_tracks.len());
    // Nobody picked a track: prefer one this device plays as it is.
    let alternative = chosen
        .is_none()
        .then(|| playable_alternative(info, caps))
        .flatten();
    let audio_track = chosen
        .or(alternative)
        .unwrap_or_else(|| browser_default_track(info));
    if info.video.is_none() {
        return decide_audio(info, caps, audio_track, force_transcode);
    }
    let mut plan = decide_video(info, caps, audio_track, force_transcode, enc);
    if let Some(alt) = alternative
        && plan.audio == Some(StreamAction::Copy)
    {
        let default = &info.audio_tracks[browser_default_track(info) as usize];
        let used = &info.audio_tracks[alt as usize];
        plan.reason = format!(
            "{} audio not playable; using the {} {}ch track instead (no conversion)",
            default.codec, used.codec, used.channels
        );
    }
    plan
}

fn decide_video(
    info: &MediaInfo,
    caps: &ClientCaps,
    audio_track: u32,
    force_transcode: bool,
    enc: &Encoders,
) -> Plan {
    let src_audio = info.audio_tracks.get(audio_track as usize);
    let src_a = src_audio.map(|a| a.codec.as_str());
    let video = info.video.clone().unwrap_or_default();
    let src_v = video.codec.as_str();

    let too_tall = caps.max_height.is_some_and(|h| video.height > h);
    let deep = video.bit_depth.unwrap_or(8) > 8;
    let video_ok =
        has(&caps.video_codecs, src_v) && !(deep && !caps.ten_bit) && !too_tall && !force_transcode;
    let audio_ok = src_a.is_none_or(|a| has(&caps.audio_codecs, a));

    // 1. Direct play: container, codecs and the track the browser will pick all line up.
    if video_ok
        && audio_ok
        && has(&caps.containers, &info.container)
        && fits(&info.container, src_v, src_a)
        && audio_track == browser_default_track(info)
    {
        return Plan {
            audio_only: false,
            mode: PlaybackMode::Direct,
            container: info.container.clone(),
            video: StreamAction::Copy,
            audio: src_a.map(|_| StreamAction::Copy),
            video_codec: src_v.into(),
            audio_codec: src_a.unwrap_or_default().into(),
            audio_track,
            scale_height: None,
            hdr: Hdr::None,
            reason: format!(
                "{} with {src_v}/{} plays natively",
                info.container,
                src_a.unwrap_or("no audio")
            ),
        };
    }

    // Pick an audio action for a container.
    let audio_for = |container: &str| -> Option<Option<(StreamAction, String)>> {
        let Some(a) = src_a else { return Some(None) };
        if audio_ok && audio_list(container).contains(&a) {
            return Some(Some((StreamAction::Copy, a.to_string())));
        }
        let target = match container {
            "webm" => ["opus"].as_slice(),
            _ => ["aac", "opus"].as_slice(),
        }
        .iter()
        .find(|c| has(&caps.audio_codecs, c))?;
        let encoder = if *target == "aac" { "aac" } else { "libopus" };
        Some(Some((
            StreamAction::Encode {
                codec: target.to_string(),
                encoder: encoder.into(),
            },
            target.to_string(),
        )))
    };

    let containers: Vec<&str> = ["mp4", "webm"]
        .into_iter()
        .filter(|c| has(&caps.containers, c))
        .collect();

    // 2. Remux / audio transcode: video is fine, only the wrapper or audio isn't.
    if video_ok {
        for c in &containers {
            if !fits(c, src_v, None) {
                continue;
            }
            if let Some(audio) = audio_for(c) {
                let copy_audio = audio.as_ref().is_none_or(|(a, _)| *a == StreamAction::Copy);
                return Plan {
                    audio_only: false,
                    mode: if copy_audio {
                        PlaybackMode::Remux
                    } else {
                        PlaybackMode::AudioTranscode
                    },
                    container: c.to_string(),
                    video: StreamAction::Copy,
                    audio_codec: audio.as_ref().map(|(_, c)| c.clone()).unwrap_or_default(),
                    audio: audio.map(|(a, _)| a),
                    video_codec: src_v.into(),
                    audio_track,
                    scale_height: None,
                    hdr: Hdr::None,
                    reason: if copy_audio {
                        format!("{} container not playable; remuxing to {c}", info.container)
                    } else {
                        format!(
                            "{} audio not playable; converting audio",
                            src_a.unwrap_or("?")
                        )
                    },
                };
            }
        }
    }

    // 3. Full transcode. An HDR source stays HDR as 10-bit AV1 when the
    //    client plays AV1 and there is a hardware encoder for it (MP4 first:
    //    that one can also go out as HLS). Otherwise prefer H.264 (cheap,
    //    universal), then AV1 if there is hardware for it, then VP9, then
    //    software AV1.
    let mut targets: Vec<(&str, &str)> = Vec::new();
    if video.hdr && has(&caps.video_codecs, "av1") && enc.has_hw("av1") {
        let encoder = enc.video_encoder("av1").unwrap_or_default();
        if enc.can_10bit(encoder) {
            for container in ["mp4", "webm"] {
                if containers.contains(&container) {
                    targets.push(("av1", container));
                }
            }
        }
    }
    for (codec, container, hw_only) in [
        ("h264", "mp4", false),
        ("av1", "webm", true),
        ("av1", "mp4", true),
        ("vp9", "webm", false),
        ("av1", "webm", false),
    ] {
        if has(&caps.video_codecs, codec)
            && containers.contains(&container)
            && enc.video_encoder(codec).is_some()
            && (!hw_only || enc.has_hw(codec))
        {
            targets.push((codec, container));
        }
    }
    let why = if force_transcode {
        "transcode requested".to_string()
    } else if too_tall {
        format!("downscaling {}p for this client", video.height)
    } else if deep && !caps.ten_bit {
        "10-bit video not supported by this client".to_string()
    } else {
        format!("{src_v} video not supported by this client")
    };

    for (codec, container) in targets {
        if let Some(audio) = audio_for(container) {
            let encoder = enc.video_encoder(codec).unwrap_or_default().to_string();
            let hdr = hdr_for(info, codec, &encoder, enc);
            let hdr_note = match hdr {
                Hdr::None if video.hdr => "; HDR shown as SDR without tone mapping",
                Hdr::None => "",
                Hdr::Keep => "; keeping HDR (10-bit)",
                Hdr::ToneMap(ToneMapper::Gpu) => "; HDR tone-mapped to SDR on the GPU",
                Hdr::ToneMap(_) => "; HDR tone-mapped to SDR on the CPU",
            };
            return Plan {
                audio_only: false,
                mode: PlaybackMode::Transcode,
                container: container.into(),
                video: StreamAction::Encode {
                    codec: codec.into(),
                    encoder: encoder.clone(),
                },
                audio_codec: audio.as_ref().map(|(_, c)| c.clone()).unwrap_or_default(),
                audio: audio.map(|(a, _)| a),
                video_codec: codec.into(),
                audio_track,
                scale_height: encode_height(video.height, caps.max_height, hdr),
                hdr,
                reason: format!("{why}; encoding {codec} with {encoder}{hdr_note}"),
            };
        }
    }

    // 4. Nothing matched what the client reported (or ffmpeg lacks encoders).
    //    Fall back to the most widely playable output and let the client try.
    let fallback_hdr = hdr_for(
        info,
        "h264",
        enc.video_encoder("h264").unwrap_or("libx264"),
        enc,
    );
    Plan {
        audio_only: false,
        mode: PlaybackMode::Transcode,
        container: "mp4".into(),
        video: StreamAction::Encode {
            codec: "h264".into(),
            encoder: enc.video_encoder("h264").unwrap_or("libx264").into(),
        },
        audio: src_a.map(|_| StreamAction::Encode {
            codec: "aac".into(),
            encoder: "aac".into(),
        }),
        video_codec: "h264".into(),
        audio_codec: if src_a.is_some() {
            "aac".into()
        } else {
            String::new()
        },
        audio_track,
        scale_height: encode_height(video.height, caps.max_height, fallback_hdr),
        hdr: fallback_hdr,
        reason: format!("{why}; no matching output for this client, trying H.264/AAC"),
    }
}

/// Audio-only files: play the file as-is when the player handles its format,
/// else convert to AAC (MP4) or Opus (WebM).
fn decide_audio(info: &MediaInfo, caps: &ClientCaps, audio_track: u32, force: bool) -> Plan {
    let codec = info
        .audio_tracks
        .get(audio_track as usize)
        .map(|a| a.codec.clone())
        .unwrap_or_default();
    let base = Plan {
        audio_only: true,
        mode: PlaybackMode::Direct,
        container: info.container.clone(),
        video: StreamAction::Copy,
        audio: Some(StreamAction::Copy),
        video_codec: String::new(),
        audio_codec: codec.clone(),
        audio_track,
        scale_height: None,
        hdr: Hdr::None,
        reason: String::new(),
    };
    let container_ok = has(&caps.audio_containers, &info.container);
    // WAV holds PCM, which every player decodes.
    let codec_ok =
        has(&caps.audio_codecs, &codec) || (codec.starts_with("pcm_") && info.container == "wav");
    if !force && container_ok && codec_ok {
        return Plan {
            reason: format!("{} ({codec}) plays natively", info.container),
            ..base
        };
    }

    // Copy into fragmented MP4 when the codec fits, else encode.
    let mp4 = has(&caps.containers, "mp4") || has(&caps.audio_containers, "mp4");
    let webm = has(&caps.containers, "webm");
    let (container, action, target) = if mp4
        && !force
        && has(&caps.audio_codecs, &codec)
        && MP4_AUDIO.contains(&codec.as_str())
    {
        ("mp4", StreamAction::Copy, codec.clone())
    } else if mp4 && has(&caps.audio_codecs, "aac") {
        (
            "mp4",
            StreamAction::Encode {
                codec: "aac".into(),
                encoder: "aac".into(),
            },
            "aac".into(),
        )
    } else if webm && has(&caps.audio_codecs, "opus") {
        (
            "webm",
            StreamAction::Encode {
                codec: "opus".into(),
                encoder: "libopus".into(),
            },
            "opus".into(),
        )
    } else {
        (
            "mp4",
            StreamAction::Encode {
                codec: "aac".into(),
                encoder: "aac".into(),
            },
            "aac".into(),
        )
    };
    let copy = action == StreamAction::Copy;
    Plan {
        mode: if copy {
            PlaybackMode::Remux
        } else {
            PlaybackMode::AudioTranscode
        },
        container: container.into(),
        audio: Some(action),
        audio_codec: target.clone(),
        reason: if copy {
            format!(
                "{} container not playable; rewrapping {codec}",
                info.container
            )
        } else {
            format!("{codec} not playable here; converting to {target}")
        },
        ..base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api_types::{AudioTrack, VideoInfo};

    fn info(container: &str, v: &str, a: &str) -> MediaInfo {
        MediaInfo {
            container: container.into(),
            duration_secs: Some(100.0),
            video: Some(VideoInfo {
                codec: v.into(),
                width: 1920,
                height: 1080,
                bit_depth: Some(8),
                ..Default::default()
            }),
            audio_tracks: vec![AudioTrack {
                index: 0,
                codec: a.into(),
                channels: 6,
                language: None,
                title: None,
                default: true,
            }],
            ..Default::default()
        }
    }

    fn chrome() -> ClientCaps {
        ClientCaps {
            containers: vec!["mp4".into(), "webm".into()],
            video_codecs: vec!["h264".into(), "hevc".into(), "av1".into(), "vp9".into()],
            audio_codecs: vec!["aac".into(), "mp3".into(), "opus".into(), "flac".into()],
            ten_bit: true,
            max_height: None,
            hls: false,
            audio_containers: vec![
                "mp3".into(),
                "flac".into(),
                "ogg".into(),
                "wav".into(),
                "mp4".into(),
            ],
        }
    }

    /// Stock CEF: no H.264, HEVC or AAC.
    fn stock_cef() -> ClientCaps {
        ClientCaps {
            containers: vec!["mp4".into(), "webm".into()],
            video_codecs: vec!["av1".into(), "vp9".into(), "vp8".into()],
            audio_codecs: vec!["opus".into(), "vorbis".into(), "flac".into(), "mp3".into()],
            ten_bit: true,
            max_height: None,
            hls: false,
            audio_containers: vec![
                "mp3".into(),
                "flac".into(),
                "ogg".into(),
                "wav".into(),
                "mp4".into(),
            ],
        }
    }

    fn encoders() -> Encoders {
        Encoders {
            backend: "none".into(),
            working: ["libx264", "libvpx-vp9", "libsvtav1", "aac", "libopus"]
                .map(String::from)
                .into(),
            ..Default::default()
        }
    }

    /// A VAAPI machine (like an AMD GPU): hardware H.264 and AV1, the AV1
    /// encoder 10-bit capable unless `ten_bit` is false.
    fn vaapi(ten_bit: bool, tonemap: ToneMapper) -> Encoders {
        Encoders {
            backend: "vaapi".into(),
            working: [
                "h264_vaapi",
                "av1_vaapi",
                "libx264",
                "libsvtav1",
                "aac",
                "libopus",
            ]
            .map(String::from)
            .into(),
            ten_bit: if ten_bit {
                ["av1_vaapi".to_string()].into()
            } else {
                Default::default()
            },
            tonemap,
        }
    }

    /// 4K HDR10 HEVC with E-AC-3, like a streaming rip.
    fn hdr_4k() -> MediaInfo {
        let mut i = info("mkv", "hevc", "eac3");
        let v = i.video.as_mut().unwrap();
        (v.width, v.height, v.bit_depth, v.hdr) = (3840, 2160, Some(10), true);
        v.transfer = Some("smpte2084".into());
        i
    }

    /// Chrome on Linux without HEVC: plays AV1 (10-bit included).
    fn chrome_no_hevc() -> ClientCaps {
        let mut c = chrome();
        c.video_codecs.retain(|v| v != "hevc");
        c
    }

    #[test]
    fn hdr_stays_4k_hdr_as_10_bit_av1() {
        let p = decide(
            &hdr_4k(),
            &chrome_no_hevc(),
            None,
            false,
            &vaapi(true, ToneMapper::Gpu),
        );
        assert_eq!(p.mode, PlaybackMode::Transcode);
        assert_eq!(
            (p.video_codec.as_str(), p.container.as_str()),
            ("av1", "mp4")
        );
        assert_eq!((p.hdr, p.scale_height), (Hdr::Keep, None));
        assert!(p.reason.contains("keeping HDR"), "{}", p.reason);
    }

    #[test]
    fn hdr_is_tone_mapped_on_the_gpu_at_full_size_without_10_bit_av1() {
        let p = decide(
            &hdr_4k(),
            &chrome_no_hevc(),
            None,
            false,
            &vaapi(false, ToneMapper::Gpu),
        );
        assert_eq!(p.video_codec, "h264");
        assert_eq!(
            (p.hdr, p.scale_height),
            (Hdr::ToneMap(ToneMapper::Gpu), None)
        );
    }

    #[test]
    fn cpu_tone_mapping_caps_4k_at_1080p() {
        let p = decide(
            &hdr_4k(),
            &chrome_no_hevc(),
            None,
            false,
            &vaapi(false, ToneMapper::Cpu),
        );
        assert_eq!(
            (p.hdr, p.scale_height),
            (Hdr::ToneMap(ToneMapper::Cpu), Some(1080))
        );
    }

    #[test]
    fn without_a_tone_mapper_hdr_is_flagged_in_the_reason() {
        let p = decide(
            &hdr_4k(),
            &chrome_no_hevc(),
            None,
            false,
            &vaapi(false, ToneMapper::None),
        );
        assert_eq!(p.hdr, Hdr::None);
        assert!(p.reason.contains("without tone mapping"), "{}", p.reason);
    }

    #[test]
    fn hdr_that_plays_natively_is_left_alone() {
        // Chrome with HEVC: only the E-AC-3 audio needs converting.
        let p = decide(
            &hdr_4k(),
            &chrome(),
            None,
            false,
            &vaapi(true, ToneMapper::Gpu),
        );
        assert_eq!((p.mode, p.hdr), (PlaybackMode::AudioTranscode, Hdr::None));
        assert_eq!(p.video, StreamAction::Copy);
    }

    fn song(container: &str, codec: &str) -> MediaInfo {
        MediaInfo {
            video: None,
            ..info(container, "", codec)
        }
    }

    #[test]
    fn music_plays_directly_when_supported() {
        for (c, a) in [
            ("mp3", "mp3"),
            ("flac", "flac"),
            ("mp4", "aac"),
            ("wav", "pcm_s16le"),
        ] {
            let p = decide(&song(c, a), &chrome(), None, false, &encoders());
            assert_eq!(p.mode, PlaybackMode::Direct, "{c}/{a}");
            assert!(p.audio_only && p.mime().starts_with("audio/"), "{c}/{a}");
        }
    }

    #[test]
    fn music_is_converted_when_unsupported() {
        // ALAC in .m4a: not playable in Chrome; converted to AAC in MP4.
        let p = decide(&song("mp4", "alac"), &chrome(), None, false, &encoders());
        assert_eq!(p.mode, PlaybackMode::AudioTranscode);
        assert_eq!(
            (p.container.as_str(), p.audio_codec.as_str()),
            ("mp4", "aac")
        );
        // WMA → AAC.
        let p = decide(&song("wma", "wmav2"), &chrome(), None, false, &encoders());
        assert_eq!(
            (p.container.as_str(), p.audio_codec.as_str()),
            ("mp4", "aac")
        );
        // No AAC decoder (stock CEF): Opus in WebM.
        let p = decide(
            &song("wma", "wmav2"),
            &stock_cef(),
            None,
            false,
            &encoders(),
        );
        assert_eq!(
            (p.container.as_str(), p.audio_codec.as_str()),
            ("webm", "opus")
        );
        // FLAC in a container the player can't open, codec it can: rewrap.
        let p = decide(&song("mka", "flac"), &chrome(), None, false, &encoders());
        assert_eq!(p.mode, PlaybackMode::Remux);
        assert_eq!(p.audio, Some(StreamAction::Copy));
    }

    #[test]
    fn mp4_h264_aac_direct_plays_in_chrome() {
        let p = decide(
            &info("mp4", "h264", "aac"),
            &chrome(),
            None,
            false,
            &encoders(),
        );
        assert_eq!(p.mode, PlaybackMode::Direct);
    }

    #[test]
    fn mkv_h264_aac_is_remuxed() {
        let p = decide(
            &info("mkv", "h264", "aac"),
            &chrome(),
            None,
            false,
            &encoders(),
        );
        assert_eq!((p.mode, p.container.as_str()), (PlaybackMode::Remux, "mp4"));
    }

    #[test]
    fn dts_audio_is_converted_video_copied() {
        let p = decide(
            &info("mkv", "hevc", "dts"),
            &chrome(),
            None,
            false,
            &encoders(),
        );
        assert_eq!(p.mode, PlaybackMode::AudioTranscode);
        assert_eq!(p.video, StreamAction::Copy);
        assert_eq!(p.audio_codec, "aac");
    }

    #[test]
    fn stock_cef_gets_vp9_opus_webm_for_h264() {
        let p = decide(
            &info("mkv", "h264", "aac"),
            &stock_cef(),
            None,
            false,
            &encoders(),
        );
        assert_eq!(p.mode, PlaybackMode::Transcode);
        assert_eq!(
            (
                p.container.as_str(),
                p.video_codec.as_str(),
                p.audio_codec.as_str()
            ),
            ("webm", "vp9", "opus")
        );
    }

    #[test]
    fn stock_cef_direct_plays_av1_opus_webm() {
        let p = decide(
            &info("webm", "av1", "opus"),
            &stock_cef(),
            None,
            false,
            &encoders(),
        );
        assert_eq!(p.mode, PlaybackMode::Direct);
    }

    #[test]
    fn non_default_audio_track_forces_remux() {
        let mut i = info("mp4", "h264", "aac");
        i.audio_tracks.push(AudioTrack {
            index: 1,
            codec: "aac".into(),
            channels: 2,
            language: None,
            title: None,
            default: false,
        });
        let p = decide(&i, &chrome(), Some(1), false, &encoders());
        assert_eq!((p.mode, p.audio_track), (PlaybackMode::Remux, 1));
    }

    /// A disc rip: TrueHD 7.1 (default), AC3 5.1, a French AC3 commentary.
    fn disc_rip() -> MediaInfo {
        let mut i = info("mkv", "hevc", "truehd");
        i.audio_tracks[0].channels = 8;
        i.audio_tracks[0].language = Some("eng".into());
        for (index, lang, ch) in [(1, "eng", 6), (2, "fre", 6), (3, "eng", 2)] {
            i.audio_tracks.push(AudioTrack {
                index,
                codec: "ac3".into(),
                channels: ch,
                language: Some(lang.into()),
                title: None,
                default: false,
            });
        }
        i
    }

    #[test]
    fn unplayable_default_audio_uses_a_playable_track() {
        // Edge on Windows plays AC3: the English 5.1 AC3 track, copied.
        let mut edge = chrome();
        edge.audio_codecs.push("ac3".into());
        let p = decide(&disc_rip(), &edge, None, false, &encoders());
        assert_eq!(p.audio_track, 1, "same language, most channels");
        assert_eq!(p.audio, Some(StreamAction::Copy));
        assert_eq!(p.mode, PlaybackMode::Remux);
        assert!(p.reason.contains("using the ac3 6ch track"), "{}", p.reason);

        // Chrome plays neither: the default is converted, as before.
        let p = decide(&disc_rip(), &chrome(), None, false, &encoders());
        assert_eq!((p.audio_track, p.mode), (0, PlaybackMode::AudioTranscode));

        // A track picked by hand is kept, even if it needs converting.
        let p = decide(&disc_rip(), &edge, Some(0), false, &encoders());
        assert_eq!((p.audio_track, p.mode), (0, PlaybackMode::AudioTranscode));
    }

    #[test]
    fn max_height_forces_scaled_transcode() {
        let mut c = chrome();
        c.max_height = Some(720);
        let p = decide(&info("mp4", "h264", "aac"), &c, None, false, &encoders());
        assert_eq!(
            (p.mode, p.scale_height),
            (PlaybackMode::Transcode, Some(720))
        );
        assert_eq!(p.audio, Some(StreamAction::Copy));
    }
}
