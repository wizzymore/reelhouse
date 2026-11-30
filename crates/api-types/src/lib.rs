//! Types shared by the server, the Tauri client and (via ts-rs) the web UI.
//!
//! Regenerate the TypeScript bindings with `cargo test -p api-types`; they are
//! written to `web/src/api/gen/` (see `.cargo/config.toml`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// mDNS service type the server announces and clients browse for.
pub const MDNS_SERVICE_TYPE: &str = "_reelhouse._tcp.local.";
/// UDP port used for the broadcast discovery fallback.
pub const DISCOVERY_UDP_PORT: u16 = 47_481;
/// Default HTTP port of the server.
pub const DEFAULT_HTTP_PORT: u16 = 7_480;
/// Magic payload a client broadcasts to find servers over UDP.
pub const DISCOVERY_PROBE: &[u8] = b"REELHOUSE_DISCOVER_V1";

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ServerInfo {
    /// Stable server identity, persisted in the data directory.
    pub id: String,
    pub name: String,
    pub version: String,
    pub hostname: String,
    pub port: u16,
}

/// A server found on the LAN by a client.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq, Eq)]
#[ts(export)]
pub struct DiscoveredServer {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Candidate base URLs, best first (e.g. `http://192.168.1.10:7480`).
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LibraryKind {
    Movies,
    Shows,
    /// Audio files: artists, albums, tracks.
    Music,
    /// Audio files: authors, books, parts. Like music, plus listening
    /// progress, chapters and resume.
    Audiobooks,
}

impl LibraryKind {
    /// Music and audiobooks: audio files grouped into albums/books.
    pub fn is_audio(self) -> bool {
        matches!(self, Self::Music | Self::Audiobooks)
    }
}

impl LibraryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movies => "movies",
            Self::Shows => "shows",
            Self::Music => "music",
            Self::Audiobooks => "audiobooks",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "movies" => Some(Self::Movies),
            "shows" => Some(Self::Shows),
            "music" => Some(Self::Music),
            "audiobooks" => Some(Self::Audiobooks),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Library {
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    pub path: String,
    pub kind: LibraryKind,
    #[ts(type = "number")]
    pub item_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NewLibrary {
    pub name: String,
    pub path: String,
    pub kind: LibraryKind,
}

/// Rename a library or change its type (its files are then re-sorted).
#[derive(Debug, Clone, Serialize, Deserialize, TS, Default)]
#[ts(export)]
pub struct LibraryUpdate {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: Option<LibraryKind>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MediaKind {
    Movie,
    Episode,
    /// A song in a music library.
    Track,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS, Default, PartialEq)]
#[ts(export)]
pub struct VideoInfo {
    pub codec: String,
    pub profile: Option<String>,
    pub width: u32,
    pub height: u32,
    pub pix_fmt: Option<String>,
    pub bit_depth: Option<u32>,
    pub hdr: bool,
    pub frame_rate: Option<f64>,
    /// Transfer characteristics as ffprobe names them: `smpte2084` (PQ,
    /// HDR10) or `arib-std-b67` (HLG) for HDR. Missing for files probed by
    /// older versions; HDR without it is taken as PQ.
    #[serde(default)]
    pub transfer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export)]
pub struct AudioTrack {
    /// Position among the file's audio streams (`0:a:N` in ffmpeg terms).
    pub index: u32,
    pub codec: String,
    pub channels: u32,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export)]
pub struct SubtitleTrack {
    /// Position among the file's subtitle streams (`0:s:N`).
    pub index: u32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    /// Text subtitles can be converted to WebVTT; image subtitles (PGS, VobSub) cannot.
    pub text_based: bool,
    pub default: bool,
    pub forced: bool,
}

