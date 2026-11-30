//! Database schema migrations.
//!
//! The schema version is SQLite's `PRAGMA user_version`: the number of
//! entries of [`MIGRATIONS`] applied so far. On open, every migration past it
//! runs in order, each in its own transaction together with the version bump,
//! so a migration either applies completely or not at all; if one fails, the
//! next start resumes from it.
//!
//! A database with a version above [`latest`] was written by a newer
//! Reelhouse; it is refused rather than used (an older build could misread or
//! damage it). Before migrating a database that has data, a copy is saved
//! next to it as `<file>.backup-v<old version>`.
//!
//! # Adding a migration
//!
//! Append to [`MIGRATIONS`]; never edit, reorder or remove one that has been
//! released (installed databases have already run it). A migration is SQL, or
//! a function for changes SQL alone can't express. Foreign keys are off while
//! migrations run, so a table can be rebuilt the usual SQLite way (create the
//! new table, copy, drop the old, rename); any foreign key left broken fails
//! the migration. Add a test that upgrades a database of the previous version.

use std::path::Path;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, TransactionBehavior};

pub(crate) struct Migration {
    /// Short description, for logs and errors.
    pub name: &'static str,
    pub step: Step,
}

pub(crate) enum Step {
    Sql(&'static str),
    Code(fn(&Connection) -> Result<()>),
}

/// Every schema change, oldest first. Version N = the first N applied.
pub(crate) const MIGRATIONS: &[Migration] = &[
    Migration {
        name: "baseline schema",
        step: Step::Code(baseline),
    },
    Migration {
        name: "Windows paths without the \\\\?\\ prefix",
        step: Step::Code(plain_windows_paths),
    },
    Migration {
        name: "online metadata (TMDB, MusicBrainz, Open Library)",
        step: Step::Sql(METADATA),
    },
    Migration {
        name: "subtitles remembered per show",
        step: Step::Sql(SHOW_SUBTITLES),
    },
];

/// Version 4: the subtitles last chosen for an episode of a show, so the
/// show's other episodes start with the same kind (`ShowSubtitlePref`).
const SHOW_SUBTITLES: &str = r#"
CREATE TABLE show_subtitle_prefs (
    library_id INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    show_title TEXT NOT NULL,
    off        INTEGER NOT NULL,
    language   TEXT,
    forced     INTEGER NOT NULL,
    title      TEXT,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (library_id, show_title)
);
"#;

/// Version 3: details and pictures looked up online (TMDB, MusicBrainz, Open
/// Library). `data` is the JSON of `ItemMeta` / `GroupMeta`, so new fields
/// need no migration. `status`: `matched`, or `not_found` (retried after a
/// while, or when what is searched for changes).
const METADATA: &str = r#"
CREATE TABLE item_meta (
    item_id    INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
    status     TEXT NOT NULL,
    -- What was searched for: a renamed file is matched again.
    query      TEXT NOT NULL,
    data       TEXT,
    fetched_at INTEGER NOT NULL
);

-- Shows (kind 'show', name = show title) and albums / books (kind 'album',
-- name = album artist, U+001F, album), as named by their files.
CREATE TABLE group_meta (
    id         INTEGER PRIMARY KEY,
    library_id INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    name       TEXT NOT NULL,
    status     TEXT NOT NULL,
    data       TEXT,
    fetched_at INTEGER NOT NULL,
    UNIQUE (library_id, kind, name)
);
"#;

/// The schema version this build writes.
pub fn latest() -> u32 {
    MIGRATIONS.len() as u32
}

/// Bring the database up to [`latest`]. `backup`: where to save a copy first
/// (`None` for in-memory databases).
pub(crate) fn run(conn: &mut Connection, backup: Option<&Path>) -> Result<()> {
    run_migrations(conn, MIGRATIONS, backup)
}

fn run_migrations(
    conn: &mut Connection,
    migrations: &[Migration],
    backup: Option<&Path>,
) -> Result<()> {
    let latest = migrations.len() as u32;
    let current = version(conn)?;
    check_not_newer(current, latest)?;
    if current == latest {
        return Ok(());
    }
    if let Some(path) = backup
        && has_tables(conn)?
    {
        save_backup(conn, path, current)?;
    }

    // Foreign keys can only be switched outside a transaction. Off, so a
    // migration can rebuild a table that others reference; each migration
    // checks them itself before committing.
    conn.pragma_update(None, "foreign_keys", false)?;
    let result = apply(conn, migrations);
    conn.pragma_update(None, "foreign_keys", true)?;
    result
}

fn apply(conn: &mut Connection, migrations: &[Migration]) -> Result<()> {
    let latest = migrations.len() as u32;
    for (i, m) in migrations.iter().enumerate() {
        let target = i as u32 + 1;
        // IMMEDIATE: take the write lock before reading the version, so two
        // servers starting at once can't both apply the same migration.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = version(&tx)?;
        check_not_newer(current, latest)?;
        if current >= target {
            continue;
        }
        match &m.step {
            Step::Sql(sql) => tx.execute_batch(sql).map_err(anyhow::Error::from),
            Step::Code(f) => f(&tx),
        }
        .with_context(|| format!("database migration {target} ({}) failed", m.name))?;
        let broken = foreign_key_violations(&tx)?;
        if !broken.is_empty() {
            bail!(
                "database migration {target} ({}) left broken references in: {}",
                m.name,
                broken.join(", ")
            );
        }
        tx.pragma_update(None, "user_version", target)?;
        tx.commit()?;
        tracing::info!("database migrated to version {target} ({})", m.name);
    }
    Ok(())
}

fn version(conn: &Connection) -> Result<u32> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

fn check_not_newer(current: u32, latest: u32) -> Result<()> {
    if current > latest {
        bail!(
            "the database was last used by a newer version of Reelhouse (schema version {current}; \
             this version supports up to {latest}). Install the newer version again."
        );
    }
    Ok(())
}

fn has_tables(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table')",
        [],
        |r| r.get(0),
    )?)
}

