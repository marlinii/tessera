//! Runtime configuration for a Tessera hub.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Configuration for a hub. Deliberately minimal for Phase 1; networking, sync,
/// and AI settings arrive in later phases.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Config {
    /// Directory holding Tessera's own derived data (database, thumbnails, caches).
    pub data_dir: PathBuf,
    /// Path to the SQLite database file.
    pub db_path: PathBuf,
    /// Source directories watched for photos (read-only; files are never modified).
    pub watch_dirs: Vec<PathBuf>,
}

impl Config {
    /// Build a config rooted at `data_dir`, with the database at `data_dir/tessera.db`.
    pub fn with_data_dir(data_dir: impl AsRef<Path>) -> Self {
        let data_dir = data_dir.as_ref().to_path_buf();
        let db_path = data_dir.join("tessera.db");
        Self {
            data_dir,
            db_path,
            watch_dirs: Vec::new(),
        }
    }

    /// Add a watch directory (builder-style).
    pub fn watch(mut self, dir: impl AsRef<Path>) -> Self {
        self.watch_dirs.push(dir.as_ref().to_path_buf());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_places_db_under_data_dir() {
        let cfg = Config::with_data_dir("/var/tessera").watch("/home/marlin/Photos");
        assert_eq!(cfg.db_path, PathBuf::from("/var/tessera/tessera.db"));
        assert_eq!(cfg.watch_dirs, vec![PathBuf::from("/home/marlin/Photos")]);
    }
}