/// Technical description of a media file, as reported by ffprobe.
#[derive(Debug, Clone, Serialize, Deserialize, TS, Default, PartialEq)]
#[ts(export)]
pub struct MediaInfo {
    /// Normalised container: `mp4`, `webm`, `mkv`, `avi`, `ts`, ...
    pub container: String,
    pub duration_secs: Option<f64>,
    #[ts(type = "number | null")]
    pub bitrate: Option<i64>,
    pub video: Option<VideoInfo>,
    pub audio_tracks: Vec<AudioTrack>,
    pub subtitle_tracks: Vec<SubtitleTrack>,
    /// Chapters (audiobooks, some films). Empty when the file has none.
    #[serde(default)]
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export)]
pub struct Chapter {
    pub start_secs: f64,
    pub end_secs: f64,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Progress {
    pub position_secs: f64,
    pub watched: bool,
    #[ts(type = "number")]
    pub updated_at: i64,
}

/// The subtitle and audio track last chosen in the player for an item, so
/// the next playback (on any device) starts with them.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq, Eq)]
#[ts(export)]
pub struct TrackPrefs {
    /// Subtitle track index, `-1` for "off", `null` for "not chosen".
    pub subtitle: Option<i32>,
    /// Audio track index, `null` for "not chosen".
    pub audio_track: Option<u32>,
}

/// The subtitles last chosen for any episode of a show, so its other
/// episodes start with the same kind (track numbers differ between files):
/// the first track with this language, forced flag and title, else language
/// and forced flag, else language.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq, Eq)]
#[ts(export)]
pub struct ShowSubtitlePref {
    /// Subtitles turned off.
    pub off: bool,
    pub language: Option<String>,
    pub forced: bool,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OptimizedVersion {
    pub profile: OptimizeProfile,
    #[ts(type = "number")]
    pub size: i64,
    pub info: MediaInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MediaItem {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub library_id: i64,
    pub kind: MediaKind,
    pub title: String,
    pub year: Option<i32>,
    pub show_title: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Music: track artist.
    pub artist: Option<String>,
    /// Music: album title.
    pub album: Option<String>,
    /// Music: the album's artist (groups compilations), else the track artist.
    pub album_artist: Option<String>,
    /// Music: track number on the disc.
    pub track: Option<u32>,
    /// Music: disc number.
    pub disc: Option<u32>,
    pub file_name: String,
    #[ts(type = "number")]
    pub size: i64,
    pub info: Option<MediaInfo>,
    pub has_thumbnail: bool,
    pub optimized: Option<OptimizedVersion>,
    pub progress: Option<Progress>,
    /// Tracks last chosen in the player for this item, if any.
    pub track_prefs: Option<TrackPrefs>,
    /// Episodes: the subtitles last chosen for any episode of the show. Only
    /// filled in by `GET /api/items/{id}` (the player's request).
    #[serde(default)]
    pub show_subtitle: Option<ShowSubtitlePref>,
    #[ts(type = "number")]
    pub added_at: i64,
    /// Details from TMDB (movies and episodes), once matched.
    #[serde(default)]
    pub meta: Option<ItemMeta>,
    /// What the item belongs to, once matched: an episode's show (TMDB), a
    /// song's album (MusicBrainz) or an audiobook part's book (Open Library).
    #[serde(default)]
    pub group: Option<GroupMeta>,
}

/// Details of a movie or episode from The Movie Database. Pictures are
/// downloaded by the server: `/api/items/{id}/poster` and `/backdrop`.
#[derive(Debug, Clone, Serialize, Deserialize, TS, Default, PartialEq)]
#[ts(export)]
pub struct ItemMeta {
    #[ts(type = "number")]
    pub tmdb_id: i64,
    /// Official title (movies) or episode name.
    pub title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    /// TMDB user score, 0–10.
    pub rating: Option<f32>,
    pub runtime_mins: Option<u32>,
    /// A portrait poster (movies).
    pub has_poster: bool,
    /// A landscape picture: the backdrop (movies) or the episode's still.
    pub has_backdrop: bool,
    /// Chosen by hand ("Fix match"), so automatic matching leaves it alone.
    #[serde(default)]
    pub locked: bool,
    /// Main cast, in billing order (movies).
    #[serde(default)]
    pub cast: Vec<CastMember>,
    #[serde(default)]
    pub directors: Vec<String>,
    /// The series a movie belongs to ("The Lord of the Rings Collection").
    #[serde(default)]
    pub collection: Option<String>,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub collection_id: Option<i64>,
    /// TMDB ids of movies TMDB recommends or finds similar; used to pick
    /// "More like this" from the library.
    #[serde(default)]
    #[ts(skip)]
    pub related: Vec<i64>,
    /// What these details include; older ones are fetched again.
    #[serde(default)]
    #[ts(skip)]
    pub version: u32,
}

/// An actor and their role.
#[derive(Debug, Clone, Serialize, Deserialize, TS, Default, PartialEq)]
#[ts(export)]
pub struct CastMember {
    pub name: String,
    pub character: Option<String>,
    /// TMDB picture file (`/abc.jpg`): `/api/tmdb/w185/abc.jpg` on our server.
    pub photo: Option<String>,
}

/// Details of a group of items: a show (TMDB), an album (MusicBrainz) or an
/// audiobook (Open Library). Pictures: `/api/groups/{id}/poster` (poster or
/// cover) and `/backdrop` (shows).
#[derive(Debug, Clone, Serialize, Deserialize, TS, Default, PartialEq)]
#[ts(export)]
pub struct GroupMeta {
    /// Reelhouse's id for the group (library + name from the files).
    #[ts(type = "number")]
    pub id: i64,
    /// The source's id: TMDB show id, MusicBrainz release group, Open
    /// Library work (`/works/OL…W`).
    pub source_id: String,
    pub title: Option<String>,
    /// Albums: artist; books: author (as the source names them).
    pub creator: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    pub rating: Option<f32>,
    /// Poster (shows) or cover (albums, books).
    pub has_poster: bool,
    pub has_backdrop: bool,
    #[serde(default)]
    pub locked: bool,
    /// Main cast (shows).
    #[serde(default)]
    pub cast: Vec<CastMember>,
    /// Books: all authors (`creator` is the first).
    #[serde(default)]
    pub authors: Vec<String>,
    /// Audiobooks: who reads it.
    #[serde(default)]
    pub narrators: Vec<String>,
    /// Books: the series and the book's place in it ("1", "2.5").
    #[serde(default)]
    pub series: Option<String>,
    #[serde(default)]
    pub series_position: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    /// Audiobooks: length according to the store.
    #[serde(default)]
    pub runtime_mins: Option<u32>,
    /// What these details include; older ones are fetched again.
    #[serde(default)]
    #[ts(skip)]
    pub version: u32,
}

/// A search result offered by "Fix match".
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export)]
pub struct MatchCandidate {
    /// The source's id (see [`GroupMeta::source_id`]; TMDB ids as text).
    pub id: String,
    pub title: String,
    /// Artist or author.
    pub creator: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    /// Small picture on the source's image server (loaded by the browser).
    pub poster_url: Option<String>,
    /// Where it comes from, when a search covers several sources
    /// ("Audible", "Open Library").
    #[serde(default)]
    pub source: Option<String>,
}

/// `POST /api/items/{id}/match`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MatchRequest {
    pub id: String,
}