/// Copy the database to `<path>.backup-v<version>`, replacing an older copy
/// of the same version.
fn save_backup(conn: &Connection, path: &Path, version: u32) -> Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".backup-v{version}"));
    let dest = std::path::PathBuf::from(name);
    match std::fs::remove_file(&dest) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("replacing {}", dest.display()));
        }
        _ => {}
    }
    conn.execute("VACUUM INTO ?1", [dest.to_string_lossy()])
        .with_context(|| format!("backing up the database to {}", dest.display()))?;
    tracing::info!("database backed up to {}", dest.display());
    Ok(())
}

/// Tables with rows that reference a missing row.
fn foreign_key_violations(conn: &Connection) -> Result<Vec<String>> {
    let mut tables: Vec<String> = conn
        .prepare("SELECT DISTINCT \"table\" FROM pragma_foreign_key_check")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    tables.sort();
    Ok(tables)
}

// ---- migrations ----

/// Version 1: the schema as of the first versioned release. Databases from
/// before versioning (version 0) already have some or all of it, so this only
/// creates what's missing, including the music columns that were added to
/// `items` later.
fn baseline(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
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
    added_at          INTEGER NOT NULL,
    artist            TEXT,
    album             TEXT,
    album_artist      TEXT,
    track_no          INTEGER,
    disc              INTEGER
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
"#,
    )?;

    // Added for Music and Audiobooks libraries, before versioning.
    let existing = columns(conn, "items")?;
    for (name, ty) in [
        ("artist", "TEXT"),
        ("album", "TEXT"),
        ("album_artist", "TEXT"),
        ("track_no", "INTEGER"),
        ("disc", "INTEGER"),
    ] {
        if !existing.iter().any(|c| c == name) {
            conn.execute_batch(&format!("ALTER TABLE items ADD COLUMN {name} {ty}"))
                .with_context(|| format!("adding column items.{name}"))?;
        }
    }
    Ok(())
}

/// Version 2: libraries added on Windows were stored as `\\?\F:\Movies`
/// (from `canonicalize()`), and their files under the same prefix. Store the
/// plain form instead, for libraries and items alike, so they keep matching
/// what the scanner finds (and progress stays with its file).
fn plain_windows_paths(conn: &Connection) -> Result<()> {
    for table in ["libraries", "items"] {
        let rows: Vec<(i64, String)> = conn
            .prepare(&format!(
                r"SELECT id, path FROM {table} WHERE path LIKE '\\?\%'"
            ))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut update = conn.prepare(&format!(
            "UPDATE OR IGNORE {table} SET path = ?1 WHERE id = ?2"
        ))?;
        for (id, path) in rows {
            let plain = crate::plain_path(&path);
            if plain != path {
                update.execute(rusqlite::params![plain, id])?;
            }
        }
    }
    Ok(())
}

