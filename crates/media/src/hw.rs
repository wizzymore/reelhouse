//! Detect which video encoders actually work on this machine.

use std::collections::BTreeSet;

use api_types::HwAccelInfo;

/// VAAPI render node used on Linux.
pub const VAAPI_DEVICE: &str = "/dev/dri/renderD128";

#[derive(Debug, Clone, Default)]
pub struct Encoders {
    /// `videotoolbox`, `nvenc`, `qsv`, `vaapi` or `none`.
    pub backend: String,
    /// Encoders that passed a test encode (hardware) or are listed (software).
    pub working: BTreeSet<String>,
    /// Hardware encoders that also passed a 10-bit test encode, so they can
    /// keep HDR (software encoders handle 10-bit by themselves).
    pub ten_bit: BTreeSet<String>,
    /// How HDR video is turned into SDR when it can't stay HDR.
    pub tonemap: ToneMapper,
}

/// HDR → SDR conversion available on this machine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToneMapper {
    /// No tone mapping: HDR is squeezed into 8-bit SDR and looks washed out.
    #[default]
    None,
    /// `zscale` + `tonemap` on the CPU: real time up to about 1080p.
    Cpu,
    /// `libplacebo` on the GPU (Vulkan): real time at 4K.
    Gpu,
}

/// 10-bit capable hardware encoders worth testing (HDR is kept in AV1).
const TEN_BIT_CANDIDATES: &[&str] = &["av1_nvenc", "av1_qsv", "av1_vaapi"];

/// Hardware encoders in order of preference, per backend.
const HW_BACKENDS: &[(&str, &[&str])] = &[
    ("videotoolbox", &["h264_videotoolbox", "hevc_videotoolbox"]),
    ("nvenc", &["h264_nvenc", "hevc_nvenc", "av1_nvenc"]),
    ("qsv", &["h264_qsv", "hevc_qsv", "av1_qsv", "vp9_qsv"]),
    (
        "vaapi",
        &["h264_vaapi", "hevc_vaapi", "av1_vaapi", "vp9_vaapi"],
    ),
];

const SOFTWARE: &[&str] = &[
    "libx264",
    "libsvtav1",
    "libvpx-vp9",
    "libaom-av1",
    "aac",
    "libopus",
];

impl Encoders {
    /// Probe ffmpeg. `preferred` is `auto`, `none`, or a backend name.
    pub async fn detect(preferred: &str) -> Self {
        let listed = list_encoders().await;
        let mut working: BTreeSet<String> = SOFTWARE
            .iter()
            .filter(|e| listed.contains(**e))
            .map(|e| e.to_string())
            .collect();
        let mut backend = "none".to_string();

        if preferred != "none" {
            for (name, encs) in HW_BACKENDS {
                if preferred != "auto" && preferred != *name {
                    continue;
                }
                let mut ok = Vec::new();
                for enc in encs.iter().filter(|e| listed.contains(**e)) {
                    if test_encode(enc).await {
                        ok.push(enc.to_string());
                    }
                }
                if !ok.is_empty() {
                    backend = name.to_string();
                    working.extend(ok);
                    break;
                }
            }
        }
        let mut ten_bit = BTreeSet::new();
        for enc in TEN_BIT_CANDIDATES.iter().filter(|e| working.contains(**e)) {
            if test_encode_10bit(enc).await {
                ten_bit.insert(enc.to_string());
            }
        }
        let tonemap = detect_tonemap().await;
        tracing::info!(%backend, ?working, ?ten_bit, ?tonemap, "video encoders");
        Self {
            backend,
            working,
            ten_bit,
            tonemap,
        }
    }

    /// Whether `encoder` can write 10-bit video (and so keep HDR).
    pub fn can_10bit(&self, encoder: &str) -> bool {
        if is_hw_encoder(encoder) {
            self.ten_bit.contains(encoder)
        } else {
            matches!(encoder, "libsvtav1" | "libaom-av1" | "libvpx-vp9")
        }
    }

