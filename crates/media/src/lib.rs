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
/// instead of `Command::new` for helpers. Its stdin is empty, so a helper
/// sharing a terminal never reads what is typed there.
///
/// On Windows helpers are console programs. They share the server's console:
/// the hidden one the background server is started with, or the terminal of
/// `reelhouse-server run`. Only a process with no console at all sets
/// `CREATE_NO_WINDOW`, since Windows would otherwise open a terminal window
/// for every helper. The flag isn't set otherwise because it gives each
/// helper a hidden console of its own, i.e. one more conhost.exe per ffmpeg.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    if !has_console() {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Whether this process is attached to a console (shown or not).
#[cfg(windows)]
fn has_console() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        /// 0 when the process has no console.
        fn GetConsoleCP() -> u32;
    }
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // SAFETY: no arguments; only reads the process's console state.
    *HAS.get_or_init(|| unsafe { GetConsoleCP() } != 0)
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