fn columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    Ok(conn
        .prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        Connection::open_in_memory().unwrap()
    }

    fn tables(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// A scratch directory under the system temp dir, removed on drop.
    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "reelhouse-migrations-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn fresh_database_gets_the_latest_schema() {
        let mut conn = memory();
        run(&mut conn, None).unwrap();
        assert_eq!(version(&conn).unwrap(), latest());
        assert_eq!(
            tables(&conn),
            [
                "group_meta",
                "item_meta",
                "items",
                "jobs",
                "libraries",
                "progress",
                "settings",
                "show_subtitle_prefs",
                "track_prefs"
            ]
        );
        let cols = columns(&conn, "items").unwrap();
        for c in ["artist", "album", "album_artist", "track_no", "disc"] {
            assert!(cols.iter().any(|x| x == c), "items.{c}");
        }
        // Foreign keys are back on afterwards.
        let fk: bool = conn
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .unwrap();
        assert!(fk);
    }

    #[test]
    fn running_again_is_a_no_op() {
        let mut conn = memory();
        run(&mut conn, None).unwrap();
        conn.execute("INSERT INTO settings VALUES ('k', 'v')", [])
            .unwrap();
        run(&mut conn, None).unwrap();
        assert_eq!(version(&conn).unwrap(), latest());
        let v: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, "v");
    }

    /// A database from before versioning and before music libraries.
    #[test]
    fn upgrades_an_unversioned_database() {
        let mut conn = memory();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE libraries (id INTEGER PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL, kind TEXT NOT NULL);
             CREATE TABLE items (
                 id INTEGER PRIMARY KEY,
                 library_id INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
                 path TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, title TEXT NOT NULL, year INTEGER,
                 show_title TEXT, season INTEGER, episode INTEGER, size INTEGER NOT NULL,
                 mtime INTEGER NOT NULL, info TEXT, has_thumb INTEGER NOT NULL DEFAULT 0,
                 optimized_path TEXT, optimized_profile TEXT, optimized_size INTEGER,
                 optimized_info TEXT, added_at INTEGER NOT NULL);
             INSERT INTO settings VALUES ('server_id', 'abc');
             INSERT INTO libraries VALUES (1, 'Movies', '/m', 'movies');
             INSERT INTO items (id, library_id, path, kind, title, size, mtime, added_at)
                 VALUES (7, 1, '/m/a.mkv', 'movie', 'A', 1, 2, 3);",
        )
        .unwrap();
        assert_eq!(version(&conn).unwrap(), 0);

        run(&mut conn, None).unwrap();

        assert_eq!(version(&conn).unwrap(), latest());
        assert!(
            columns(&conn, "items")
                .unwrap()
                .iter()
                .any(|c| c == "album")
        );
        assert!(tables(&conn).iter().any(|t| t == "track_prefs"));
        let (title, album): (String, Option<String>) = conn
            .query_row("SELECT title, album FROM items WHERE id = 7", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((title.as_str(), album), ("A", None));
        let id: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'server_id'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(id, "abc");
    }

    #[test]
    fn strips_the_windows_verbatim_prefix_from_stored_paths() {
        let mut conn = memory();
        // A version 1 database with a library added on Windows.
        run_migrations(&mut conn, &MIGRATIONS[..1], None).unwrap();
        conn.execute_batch(
            r"INSERT INTO libraries VALUES (1, 'Movies', '\\?\F:\Movies', 'movies');
              INSERT INTO libraries VALUES (2, 'Share', '\\?\UNC\nas\media', 'movies');
              INSERT INTO libraries VALUES (3, 'Mac', '/Volumes/Media', 'movies');
              INSERT INTO items (id, library_id, path, kind, title, size, mtime, added_at)
                  VALUES (1, 1, '\\?\F:\Movies\A.mkv', 'movie', 'A', 1, 2, 3);
              INSERT INTO progress VALUES (1, 42.0, 0, 5);",
        )
        .unwrap();

        run(&mut conn, None).unwrap();

        let paths: Vec<String> = conn
            .prepare("SELECT path FROM libraries ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(paths, [r"F:\Movies", r"\\nas\media", "/Volumes/Media"]);
        let (path, pos): (String, f64) = conn
            .query_row(
                "SELECT i.path, p.position FROM items i JOIN progress p ON p.item_id = i.id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((path.as_str(), pos), (r"F:\Movies\A.mkv", 42.0));
    }

    #[test]
    fn adds_metadata_tables_to_a_version_2_database() {
        let mut conn = memory();
        run_migrations(&mut conn, &MIGRATIONS[..2], None).unwrap();
        conn.execute_batch(
            "INSERT INTO libraries VALUES (1, 'Movies', '/m', 'movies');
             INSERT INTO items (id, library_id, path, kind, title, size, mtime, added_at)
                 VALUES (1, 1, '/m/A.mkv', 'movie', 'A', 1, 2, 3);",
        )
        .unwrap();

        run(&mut conn, None).unwrap();

        conn.execute_batch(
            "INSERT INTO item_meta VALUES (1, 'matched', 'A', '{}', 5);
             INSERT INTO group_meta (library_id, kind, name, status, fetched_at) VALUES (1, 'show', 'S', 'not_found', 5);",
        )
        .unwrap();
        // Rows go with their item / library.
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        conn.execute("DELETE FROM libraries", []).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM item_meta) + (SELECT COUNT(*) FROM group_meta)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn adds_show_subtitle_prefs_to_a_version_3_database() {
        let mut conn = memory();
        run_migrations(&mut conn, &MIGRATIONS[..3], None).unwrap();
        conn.execute_batch("INSERT INTO libraries VALUES (1, 'TV', '/tv', 'shows');")
            .unwrap();

        run(&mut conn, None).unwrap();

        conn.execute_batch(
            "INSERT INTO show_subtitle_prefs VALUES (1, 'Homeland', 0, 'eng', 0, NULL, 5);",
        )
        .unwrap();
        // Rows go with their library.
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        conn.execute("DELETE FROM libraries", []).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM show_subtitle_prefs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn refuses_a_newer_database() {
        let mut conn = memory();
        conn.pragma_update(None, "user_version", latest() + 1)
            .unwrap();
        let err = run(&mut conn, None).unwrap_err().to_string();
        assert!(err.contains("newer version"), "{err}");
        assert_eq!(version(&conn).unwrap(), latest() + 1);
        assert!(tables(&conn).is_empty());
    }

    #[test]
    fn a_failed_migration_rolls_back_and_resumes_later() {
        let ok = Migration {
            name: "one",
            step: Step::Sql("CREATE TABLE a (x)"),
        };
        let bad = Migration {
            name: "two",
            step: Step::Sql("CREATE TABLE b (x); INSERT INTO nope VALUES (1);"),
        };
        let mut conn = memory();
        let err = run_migrations(&mut conn, &[ok, bad], None).unwrap_err();
        assert!(format!("{err:#}").contains("migration 2 (two)"), "{err:#}");
        // The first stays applied; the second left nothing behind.
        assert_eq!(version(&conn).unwrap(), 1);
        assert_eq!(tables(&conn), ["a"]);

        let ok = Migration {
            name: "one",
            step: Step::Sql("CREATE TABLE a (x)"),
        };
        let fixed = Migration {
            name: "two",
            step: Step::Sql("CREATE TABLE b (x)"),
        };
        run_migrations(&mut conn, &[ok, fixed], None).unwrap();
        assert_eq!(version(&conn).unwrap(), 2);
        assert_eq!(tables(&conn), ["a", "b"]);
    }

    #[test]
    fn broken_foreign_keys_fail_the_migration() {
        let parent = Migration {
            name: "tables",
            step: Step::Sql(
                "CREATE TABLE p (id INTEGER PRIMARY KEY);
                 CREATE TABLE c (p_id INTEGER REFERENCES p(id));",
            ),
        };
        let orphan = Migration {
            name: "orphan",
            step: Step::Sql("INSERT INTO c VALUES (42)"),
        };
        let mut conn = memory();
        let err = run_migrations(&mut conn, &[parent, orphan], None).unwrap_err();
        assert!(err.to_string().contains("broken references in: c"), "{err}");
        assert_eq!(version(&conn).unwrap(), 1);
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM c", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn rebuilding_a_referenced_table_works() {
        let create = Migration {
            name: "tables",
            step: Step::Sql(
                "CREATE TABLE p (id INTEGER PRIMARY KEY, junk TEXT);
                 CREATE TABLE c (p_id INTEGER REFERENCES p(id) ON DELETE CASCADE);
                 INSERT INTO p VALUES (1, 'x');
                 INSERT INTO c VALUES (1);",
            ),
        };
        // Drop a column the classic way; with foreign keys on, DROP TABLE p
        // would cascade-delete c's rows.
        let rebuild = Migration {
            name: "rebuild p",
            step: Step::Sql(
                "CREATE TABLE p_new (id INTEGER PRIMARY KEY);
                 INSERT INTO p_new SELECT id FROM p;
                 DROP TABLE p;
                 ALTER TABLE p_new RENAME TO p;",
            ),
        };
        let mut conn = memory();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        run_migrations(&mut conn, &[create, rebuild], None).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM c", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn backs_up_before_migrating_existing_data() {
        let dir = TempDir::new("backup");
        let path = dir.0.join("reelhouse.db");
        let backup = dir.0.join("reelhouse.db.backup-v0");

        // A new, empty database: nothing to back up.
        let mut conn = Connection::open(&path).unwrap();
        run(&mut conn, Some(&path)).unwrap();
        assert!(!backup.exists());
        drop(conn);

        // An unversioned database with data.
        std::fs::remove_file(&path).unwrap();
        let mut conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO settings VALUES ('server_name', 'Den');",
        )
        .unwrap();
        run(&mut conn, Some(&path)).unwrap();
        assert_eq!(version(&conn).unwrap(), latest());
        drop(conn);

        let old = Connection::open(&backup).unwrap();
        assert_eq!(version(&old).unwrap(), 0);
        assert_eq!(tables(&old), ["settings"]);
        let name: String = old
            .query_row("SELECT value FROM settings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "Den");
    }
}
