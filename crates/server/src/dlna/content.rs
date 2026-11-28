//! What a DLNA client sees when it browses: Reelhouse's libraries as folders.
//!
//! ```text
//! 0 (root)
//! ├── recent                    Recently Added
//! ├── lib:1                     Movies → item:…
//! ├── lib:2                     Shows
//! │   └── show:2:<hex name>     a show
//! │       └── season:2:<hex>:1  Season 1 → item:…
//! ├── lib:3                     Music
//! │   └── album:3:<hex key>     an album → item:…
//! └── lib:4                     Audiobooks
//!     └── album:4:<hex key>     a book → item:… (audioBook)
//! ```

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use api_types::{LibraryKind, MediaItem, MediaKind};
use library::Db;

use super::xml::escape;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectId {
    Root,
    Recent,
    Library(i64),
    Show {
        lib: i64,
        name: String,
    },
    Season {
        lib: i64,
        name: String,
        season: u32,
    },
    /// `key` is [`album_key`]: album artist and album title.
    Album {
        lib: i64,
        key: String,
    },
    Item(i64),
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<String> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

impl ObjectId {
    pub fn parse(s: &str) -> Option<Self> {
        let parts: Vec<&str> = s.split(':').collect();
        Some(match parts.as_slice() {
            ["0"] => Self::Root,
            ["recent"] => Self::Recent,
            ["lib", id] => Self::Library(id.parse().ok()?),
            ["show", lib, name] => Self::Show {
                lib: lib.parse().ok()?,
                name: unhex(name)?,
            },
            ["season", lib, name, season] => Self::Season {
                lib: lib.parse().ok()?,
                name: unhex(name)?,
                season: season.parse().ok()?,
            },
            ["album", lib, key] => Self::Album {
                lib: lib.parse().ok()?,
                key: unhex(key)?,
            },
            ["item", id] => Self::Item(id.parse().ok()?),
            _ => return None,
        })
    }

    pub fn to_id(&self) -> String {
        match self {
            Self::Root => "0".into(),
            Self::Recent => "recent".into(),
            Self::Library(id) => format!("lib:{id}"),
            Self::Show { lib, name } => format!("show:{lib}:{}", hex(name)),
            Self::Season { lib, name, season } => format!("season:{lib}:{}:{season}", hex(name)),
            Self::Album { lib, key } => format!("album:{lib}:{}", hex(key)),
            Self::Item(id) => format!("item:{id}"),
        }
    }
}

pub enum Entry {
    Container {
        id: ObjectId,
        parent: String,
        title: String,
        child_count: usize,
    },
    Item {
        parent: String,
        title: String,
        item: Box<MediaItem>,
    },
}

const RECENT_COUNT: i64 = 50;

fn show_name(i: &MediaItem) -> String {
    i.show_title
        .clone()
        .unwrap_or_else(|| "Unknown show".into())
}

fn episode_code(i: &MediaItem) -> String {
    match (i.season, i.episode) {
        (Some(s), Some(e)) => format!("S{s:02}E{e:02}"),
        (Some(s), None) => format!("S{s:02}"),
        _ => String::new(),
    }
}

/// Title shown inside its own folder.
fn item_title(i: &MediaItem) -> String {
    match i.kind {
        MediaKind::Movie => match i.year {
            Some(y) => format!("{} ({y})", i.title),
            None => i.title.clone(),
        },
        MediaKind::Episode => match i.episode {
            Some(e) => format!("{e}. {}", i.title),
            None => i.title.clone(),
        },
        MediaKind::Track => match i.track {
            Some(t) => format!("{t}. {}", i.title),
            None => i.title.clone(),
        },
    }
}

/// How the tracks of one album/book are numbered in their titles. Many TVs
/// sort a folder by title, so numbers are zero-padded to the same width
/// ("01." … "12.", "001." … "140." for a book in many MP3 parts), and get a
/// disc prefix ("2-05.") when the album spans several discs, where track
/// numbers repeat.
struct Numbering {
    width: usize,
    discs: bool,
}

impl Numbering {
    fn of(tracks: &[MediaItem]) -> Self {
        let max = tracks.iter().filter_map(|i| i.track).max().unwrap_or(0);
        let discs: HashSet<u32> = tracks.iter().filter_map(|i| i.disc).collect();
        Self {
            width: max.to_string().len().max(2),
            discs: discs.len() > 1,
        }
    }

    fn title(&self, i: &MediaItem) -> String {
        let w = self.width;
        match (i.disc, i.track) {
            (Some(d), Some(t)) if self.discs => format!("{d}-{t:0w$}. {}", i.title),
            (_, Some(t)) => format!("{t:0w$}. {}", i.title),
            _ => i.title.clone(),
        }
    }
}

/// Ids of the audiobook libraries. Their files are tracks like music, but
/// are described to DLNA clients as audiobooks.
pub fn audiobook_libraries(db: &Db) -> Result<HashSet<i64>> {
    Ok(db
        .libraries()?
        .into_iter()
        .filter(|l| l.kind == LibraryKind::Audiobooks)
        .map(|l| l.id)
        .collect())
}

/// The book's author: album artist, else the file's artist.
fn author(i: &MediaItem) -> Option<&str> {
    i.album_artist
        .as_deref()
        .filter(|a| !a.is_empty())
        .or(i.artist.as_deref())
}

/// Title shown in mixed lists (Recently Added).
fn full_title(i: &MediaItem) -> String {
    match i.kind {
        MediaKind::Movie => item_title(i),
        MediaKind::Episode => format!("{} · {} {}", show_name(i), episode_code(i), i.title),
        MediaKind::Track => format!(
            "{} · {}",
            i.artist.as_deref().unwrap_or("Unknown artist"),
            i.title
        ),
    }
}

/// The folder an item lives in.
fn canonical_parent(i: &MediaItem) -> ObjectId {
    match i.kind {
        MediaKind::Movie => ObjectId::Library(i.library_id),
        MediaKind::Episode => ObjectId::Season {
            lib: i.library_id,
            name: show_name(i),
            season: i.season.unwrap_or(0),
        },
        MediaKind::Track => ObjectId::Album {
            lib: i.library_id,
            key: album_key(i),
        },
    }
}

/// Album artist and album, separated by a unit separator.
fn album_key(i: &MediaItem) -> String {
    format!(
        "{}\u{1f}{}",
        i.album_artist.as_deref().unwrap_or_default(),
        i.album.as_deref().unwrap_or_default()
    )
}

fn album_title(key: &str) -> String {
    match key.split_once('\u{1f}') {
        Some((artist, album)) if !artist.is_empty() => format!("{album} — {artist}"),
        Some((_, album)) => album.to_string(),
        None => key.to_string(),
    }
}

/// Albums of a music library: key → tracks (in disc/track order).
fn albums(db: &Db, lib: i64) -> Result<BTreeMap<String, Vec<MediaItem>>> {
    let mut out: BTreeMap<String, Vec<MediaItem>> = BTreeMap::new();
    for i in db.items(lib)? {
        out.entry(album_key(&i)).or_default().push(i);
    }
    Ok(out)
}

/// Shows of a library: name → season → episodes (in episode order).
fn shows(db: &Db, lib: i64) -> Result<BTreeMap<String, BTreeMap<u32, Vec<MediaItem>>>> {
    let mut out: BTreeMap<String, BTreeMap<u32, Vec<MediaItem>>> = BTreeMap::new();
    for i in db.items(lib)? {
        out.entry(show_name(&i))
            .or_default()
            .entry(i.season.unwrap_or(0))
            .or_default()
            .push(i);
    }
    Ok(out)
}

fn season_title(season: u32) -> String {
    if season == 0 {
        "Specials".into()
    } else {
        format!("Season {season}")
    }
}

/// The object itself (BrowseMetadata). `None` if it doesn't exist.
pub fn metadata(db: &Db, id: &ObjectId) -> Result<Option<Entry>> {
    let container = |id: ObjectId, parent: String, title: String, child_count: usize| {
        Some(Entry::Container {
            id,
            parent,
            title,
            child_count,
        })
    };
    Ok(match id {
        ObjectId::Root => container(
            ObjectId::Root,
            "-1".into(),
            "Reelhouse".into(),
            db.libraries()?.len() + 1,
        ),
        ObjectId::Recent => container(
            ObjectId::Recent,
            "0".into(),
            "Recently Added".into(),
            db.recently_added(RECENT_COUNT)?.len(),
        ),
        ObjectId::Library(lib) => match db.library(*lib)? {
            Some(l) => {
                let count = match l.kind {
                    LibraryKind::Movies => l.item_count as usize,
                    LibraryKind::Shows => shows(db, l.id)?.len(),
                    LibraryKind::Music | LibraryKind::Audiobooks => albums(db, l.id)?.len(),
                };
                container(id.clone(), "0".into(), l.name, count)
            }
            None => None,
        },
        ObjectId::Show { lib, name } => shows(db, *lib)?.get(name).and_then(|seasons| {
            container(
                id.clone(),
                ObjectId::Library(*lib).to_id(),
                name.clone(),
                seasons.len(),
            )
        }),
        ObjectId::Season { lib, name, season } => shows(db, *lib)?
            .get(name)
            .and_then(|s| s.get(season))
            .and_then(|eps| {
                container(
                    id.clone(),
                    ObjectId::Show {
                        lib: *lib,
                        name: name.clone(),
                    }
                    .to_id(),
                    season_title(*season),
                    eps.len(),
                )
            }),
        ObjectId::Album { lib, key } => albums(db, *lib)?.get(key).and_then(|tracks| {
            container(
                id.clone(),
                ObjectId::Library(*lib).to_id(),
                album_title(key),
                tracks.len(),
            )
        }),
        ObjectId::Item(item) => db.item(*item)?.map(|i| Entry::Item {
            parent: canonical_parent(&i).to_id(),
            title: item_title(&i),
            item: Box::new(i),
        }),
    })
}

/// The object's children (BrowseDirectChildren). `None` if it doesn't exist.
pub fn children(db: &Db, id: &ObjectId) -> Result<Option<Vec<Entry>>> {
    let parent = id.to_id();
    let items = |list: Vec<MediaItem>, title: fn(&MediaItem) -> String| -> Vec<Entry> {
        list.into_iter()
            .map(|i| Entry::Item {
                parent: parent.clone(),
                title: title(&i),
                item: Box::new(i),
            })
            .collect()
    };
    Ok(Some(match id {
        ObjectId::Root => {
            let mut out = vec![];
            for l in db.libraries()? {
                if let Some(e) = metadata(db, &ObjectId::Library(l.id))? {
                    out.push(e);
                }
            }
            if let Some(e) = metadata(db, &ObjectId::Recent)? {
                out.push(e);
            }
            out
        }
        ObjectId::Recent => items(db.recently_added(RECENT_COUNT)?, full_title),
        ObjectId::Library(lib) => match db.library(*lib)? {
            None => return Ok(None),
            Some(l) if l.kind == LibraryKind::Movies => items(db.items(*lib)?, item_title),
            Some(l) if l.kind.is_audio() => albums(db, *lib)?
                .into_iter()
                .map(|(key, tracks)| Entry::Container {
                    id: ObjectId::Album {
                        lib: *lib,
                        key: key.clone(),
                    },
                    parent: parent.clone(),
                    title: album_title(&key),
                    child_count: tracks.len(),
                })
                .collect(),
            Some(_) => shows(db, *lib)?
                .into_iter()
                .map(|(name, seasons)| Entry::Container {
                    id: ObjectId::Show {
                        lib: *lib,
                        name: name.clone(),
                    },
                    parent: parent.clone(),
                    title: name,
                    child_count: seasons.len(),
                })
                .collect(),
        },
        ObjectId::Show { lib, name } => match shows(db, *lib)?.remove(name) {
            None => return Ok(None),
            Some(seasons) => seasons
                .into_iter()
                .map(|(season, eps)| Entry::Container {
                    id: ObjectId::Season {
                        lib: *lib,
                        name: name.clone(),
                        season,
                    },
                    parent: parent.clone(),
                    title: season_title(season),
                    child_count: eps.len(),
                })
                .collect(),
        },
        ObjectId::Season { lib, name, season } => {
            match shows(db, *lib)?
                .remove(name)
                .and_then(|mut s| s.remove(season))
            {
                None => return Ok(None),
                Some(eps) => items(eps, item_title),
            }
        }
        ObjectId::Album { lib, key } => match albums(db, *lib)?.remove(key) {
            None => return Ok(None),
            Some(tracks) => {
                let numbering = Numbering::of(&tracks);
                tracks
                    .into_iter()
                    .map(|i| Entry::Item {
                        parent: parent.clone(),
                        title: numbering.title(&i),
                        item: Box::new(i),
                    })
                    .collect()
            }
        },
        ObjectId::Item(_) => vec![],
    }))
}

/// MIME type for a container, as DLNA renderers expect it.
pub fn mime(container: &str, audio_only: bool) -> &'static str {
    if audio_only {
        return match container {
            "mp3" => "audio/mpeg",
            "flac" => "audio/flac",
            "mp4" | "mov" => "audio/mp4",
            "ogg" => "audio/ogg",
            "wav" => "audio/wav",
            "aiff" => "audio/aiff",
            "wma" => "audio/x-ms-wma",
            "aac" => "audio/aac",
            "mkv" | "mka" => "audio/x-matroska",
            _ => "audio/mpeg",
        };
    }
    match container {
        "mkv" => "video/x-matroska",
        "mp4" | "mov" => "video/mp4",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "ts" => "video/vnd.dlna.mpeg-tts",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "mpeg" => "video/mpeg",
        "ogg" => "video/ogg",
        _ => "video/mpeg",
    }
}

