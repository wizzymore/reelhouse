//! SQLite storage. Queries are tiny and local, so a mutex-guarded connection
//! used directly from async code is plenty for a home server.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result};
use api_types::{
    Job, JobKind, JobStatus, Library, LibraryKind, MediaInfo, MediaItem, MediaKind, NewLibrary,
    OptimizeProfile, OptimizedVersion, Progress, TrackPrefs,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::now;

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS libraries (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    kind TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS items (
    id                INTEGER PRIMARY KEY,
    library_id        INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    path              TEXT NOT NULL UNIQUE,
    kind              TEXT NOT NULL,
    title             TEXT NOT NULL,
    year              INTEGER,
    show_title        TEXT,
    season            INTEGER,
    episode           INTEGER,
    size              INTEGER NOT NULL,
    mtime             INTEGER NOT NULL,
    info              TEXT,
    has_thumb         INTEGER NOT NULL DEFAULT 0,
    optimized_path    TEXT,
    optimized_profile TEXT,
    optimized_size    INTEGER,
    optimized_info    TEXT,
    added_at          INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS items_library ON items(library_id);
CREATE INDEX IF NOT EXISTS items_added ON items(added_at);

CREATE TABLE IF NOT EXISTS progress (
    item_id    INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
    position   REAL NOT NULL,
    watched    INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Subtitle / audio track last chosen for an item (subtitle -1 = off).
CREATE TABLE IF NOT EXISTS track_prefs (
    item_id     INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
    subtitle    INTEGER,
    audio_track INTEGER
);

CREATE TABLE IF NOT EXISTS jobs (
    id         INTEGER PRIMARY KEY,
    kind       TEXT NOT NULL,
    status     TEXT NOT NULL,
    title      TEXT NOT NULL,
    item_id    INTEGER,
    library_id INTEGER,
    progress   REAL NOT NULL DEFAULT 0,
    message    TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
"#;

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

/// What the scanner writes for one file.
#[derive(Debug, Clone)]
pub struct ItemRow {
    pub library_id: i64,
    pub path: String,
    pub kind: MediaKind,
    pub title: String,
    pub year: Option<i32>,
    pub show_title: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track: Option<u32>,
    pub disc: Option<u32>,
    pub size: i64,
    pub mtime: i64,
    pub info: Option<MediaInfo>,
}

/// Paths and metadata the streaming code needs.
#[derive(Debug, Clone)]
pub struct ItemFiles {
    pub path: PathBuf,
    pub info: Option<MediaInfo>,
    pub optimized: Option<(PathBuf, OptimizeProfile, MediaInfo)>,
    pub title: String,
}

pub struct KnownFile {
    pub id: i64,
    pub size: i64,
    pub mtime: i64,
    pub probed: bool,
}

const ITEM_COLUMNS: &str = "i.id, i.library_id, i.kind, i.title, i.year, i.show_title, i.season, i.episode, \
    i.path, i.size, i.info, i.has_thumb, i.optimized_profile, i.optimized_size, i.optimized_info, i.added_at, \
    p.position, p.watched, p.updated_at, t.item_id, t.subtitle, t.audio_track, \
    i.artist, i.album, i.album_artist, i.track_no, i.disc";

/// Columns added after the first release, as `(name, type)`; added to
/// existing databases on start.
const ADDED_ITEM_COLUMNS: &[(&str, &str)] = &[
    ("artist", "TEXT"),
    ("album", "TEXT"),
    ("album_artist", "TEXT"),
    ("track_no", "INTEGER"),
    ("disc", "INTEGER"),
];

fn migrate(conn: &Connection) -> Result<()> {
    let existing: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('items')")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for (name, ty) in ADDED_ITEM_COLUMNS {
        if !existing.iter().any(|c| c == name) {
            conn.execute_batch(&format!("ALTER TABLE items ADD COLUMN {name} {ty}"))
                .with_context(|| format!("adding column items.{name}"))?;
        }
    }
    Ok(())
}
const ITEM_FROM: &str =
    "items i LEFT JOIN progress p ON p.item_id = i.id LEFT JOIN track_prefs t ON t.item_id = i.id";

fn job_kind(s: &str) -> JobKind {
    if s == "optimize" {
        JobKind::Optimize
    } else {
        JobKind::Scan
    }
}
fn job_kind_str(k: JobKind) -> &'static str {
    match k {
        JobKind::Scan => "scan",
        JobKind::Optimize => "optimize",
    }
}
fn status_str(s: JobStatus) -> &'static str {
    match s {
        JobStatus::Queued => "queued",
        JobStatus::Running => "running",
        JobStatus::Done => "done",
        JobStatus::Failed => "failed",
        JobStatus::Cancelled => "cancelled",
    }
}
fn status(s: &str) -> JobStatus {
    match s {
        "running" => JobStatus::Running,
        "done" => JobStatus::Done,
        "failed" => JobStatus::Failed,
        "cancelled" => JobStatus::Cancelled,
        _ => JobStatus::Queued,
    }
}

fn json<T: serde::de::DeserializeOwned>(s: Option<String>) -> Option<T> {
    s.and_then(|s| serde_json::from_str(&s).ok())
}

fn item_from_row(r: &Row) -> rusqlite::Result<MediaItem> {
    let path: String = r.get(8)?;
    let optimized = match (
        r.get::<_, Option<String>>(12)?,
        r.get::<_, Option<i64>>(13)?,
        json::<MediaInfo>(r.get(14)?),
    ) {
        (Some(p), Some(size), Some(info)) => {
            OptimizeProfile::parse(&p).map(|profile| OptimizedVersion {
                profile,
                size,
                info,
            })
        }
        _ => None,
    };
    let progress = match r.get::<_, Option<f64>>(16)? {
        Some(position_secs) => Some(Progress {
            position_secs,
            watched: r.get::<_, i64>(17)? != 0,
            updated_at: r.get(18)?,
        }),
        None => None,
    };
    Ok(MediaItem {
        id: r.get(0)?,
        library_id: r.get(1)?,
        kind: match r.get::<_, String>(2)?.as_str() {
            "episode" => MediaKind::Episode,
            "track" => MediaKind::Track,
            _ => MediaKind::Movie,
        },
        artist: r.get(22)?,
        album: r.get(23)?,
        album_artist: r.get(24)?,
        track: r.get(25)?,
        disc: r.get(26)?,
        title: r.get(3)?,
        year: r.get(4)?,
        show_title: r.get(5)?,
        season: r.get(6)?,
        episode: r.get(7)?,
        file_name: Path::new(&path)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or(path),
        size: r.get(9)?,
        info: json(r.get(10)?),
        has_thumbnail: r.get::<_, i64>(11)? != 0,
        optimized,
        progress,
        added_at: r.get(15)?,
        track_prefs: match r.get::<_, Option<i64>>(19)? {
            Some(_) => Some(TrackPrefs {
                subtitle: r.get(20)?,
                audio_track: r.get(21)?,
            }),
            None => None,
        },
    })
}

fn job_from_row(r: &Row) -> rusqlite::Result<Job> {
    Ok(Job {
        id: r.get(0)?,
        kind: job_kind(&r.get::<_, String>(1)?),
        status: status(&r.get::<_, String>(2)?),
        title: r.get(3)?,
        item_id: r.get(4)?,
        library_id: r.get(5)?,
        progress: r.get::<_, f64>(6)? as f32,
        message: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

const JOB_COLUMNS: &str =
    "id, kind, status, title, item_id, library_id, progress, message, created_at, updated_at";

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).context("creating schema")?;
        migrate(&conn)?;
        // Jobs that were running when the server stopped will never finish.
        conn.execute(
            "UPDATE jobs SET status = 'failed', message = 'interrupted by server restart' WHERE status IN ('queued', 'running')",
            [],
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn c(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- settings ----

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .c()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.c().execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    // ---- libraries ----

    pub fn libraries(&self) -> Result<Vec<Library>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT l.id, l.name, l.path, l.kind, (SELECT COUNT(*) FROM items i WHERE i.library_id = l.id) \
             FROM libraries l ORDER BY l.name",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Library {
                id: r.get(0)?,
                name: r.get(1)?,
                path: r.get(2)?,
                kind: LibraryKind::parse(&r.get::<_, String>(3)?).unwrap_or(LibraryKind::Movies),
                item_count: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn library(&self, id: i64) -> Result<Option<Library>> {
        Ok(self.libraries()?.into_iter().find(|l| l.id == id))
    }

    pub fn create_library(&self, l: &NewLibrary) -> Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO libraries(name, path, kind) VALUES (?1, ?2, ?3)",
            params![l.name, l.path, l.kind.as_str()],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Rename and/or change the type. A new type marks every file as changed,
    /// so the next scan sorts them again (ids, progress and thumbnails stay).
    pub fn update_library(
        &self,
        id: i64,
        name: Option<&str>,
        kind: Option<LibraryKind>,
    ) -> Result<()> {
        let c = self.c();
        if let Some(name) = name {
            c.execute(
                "UPDATE libraries SET name = ?2 WHERE id = ?1",
                params![id, name],
            )?;
        }
        if let Some(kind) = kind {
            let changed = c.execute(
                "UPDATE libraries SET kind = ?2 WHERE id = ?1 AND kind != ?2",
                params![id, kind.as_str()],
            )?;
            if changed > 0 {
                c.execute("UPDATE items SET mtime = 0 WHERE library_id = ?1", [id])?;
            }
        }
        Ok(())
    }

    pub fn delete_library(&self, id: i64) -> Result<()> {
        self.c()
            .execute("DELETE FROM libraries WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---- items ----

    pub fn known_files(&self, library_id: i64) -> Result<HashMap<String, KnownFile>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT path, id, size, mtime, info IS NOT NULL FROM items WHERE library_id = ?1",
        )?;
        let rows = st.query_map([library_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                KnownFile {
                    id: r.get(1)?,
                    size: r.get(2)?,
                    mtime: r.get(3)?,
                    probed: r.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Insert or update by path; returns the item id.
    pub fn upsert_item(&self, it: &ItemRow) -> Result<i64> {
        let info = it.info.as_ref().map(serde_json::to_string).transpose()?;
        let kind = match it.kind {
            MediaKind::Movie => "movie",
            MediaKind::Episode => "episode",
            MediaKind::Track => "track",
        };
        let c = self.c();
        c.execute(
            "INSERT INTO items(library_id, path, kind, title, year, show_title, season, episode, size, mtime, info, added_at, \
               artist, album, album_artist, track_no, disc) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) \
             ON CONFLICT(path) DO UPDATE SET library_id = excluded.library_id, kind = excluded.kind, title = excluded.title, \
               year = excluded.year, show_title = excluded.show_title, season = excluded.season, episode = excluded.episode, \
               size = excluded.size, mtime = excluded.mtime, info = excluded.info, artist = excluded.artist, \
               album = excluded.album, album_artist = excluded.album_artist, track_no = excluded.track_no, disc = excluded.disc",
            params![
                it.library_id, it.path, kind, it.title, it.year, it.show_title, it.season, it.episode, it.size, it.mtime,
                info, now(), it.artist, it.album, it.album_artist, it.track, it.disc
            ],
        )?;
        Ok(
            c.query_row("SELECT id FROM items WHERE path = ?1", [&it.path], |r| {
                r.get(0)
            })?,
        )
    }

    pub fn delete_items(&self, ids: &[i64]) -> Result<()> {
        let c = self.c();
        for id in ids {
            c.execute("DELETE FROM items WHERE id = ?1", [id])?;
        }
        Ok(())
    }

    pub fn set_thumbnail(&self, id: i64, has: bool) -> Result<()> {
        self.c().execute(
            "UPDATE items SET has_thumb = ?2 WHERE id = ?1",
            params![id, has],
        )?;
        Ok(())
    }

    pub fn set_optimized(
        &self,
        id: i64,
        opt: Option<(&Path, OptimizeProfile, i64, &MediaInfo)>,
    ) -> Result<()> {
        let c = self.c();
        match opt {
            Some((path, profile, size, info)) => c.execute(
                "UPDATE items SET optimized_path = ?2, optimized_profile = ?3, optimized_size = ?4, optimized_info = ?5 WHERE id = ?1",
                params![id, path.to_string_lossy(), profile.as_str(), size, serde_json::to_string(info)?],
            )?,
            None => c.execute(
                "UPDATE items SET optimized_path = NULL, optimized_profile = NULL, optimized_size = NULL, optimized_info = NULL WHERE id = ?1",
                [id],
            )?,
        };
        Ok(())
    }

    fn query_items(&self, where_sql: &str, p: impl rusqlite::Params) -> Result<Vec<MediaItem>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "SELECT {ITEM_COLUMNS} FROM {ITEM_FROM} {where_sql}"
        ))?;
        let rows = st.query_map(p, item_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn items(&self, library_id: i64) -> Result<Vec<MediaItem>> {
        self.query_items(
            "WHERE i.library_id = ?1 ORDER BY COALESCE(i.album_artist, i.show_title, i.title) COLLATE NOCASE, \
             i.album COLLATE NOCASE, i.disc, i.track_no, i.season, i.episode, i.year, i.title COLLATE NOCASE",
            [library_id],
        )
    }

    pub fn item(&self, id: i64) -> Result<Option<MediaItem>> {
        Ok(self
            .query_items("WHERE i.id = ?1", [id])?
            .into_iter()
            .next())
    }

    pub fn recently_added(&self, limit: i64) -> Result<Vec<MediaItem>> {
        // Music has its own views; songs would swamp this list.
        self.query_items(
            "WHERE i.kind != 'track' ORDER BY i.added_at DESC, i.id DESC LIMIT ?1",
            [limit],
        )
    }

    pub fn continue_watching(&self, limit: i64) -> Result<Vec<MediaItem>> {
        self.query_items(
            // Songs aren't "continued"; audiobooks are.
            "WHERE p.watched = 0 AND p.position > 30 AND (i.kind != 'track' OR i.library_id IN \
               (SELECT id FROM libraries WHERE kind = 'audiobooks')) ORDER BY p.updated_at DESC LIMIT ?1",
            [limit],
        )
    }

    pub fn search(&self, q: &str, limit: i64) -> Result<Vec<MediaItem>> {
        let like = format!("%{}%", q.replace(['%', '_'], ""));
        self.query_items(
            "WHERE i.title LIKE ?1 OR i.show_title LIKE ?1 OR i.artist LIKE ?1 OR i.album LIKE ?1 \
             OR i.album_artist LIKE ?1 ORDER BY i.title COLLATE NOCASE LIMIT ?2",
            params![like, limit],
        )
    }

    pub fn item_files(&self, id: i64) -> Result<Option<ItemFiles>> {
        Ok(self
            .c()
            .query_row(
                "SELECT path, info, optimized_path, optimized_profile, optimized_info, title FROM items WHERE id = ?1",
                [id],
                |r| {
                    let optimized = match (r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, json::<MediaInfo>(r.get(4)?)) {
                        (Some(p), Some(prof), Some(info)) => OptimizeProfile::parse(&prof).map(|pr| (PathBuf::from(p), pr, info)),
                        _ => None,
                    };
                    Ok(ItemFiles {
                        path: PathBuf::from(r.get::<_, String>(0)?),
                        info: json(r.get(1)?),
                        optimized,
                        title: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    // ---- progress ----

    pub fn set_progress(&self, id: i64, position: f64, watched: bool) -> Result<()> {
        self.c().execute(
            "INSERT INTO progress(item_id, position, watched, updated_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(item_id) DO UPDATE SET position = excluded.position, watched = excluded.watched, updated_at = excluded.updated_at",
            params![id, position, watched, now()],
        )?;
        Ok(())
    }

    pub fn set_track_prefs(&self, id: i64, prefs: &TrackPrefs) -> Result<()> {
        self.c().execute(
            "INSERT INTO track_prefs(item_id, subtitle, audio_track) VALUES (?1, ?2, ?3) \
             ON CONFLICT(item_id) DO UPDATE SET subtitle = excluded.subtitle, audio_track = excluded.audio_track",
            params![id, prefs.subtitle, prefs.audio_track],
        )?;
        Ok(())
    }

    // ---- jobs ----

    pub fn create_job(
        &self,
        kind: JobKind,
        title: &str,
        item_id: Option<i64>,
        library_id: Option<i64>,
    ) -> Result<Job> {
        let t = now();
        let id = {
            let c = self.c();
            c.execute(
                "INSERT INTO jobs(kind, status, title, item_id, library_id, created_at, updated_at) VALUES (?1, 'queued', ?2, ?3, ?4, ?5, ?5)",
                params![job_kind_str(kind), title, item_id, library_id, t],
            )?;
            c.last_insert_rowid()
        };
        self.job(id)?.context("job vanished")
    }

    pub fn update_job(
        &self,
        id: i64,
        st: JobStatus,
        progress: f32,
        message: Option<&str>,
    ) -> Result<Job> {
        self.c().execute(
            "UPDATE jobs SET status = ?2, progress = ?3, message = ?4, updated_at = ?5 WHERE id = ?1",
            params![id, status_str(st), progress as f64, message, now()],
        )?;
        self.job(id)?.context("job vanished")
    }

    pub fn job(&self, id: i64) -> Result<Option<Job>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1"),
                [id],
                job_from_row,
            )
            .optional()?)
    }

    pub fn jobs(&self, limit: i64) -> Result<Vec<Job>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "SELECT {JOB_COLUMNS} FROM jobs ORDER BY CASE status WHEN 'running' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END, id DESC LIMIT ?1"
        ))?;
        let rows = st.query_map([limit], job_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Is there an unfinished optimize job for this item?
    pub fn active_optimize_job(&self, item_id: i64) -> Result<Option<i64>> {
        Ok(self
            .c()
            .query_row(
                "SELECT id FROM jobs WHERE kind = 'optimize' AND item_id = ?1 AND status IN ('queued', 'running')",
                [item_id],
                |r| r.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let lib = db
            .create_library(&NewLibrary {
                name: "Movies".into(),
                path: "/m".into(),
                kind: LibraryKind::Movies,
            })
            .unwrap();
        let row = ItemRow {
            library_id: lib,
            path: "/m/a.mkv".into(),
            kind: MediaKind::Movie,
            title: "A".into(),
            year: Some(2001),
            show_title: None,
            season: None,
            episode: None,
            artist: None,
            album: None,
            album_artist: None,
            track: None,
            disc: None,
            size: 10,
            mtime: 1,
            info: Some(MediaInfo {
                container: "mkv".into(),
                ..Default::default()
            }),
        };
        let id = db.upsert_item(&row).unwrap();
        assert_eq!(db.upsert_item(&row).unwrap(), id, "upsert keeps the id");
        db.set_progress(id, 120.0, false).unwrap();
        let item = db.item(id).unwrap().unwrap();
        assert_eq!(item.file_name, "a.mkv");
        assert_eq!(item.progress.unwrap().position_secs, 120.0);
        assert_eq!(db.continue_watching(10).unwrap().len(), 1);

        assert_eq!(db.item(id).unwrap().unwrap().track_prefs, None);
        let prefs = TrackPrefs {
            subtitle: Some(-1),
            audio_track: Some(1),
        };
        db.set_track_prefs(id, &prefs).unwrap();
        db.set_track_prefs(id, &prefs).unwrap(); // upsert
        assert_eq!(db.item(id).unwrap().unwrap().track_prefs, Some(prefs));
        assert_eq!(db.libraries().unwrap()[0].item_count, 1);

        let job = db
            .create_job(JobKind::Optimize, "A", Some(id), None)
            .unwrap();
        assert_eq!(db.active_optimize_job(id).unwrap(), Some(job.id));
        db.update_job(job.id, JobStatus::Done, 1.0, None).unwrap();
        assert_eq!(db.active_optimize_job(id).unwrap(), None);

        db.delete_library(lib).unwrap();
        assert!(db.item(id).unwrap().is_none(), "cascade delete");
    }

    #[test]
    fn audio_items() {
        let db = Db::open_in_memory().unwrap();
        let mut ids = vec![];
        for (kind, path) in [(LibraryKind::Music, "/m"), (LibraryKind::Audiobooks, "/b")] {
            let lib = db
                .create_library(&NewLibrary {
                    name: path.into(),
                    path: path.into(),
                    kind,
                })
                .unwrap();
            let id = db
                .upsert_item(&ItemRow {
                    library_id: lib,
                    path: format!("{path}/a.mp3"),
                    kind: MediaKind::Track,
                    title: "T".into(),
                    year: None,
                    show_title: None,
                    season: None,
                    episode: None,
                    artist: Some("Artist".into()),
                    album: Some("Album".into()),
                    album_artist: Some("Album Artist".into()),
                    track: Some(4),
                    disc: Some(2),
                    size: 1,
                    mtime: 1,
                    info: None,
                })
                .unwrap();
            db.set_progress(id, 120.0, false).unwrap();
            ids.push(id);
        }
        let item = db.item(ids[0]).unwrap().unwrap();
        assert_eq!(
            (
                item.artist.as_deref(),
                item.album.as_deref(),
                item.album_artist.as_deref()
            ),
            (Some("Artist"), Some("Album"), Some("Album Artist"))
        );
        assert_eq!((item.track, item.disc), (Some(4), Some(2)));
        // Audiobooks are continued; songs aren't. Neither is "recently added".
        let cont: Vec<i64> = db
            .continue_watching(10)
            .unwrap()
            .iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(cont, vec![ids[1]]);
        assert!(db.recently_added(10).unwrap().is_empty());
        assert_eq!(db.search("album artist", 10).unwrap().len(), 2);
    }
}
