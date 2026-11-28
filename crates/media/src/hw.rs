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
}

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
        tracing::info!(%backend, ?working, "video encoders");
        Self { backend, working }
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