/// `DLNA.ORG_OP=01`: byte-range seeking supported. `FLAGS`: streaming
/// transfer mode, background transfer, DLNA 1.5.
pub const DLNA_FEATURES: &str =
    "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000";

fn duration(secs: f64) -> String {
    let ms = (secs * 1000.0).round() as u64;
    format!(
        "{}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// DIDL-Lite document for these entries. `base` is e.g. `http://192.168.1.5:7480`;
/// `audiobooks` is [`audiobook_libraries`].
pub fn didl(entries: &[Entry], base: &str, audiobooks: &HashSet<i64>) -> String {
    let mut x = String::from(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:dlna="urn:schemas-dlna-org:metadata-1-0/">"#,
    );
    for e in entries {
        match e {
            Entry::Container {
                id,
                parent,
                title,
                child_count,
            } => x.push_str(&format!(
                r#"<container id="{}" parentID="{}" childCount="{child_count}" restricted="1" searchable="0"><dc:title>{}</dc:title><upnp:class>object.container.storageFolder</upnp:class></container>"#,
                escape(&id.to_id()),
                escape(parent),
                escape(title),
            )),
            Entry::Item { parent, title, item } => {
                let info = item.info.clone().unwrap_or_default();
                let audiobook =
                    item.kind == MediaKind::Track && audiobooks.contains(&item.library_id);
                let class = match item.kind {
                    MediaKind::Movie => "object.item.videoItem.movie",
                    MediaKind::Episode => "object.item.videoItem",
                    MediaKind::Track if audiobook => "object.item.audioItem.audioBook",
                    MediaKind::Track => "object.item.audioItem.musicTrack",
                };
                let mut res_attrs = format!(r#" size="{}""#, item.size);
                if let Some(d) = info.duration_secs {
                    res_attrs.push_str(&format!(r#" duration="{}""#, duration(d)));
                }
                if let Some(v) = &info.video {
                    res_attrs.push_str(&format!(r#" resolution="{}x{}""#, v.width, v.height));
                }
                if let Some(b) = info.bitrate {
                    // UPnP bitrate is in bytes per second.
                    res_attrs.push_str(&format!(r#" bitrate="{}""#, b / 8));
                }
                x.push_str(&format!(
                    r#"<item id="item:{id}" parentID="{parent}" restricted="1"><dc:title>{title}</dc:title><upnp:class>{class}</upnp:class>"#,
                    id = item.id,
                    parent = escape(parent),
                    title = escape(title),
                ));
                if let Some(y) = item.year {
                    x.push_str(&format!("<dc:date>{y}-01-01</dc:date>"));
                }
                if item.kind == MediaKind::Episode {
                    x.push_str(&format!(
                        "<upnp:seriesTitle>{}</upnp:seriesTitle>",
                        escape(&show_name(item))
                    ));
                    if let Some(e) = item.episode {
                        x.push_str(&format!("<upnp:episodeNumber>{e}</upnp:episodeNumber>"));
                    }
                    if let Some(s) = item.season {
                        x.push_str(&format!("<upnp:episodeSeason>{s}</upnp:episodeSeason>"));
                    }
                }
                if audiobook {
                    // Book players look for the author; music-minded ones
                    // only show artist/album, so those stay too.
                    if let Some(a) = author(item) {
                        x.push_str(&format!(
                            "<upnp:author>{0}</upnp:author><dc:creator>{0}</dc:creator><upnp:artist>{0}</upnp:artist>",
                            escape(a)
                        ));
                    }
                    if let Some(b) = &item.album {
                        x.push_str(&format!("<upnp:album>{}</upnp:album>", escape(b)));
                    }
                    if let Some(t) = item.track {
                        x.push_str(&format!(
                            "<upnp:originalTrackNumber>{t}</upnp:originalTrackNumber>"
                        ));
                    }
                } else if item.kind == MediaKind::Track {
                    if let Some(a) = &item.artist {
                        x.push_str(&format!(
                            "<upnp:artist>{0}</upnp:artist><dc:creator>{0}</dc:creator>",
                            escape(a)
                        ));
                    }
                    if let Some(a) = &item.album {
                        x.push_str(&format!("<upnp:album>{}</upnp:album>", escape(a)));
                    }
                    if let Some(t) = item.track {
                        x.push_str(&format!(
                            "<upnp:originalTrackNumber>{t}</upnp:originalTrackNumber>"
                        ));
                    }
                }
                if item.has_thumbnail {
                    x.push_str(&format!(
                        r#"<upnp:albumArtURI dlna:profileID="JPEG_TN">{base}/api/items/{}/thumbnail</upnp:albumArtURI>"#,
                        item.id
                    ));
                }
                x.push_str(&format!(
                    r#"<res protocolInfo="http-get:*:{}:{DLNA_FEATURES}"{res_attrs}>{base}/dlna/media/{}</res></item>"#,
                    mime(&info.container, info.video.is_none()),
                    item.id
                ));
            }
        }
    }
    x.push_str("</DIDL-Lite>");
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_ids_roundtrip() {
        for id in [
            ObjectId::Root,
            ObjectId::Recent,
            ObjectId::Library(3),
            ObjectId::Show {
                lib: 2,
                name: "Tom & Jerry: Ünïcode".into(),
            },
            ObjectId::Season {
                lib: 2,
                name: "The Show".into(),
                season: 4,
            },
            ObjectId::Album {
                lib: 3,
                key: "Artist\u{1f}Album".into(),
            },
            ObjectId::Item(99),
        ] {
            assert_eq!(ObjectId::parse(&id.to_id()), Some(id));
        }
        assert_eq!(ObjectId::parse("show:2:zz"), None);
        assert_eq!(ObjectId::parse("nope"), None);
    }

    #[test]
    fn music_browses_as_albums() {
        use api_types::{AudioTrack, MediaInfo, NewLibrary};
        use library::db::ItemRow;

        let db = Db::open_in_memory().unwrap();
        let lib = db
            .create_library(&NewLibrary {
                name: "Music".into(),
                path: "/m".into(),
                kind: LibraryKind::Music,
            })
            .unwrap();
        for (n, album) in [(2, "B"), (1, "B"), (1, "A")] {
            db.upsert_item(&ItemRow {
                library_id: lib,
                path: format!("/m/{album}{n}.flac"),
                kind: MediaKind::Track,
                title: format!("Song {n}"),
                year: None,
                show_title: None,
                season: None,
                episode: None,
                artist: Some("Art & Co".into()),
                album: Some(album.into()),
                album_artist: Some("Art & Co".into()),
                track: Some(n),
                disc: None,
                size: 1,
                mtime: 1,
                info: Some(MediaInfo {
                    container: "flac".into(),
                    audio_tracks: vec![AudioTrack {
                        index: 0,
                        codec: "flac".into(),
                        channels: 2,
                        language: None,
                        title: None,
                        default: true,
                    }],
                    ..Default::default()
                }),
            })
            .unwrap();
        }
        let albums = children(&db, &ObjectId::Library(lib)).unwrap().unwrap();
        let titles: Vec<String> = albums
            .iter()
            .map(|e| match e {
                Entry::Container { title, .. } => title.clone(),
                Entry::Item { .. } => panic!("expected albums"),
            })
            .collect();
        assert_eq!(titles, ["A — Art & Co", "B — Art & Co"]);
        let Entry::Container { id: album_b, .. } = &albums[1] else {
            unreachable!()
        };
        let tracks = children(&db, album_b).unwrap().unwrap();
        let names: Vec<String> = tracks
            .iter()
            .map(|e| match e {
                Entry::Item { title, .. } => title.clone(),
                Entry::Container { .. } => panic!("expected tracks"),
            })
            .collect();
        assert_eq!(names, ["01. Song 1", "02. Song 2"], "in track order");
        let xml = didl(&tracks, "http://h:1", &audiobook_libraries(&db).unwrap());
        assert!(xml.contains("object.item.audioItem.musicTrack"));
        assert!(!xml.contains("audioBook"));
        assert!(xml.contains("<upnp:artist>Art &amp; Co</upnp:artist>"));
        assert!(xml.contains("http-get:*:audio/flac:"));
        // The track's parent is its album.
        let Some(Entry::Item { parent, .. }) = metadata(&db, &ObjectId::Item(1)).unwrap() else {
            panic!()
        };
        assert!(parent.starts_with("album:"));
    }

    #[test]
    fn audiobooks_browse_as_books() {
        use api_types::{AudioTrack, MediaInfo, NewLibrary};
        use library::db::ItemRow;

        let db = Db::open_in_memory().unwrap();
        let lib = db
            .create_library(&NewLibrary {
                name: "Audiobooks".into(),
                path: "/a".into(),
                kind: LibraryKind::Audiobooks,
            })
            .unwrap();
        // A two-CD book in MP3 parts; disc 2 has more than 9 tracks.
        let parts = (1..=2)
            .map(|n| (1, n))
            .chain((1..=10).map(|n| (2, n)))
            .collect::<Vec<_>>();
        for &(disc, n) in &parts {
            db.upsert_item(&ItemRow {
                library_id: lib,
                path: format!("/a/Author/Book/CD{disc}/{n}.mp3"),
                kind: MediaKind::Track,
                title: format!("Part {n}"),
                year: None,
                show_title: None,
                season: None,
                episode: None,
                artist: Some("Narrator".into()),
                album: Some("The Book".into()),
                album_artist: Some("The Author".into()),
                track: Some(n),
                disc: Some(disc),
                size: 1,
                mtime: 1,
                info: Some(MediaInfo {
                    container: "mp3".into(),
                    audio_tracks: vec![AudioTrack {
                        index: 0,
                        codec: "mp3".into(),
                        channels: 2,
                        language: None,
                        title: None,
                        default: true,
                    }],
                    ..Default::default()
                }),
            })
            .unwrap();
        }
        let books = children(&db, &ObjectId::Library(lib)).unwrap().unwrap();
        let [
            Entry::Container {
                id: book, title, ..
            },
        ] = books.as_slice()
        else {
            panic!("expected one book")
        };
        assert_eq!(title, "The Book — The Author");
        let parts = children(&db, book).unwrap().unwrap();
        let names: Vec<&str> = parts
            .iter()
            .map(|e| match e {
                Entry::Item { title, .. } => title.as_str(),
                Entry::Container { .. } => panic!("expected parts"),
            })
            .collect();
        assert_eq!(names[..3], ["1-01. Part 1", "1-02. Part 2", "2-01. Part 1"]);
        assert_eq!(names[11], "2-10. Part 10");
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, names, "a TV sorting by title keeps the order");
        let xml = didl(&parts, "http://h:1", &audiobook_libraries(&db).unwrap());
        assert!(xml.contains("object.item.audioItem.audioBook"));
        assert!(!xml.contains("musicTrack"));
        assert!(xml.contains("<upnp:author>The Author</upnp:author>"));
        assert!(xml.contains("http-get:*:audio/mpeg:"));
    }

    #[test]
    fn durations() {
        assert_eq!(duration(5492.5), "1:31:32.500");
        assert_eq!(duration(59.0), "0:00:59.000");
    }
}
