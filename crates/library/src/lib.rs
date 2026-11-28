//! The media library: SQLite storage, file name parsing and folder scanning.

pub mod db;
pub mod migrations;
pub mod names;
pub mod portrait;
pub mod scan;

pub use db::Db;
pub use scan::{ScanReport, scan_library};

/// A Windows path without the `\\?\` prefix that `canonicalize()` adds
/// (`\\?\C:\x` → `C:\x`, `\\?\UNC\host\share` → `\\host\share`), for
/// storing and showing. Rust adds the prefix back itself where a path needs
/// it (very long paths). Other paths are returned unchanged.
pub fn plain_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.as_bytes().get(1) == Some(&b':')
                && rest.as_bytes()[0].is_ascii_alphabetic() =>
        {
            rest.to_string()
        }
        _ => path.to_string(),
    }
}

#[cfg(test)]
#[test]
fn plain_paths() {
    assert_eq!(plain_path(r"\\?\F:\Movies"), r"F:\Movies");
    assert_eq!(plain_path(r"\\?\UNC\nas\media\x"), r"\\nas\media\x");
    assert_eq!(plain_path(r"F:\Movies"), r"F:\Movies");
    assert_eq!(plain_path("/Volumes/Media"), "/Volumes/Media");
    // Device paths and the like keep their prefix.
    assert_eq!(plain_path(r"\\?\Volume{abc}\x"), r"\\?\Volume{abc}\x");
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}
