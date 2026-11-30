//! Everything that touches ffmpeg: probing files, deciding how a client
//! should play a file, and building the ffmpeg command lines for streaming,
//! optimizing, thumbnails and subtitles.

pub mod decide;
pub mod ffmpeg;
pub mod hw;
pub mod probe;

pub use decide::{Hdr, Plan, StreamAction, decide};
pub use hw::{Encoders, ThumbnailSupport, ToneMapper, thumbnail_support};
pub use probe::{AudioTags, probe, probe_with_tags};

/// A command for a helper program (ffmpeg, ffprobe, tar, …). Always use this
/// instead of `Command::new` for helpers: on Windows it sets
/// `CREATE_NO_WINDOW`. The background server has no console, so without the
/// flag Windows opens a new terminal window for every console program it
/// starts.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// File extensions the scanner treats as video.
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "webm", "avi", "ts", "m2ts", "mts", "wmv", "flv", "mpg", "mpeg",
    "ogv", "3gp",
];

/// File extensions the scanner treats as audio (music libraries).
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "m4a", "m4b", "aac", "alac", "ogg", "oga", "opus", "wav", "aif", "aiff", "wma",
    "ape", "wv", "mka",
];

pub fn is_audio_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

pub fn is_video_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}