    /// Best encoder for a target codec (`h264`, `av1`, `vp9`), hardware first.
    pub fn video_encoder(&self, codec: &str) -> Option<&str> {
        let prefs: &[&str] = match codec {
            "h264" => &[
                "h264_videotoolbox",
                "h264_nvenc",
                "h264_qsv",
                "h264_vaapi",
                "libx264",
            ],
            "av1" => &[
                "av1_nvenc",
                "av1_qsv",
                "av1_vaapi",
                "libsvtav1",
                "libaom-av1",
            ],
            "vp9" => &["vp9_qsv", "vp9_vaapi", "libvpx-vp9"],
            _ => &[],
        };
        prefs.iter().copied().find(|e| self.working.contains(*e))
    }

    pub fn has_hw(&self, codec: &str) -> bool {
        self.video_encoder(codec).is_some_and(is_hw_encoder)
    }

    pub fn info(&self) -> HwAccelInfo {
        HwAccelInfo {
            selected: self.backend.clone(),
            working_encoders: self.working.iter().cloned().collect(),
        }
    }
}

pub fn is_hw_encoder(enc: &str) -> bool {
    ["videotoolbox", "nvenc", "qsv", "vaapi"]
        .iter()
        .any(|b| enc.ends_with(b))
}

/// What this machine's ffmpeg can do for HDR thumbnails.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThumbnailSupport {
    /// HDR → SDR conversion (`zscale` and `tonemap` filters).
    pub tonemap: bool,
    /// AV1 encoder for HDR AVIF thumbnails, if there is one and the `avif`
    /// muxer.
    pub avif_encoder: Option<&'static str>,
}

impl ThumbnailSupport {
    /// Short form, stored to notice when ffmpeg gains a capability.
    pub fn key(&self) -> String {
        format!(
            "tonemap={};avif={}",
            self.tonemap,
            self.avif_encoder.unwrap_or("none")
        )
    }
}

/// Detected on first use, then remembered for the life of the process.
pub async fn thumbnail_support() -> &'static ThumbnailSupport {
    static SUPPORT: tokio::sync::OnceCell<ThumbnailSupport> = tokio::sync::OnceCell::const_new();
    SUPPORT
        .get_or_init(|| async {
            let (filters, muxers, encoders) = tokio::join!(
                list_names("-filters"),
                list_names("-muxers"),
                list_encoders()
            );
            let support = ThumbnailSupport {
                tonemap: filters.contains("zscale") && filters.contains("tonemap"),
                avif_encoder: ["libaom-av1", "libsvtav1"]
                    .into_iter()
                    .find(|e| encoders.contains(*e))
                    .filter(|_| muxers.contains("avif")),
            };
            tracing::info!(?support, "HDR thumbnails");
            support
        })
        .await
}

/// Second column of `ffmpeg -filters` / `-muxers`: the names (plus some
/// legend words, which don't matter for lookups).
async fn list_names(what: &str) -> BTreeSet<String> {
    let Ok(out) = crate::command("ffmpeg")
        .args(["-hide_banner", what])
        .output()
        .await
    else {
        return BTreeSet::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
        .collect()
}

async fn list_encoders() -> BTreeSet<String> {
    let Ok(out) = crate::command("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .await
    else {
        tracing::warn!("ffmpeg not found on PATH; probing and transcoding will not work");
        return BTreeSet::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let flags = parts.next()?;
            let name = parts.next()?;
            // Encoder lines look like " V....D libx264  ..."; legend lines are " V..... = Video".
            (flags.len() == 6 && name != "=").then(|| name.to_string())
        })
        .collect()
}

async fn test_encode(encoder: &str) -> bool {
    let mut cmd = crate::command("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if encoder.ends_with("vaapi") {
        cmd.args(["-vaapi_device", VAAPI_DEVICE]);
    }
    cmd.args(["-f", "lavfi", "-i", "color=black:s=256x256:d=0.2"]);
    if encoder.ends_with("vaapi") {
        cmd.args(["-vf", "format=nv12,hwupload"]);
    } else {
        cmd.args(["-pix_fmt", "nv12"]);
    }
    cmd.args(["-frames:v", "2", "-c:v", encoder, "-f", "null", "-"]);
    cmd.kill_on_drop(true);
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output()).await,
        Ok(Ok(out)) if out.status.success()
    )
}

