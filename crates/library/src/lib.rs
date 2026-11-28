//! The media library: SQLite storage, file name parsing and folder scanning.

pub mod db;
pub mod migrations;
pub mod names;
pub mod scan;

pub use db::Db;
pub use scan::{ScanReport, scan_library};

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}