/// What the client's player can decode natively. The UI fills this in with
/// `MediaSource.isTypeSupported` / `canPlayType`, so the server never has to
/// guess based on a user agent. This matters for the Tauri client: stock CEF
/// builds ship without H.264/AAC, while Chrome does have them.
#[derive(Debug, Clone, Serialize, Deserialize, TS, Default)]
#[ts(export)]
pub struct ClientCaps {
    /// e.g. `["mp4", "webm"]`
    pub containers: Vec<String>,
    /// e.g. `["h264", "hevc", "av1", "vp9"]`
    pub video_codecs: Vec<String>,
    /// e.g. `["aac", "mp3", "opus", "flac", "ac3"]`
    pub audio_codecs: Vec<String>,
    /// Whether 10-bit video decodes (HDR content, HEVC Main10, AV1 10-bit).
    pub ten_bit: bool,
    /// Optional cap on output height (e.g. 1080 on a weak machine).
    pub max_height: Option<u32>,
    /// Audio-only formats the player plays directly, e.g. `["mp3", "flac",
    /// "ogg", "wav", "mp4"]` (mp4 = .m4a).
    #[serde(default)]
    pub audio_containers: Vec<String>,
    /// The player plays HLS natively (Safari / WKWebView). Live remuxes and
    /// transcodes are then delivered as HLS, because Apple's player refuses
    /// progressive streams without byte-range support.
    #[serde(default)]
    pub hls: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlaybackRequest {
    pub caps: ClientCaps,
    pub audio_track: Option<u32>,
    /// Force a server-side transcode even if direct play is possible.
    #[serde(default)]
    pub force_transcode: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PlaybackMode {
    /// Original (or optimized) file served as-is with HTTP range requests.
    Direct,
    /// Streams copied into a container the client can play (e.g. MKV → fMP4).
    Remux,
    /// Video copied, audio re-encoded.
    AudioTranscode,
    /// Video (and probably audio) re-encoded.
    Transcode,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SubtitleRef {
    pub index: u32,
    pub label: String,
    pub language: Option<String>,
    /// Path of the WebVTT endpoint (relative to the server base URL). Append
    /// `?start=<secs>` when playing a stream that was started at an offset.
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlaybackDecision {
    pub mode: PlaybackMode,
    /// Path (relative to the server base URL). For non-direct modes append
    /// `&start=<secs>` to seek: the server restarts the stream at that offset.
    pub url: String,
    pub mime: String,
    pub container: String,
    pub video_codec: String,
    pub audio_codec: String,
    /// `true` when the player can seek itself (direct play); `false` when
    /// seeking means requesting the stream again with a new `start`.
    pub native_seek: bool,
    pub duration_secs: Option<f64>,
    /// Human readable explanation, shown in the player's info overlay.
    pub reason: String,
    pub subtitles: Vec<SubtitleRef>,
    pub audio_track: u32,
}

/// Where a live stream asked to start at some time really starts: the video
/// keyframe at or before it. Request the stream with `start` = this value and
/// use it as the player's clock offset, so time and subtitles stay in sync.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SeekPoint {
    pub start: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProgressUpdate {
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub watched: Option<bool>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OptimizeProfile {
    /// H.264 + AAC in MP4. Plays in Chrome, Edge, Safari and Firefox, but not
    /// in stock CEF builds (no proprietary codecs).
    H264Aac,
    /// AV1 + Opus in WebM. Plays in every Chromium (including stock CEF) and
    /// Firefox. Slow to encode without AV1 hardware.
    Av1Opus,
}

impl OptimizeProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::H264Aac => "h264_aac",
            Self::Av1Opus => "av1_opus",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "h264_aac" => Some(Self::H264Aac),
            "av1_opus" => Some(Self::Av1Opus),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum JobKind {
    Scan,
    Optimize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Job {
    #[ts(type = "number")]
    pub id: i64,
    pub kind: JobKind,
    pub status: JobStatus,
    pub title: String,
    #[ts(type = "number | null")]
    pub item_id: Option<i64>,
    #[ts(type = "number | null")]
    pub library_id: Option<i64>,
    /// 0.0 – 1.0
    pub progress: f32,
    pub message: Option<String>,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS, Default)]
#[ts(export)]
pub struct OptimizeRequest {
    pub profile: Option<OptimizeProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HwAccelInfo {
    /// Hardware backend in use: `videotoolbox`, `nvenc`, `qsv`, `vaapi` or `none`.
    pub selected: String,
    /// Encoders ffmpeg reported *and* that passed a test encode.
    pub working_encoders: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ServerStatus {
    pub info: ServerInfo,
    pub ffmpeg_version: Option<String>,
    pub hw: HwAccelInfo,
    pub default_optimize_profile: OptimizeProfile,
    pub data_dir: String,
    /// Details and pictures are looked up online (default on).
    pub online_metadata: bool,
    /// A TMDB key is set (in settings or `REELHOUSE_TMDB_KEY`), so movies
    /// and shows are looked up. The key itself is never sent to clients.
    pub tmdb: bool,
    /// The key comes from `REELHOUSE_TMDB_KEY` (can't be changed in settings).
    pub tmdb_from_env: bool,
    /// Audible store audiobooks are looked up in.
    pub audible_store: String,
    /// The stores there are: `(code, name)`.
    pub audible_stores: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HomeResponse {
    pub continue_watching: Vec<MediaItem>,
    pub recently_added: Vec<MediaItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
}

/// Folder browser used when adding a library (folders on the *server*).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FsListing {
    pub path: String,
    pub parent: Option<String>,
    pub dirs: Vec<FsEntry>,
    /// What the folder looks like it holds, from its file names, to preselect
    /// the type when adding a library. `None`: no media found.
    pub suggested_kind: Option<LibraryKind>,
    /// Where browsing can start over: the drives on Windows (`C:\`, `D:\`, …),
    /// `/` and the mounted disks in `/Volumes` on macOS, `/` on Linux.
    pub roots: Vec<FsEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS, Default)]
#[ts(export)]
pub struct SettingsUpdate {
    pub name: Option<String>,
    pub default_optimize_profile: Option<OptimizeProfile>,
    /// TMDB API key or read access token; `""` removes it.
    #[serde(default)]
    #[ts(optional)]
    pub tmdb_api_key: Option<String>,
    /// Look up details and pictures online (TMDB, MusicBrainz, Audible, Open
    /// Library).
    #[serde(default)]
    #[ts(optional)]
    pub online_metadata: Option<bool>,
    /// Audible store for audiobooks: `us`, `uk`, `de`, ...
    #[serde(default)]
    #[ts(optional)]
    pub audible_store: Option<String>,
}

/// A server release newer than the running one, from the update manifest at
/// releases.eptic.ro (`/reelhouse/server/update/<platform>/<kind>/<version>`).
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq, Eq)]
#[ts(export)]
pub struct ServerUpdate {
    pub version: String,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
    /// Package to download (redirects to the actual file).
    pub url: String,
    /// Hex SHA-256 of the package; checked before installing.
    pub sha256: String,
    #[ts(type = "number | null")]
    pub size: Option<u64>,
}

/// `GET /api/update`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdateStatus {
    /// False for development builds and platforms without packages.
    pub enabled: bool,
    /// Why self-update is off (null when it's on).
    pub off: Option<UpdatesOff>,
    pub current_version: String,
    pub available: Option<ServerUpdate>,
    /// Unix seconds of the last successful check.
    #[ts(type = "number | null")]
    pub last_checked: Option<i64>,
    /// Set while downloading/installing.
    pub installing: bool,
    /// What the install is doing (null when not installing).
    pub install_stage: Option<InstallStage>,
    /// Download progress 0–1 while downloading; null otherwise, or when the
    /// size is unknown.
    pub progress: Option<f32>,
    pub error: Option<String>,
}

/// Why the server doesn't update itself.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UpdatesOff {
    /// Run from a cargo `target/` folder.
    Development,
    /// No update packages for this platform (e.g. Linux: updated by its
    /// package manager).
    Platform,
    /// Turned off with REELHOUSE_DISABLE_UPDATES.
    Disabled,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InstallStage {
    Downloading,
    /// Verifying, unpacking and swapping in the new files.
    Installing,
}

/// Server-sent events on `/api/events`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ServerEvent {
    Job {
        job: Job,
    },
    LibraryChanged {
        #[ts(type = "number")]
        library_id: i64,
    },
}