/// 10-bit (P010) test encode: proves the encoder can keep HDR.
async fn test_encode_10bit(encoder: &str) -> bool {
    let mut cmd = crate::command("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]);
    if encoder.ends_with("vaapi") {
        cmd.args(["-vaapi_device", VAAPI_DEVICE]);
    }
    cmd.args(["-f", "lavfi", "-i", "color=black:s=256x256:d=0.2"]);
    if encoder.ends_with("vaapi") {
        cmd.args(["-vf", "format=p010,hwupload"]);
    } else {
        cmd.args(["-pix_fmt", "p010le"]);
    }
    cmd.args(["-frames:v", "2", "-c:v", encoder, "-f", "null", "-"]);
    cmd.kill_on_drop(true);
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output()).await,
        Ok(Ok(out)) if out.status.success()
    )
}

/// The best working tone mapper: `libplacebo` if a test frame goes through
/// it (the filter can be listed while Vulkan doesn't work), else `zscale`.
async fn detect_tonemap() -> ToneMapper {
    let filters = list_names("-filters").await;
    if filters.contains("libplacebo") {
        let mut cmd = crate::command("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("color=black:s=256x256:d=0.2,format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc")
            .args(["-vf", &crate::ffmpeg::libplacebo_tonemap(None, "yuv420p")])
            .args(["-frames:v", "2", "-f", "null", "-"])
            .kill_on_drop(true);
        if matches!(
            tokio::time::timeout(std::time::Duration::from_secs(15), cmd.output()).await,
            Ok(Ok(out)) if out.status.success()
        ) {
            return ToneMapper::Gpu;
        }
    }
    if filters.contains("zscale") && filters.contains("tonemap") {
        ToneMapper::Cpu
    } else {
        ToneMapper::None
    }
}

pub async fn ffmpeg_version() -> Option<String> {
    let out = crate::command("ffmpeg")
        .arg("-version")
        .output()
        .await
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What this machine's ffmpeg and GPU can do. Needs ffmpeg, so it only
    /// runs on request: `cargo test -p media -- --ignored --nocapture detect`.
    #[tokio::test]
    #[ignore]
    async fn detect_on_this_machine() {
        let enc = Encoders::detect("auto").await;
        println!("backend {} · working {:?}", enc.backend, enc.working);
        println!("10-bit {:?} · tone mapping {:?}", enc.ten_bit, enc.tonemap);
    }
}

#[cfg(test)]
mod hdr_commands {
    use std::path::Path;

    use super::*;
    use crate::decide::{Hdr, hdr_for};
    use crate::ffmpeg::{StreamOutput, stream_args};

    /// Prints the live-stream ffmpeg command for each way an HDR file can
    /// be encoded here, to run by hand: `REELHOUSE_HDR_FILE=x.mkv cargo test
    /// -p media -- --ignored --nocapture hdr_commands`.
    #[tokio::test]
    #[ignore]
    async fn print() {
        let file = std::env::var("REELHOUSE_HDR_FILE").expect("REELHOUSE_HDR_FILE");
        let info = crate::probe(Path::new(&file)).await.expect("probe");
        let enc = Encoders::detect("auto").await;
        for (codec, scale) in [("av1", None), ("h264", None), ("h264", Some(1080))] {
            let encoder = enc.video_encoder(codec).unwrap().to_string();
            let hdr = hdr_for(&info, codec, &encoder, &enc);
            let plan = crate::Plan {
                audio_only: false,
                mode: api_types::PlaybackMode::Transcode,
                container: "mp4".into(),
                video: crate::StreamAction::Encode {
                    codec: codec.into(),
                    encoder,
                },
                audio: None,
                video_codec: codec.into(),
                audio_codec: String::new(),
                audio_track: 0,
                scale_height: scale,
                hdr,
                reason: String::new(),
            };
            let a = stream_args(
                Path::new(&file),
                0.0,
                None,
                &plan,
                &info,
                StreamOutput::Pipe,
            );
            assert_ne!(
                hdr,
                Hdr::None,
                "{file} isn't HDR, or nothing here handles HDR"
            );
            println!("CMD {codec} {scale:?} {hdr:?}\t{}", a.join("\t"));
        }
    }
}
