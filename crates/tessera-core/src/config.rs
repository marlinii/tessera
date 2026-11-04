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

/// Where a library lives when nobody says: `$TESSERA_DATA`, else
/// `$XDG_DATA_HOME/tessera`, else `~/.local/share/tessera`.
///
/// Never the current directory. A library created wherever the program
/// happened to be started from is a library the owner cannot find again —
/// and a second one the next time it is started from somewhere else.
pub fn default_data_dir() -> PathBuf {
    data_dir_from(|k| std::env::var_os(k))
}

/// Make the library's data directory, readable only by this user: it holds
/// the database, whose face templates are its owner's alone (Design Law
/// 7). One that already exists and that others could read is closed to
/// them too — it is Tessera's own directory, not one the owner shares.
pub fn create_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let mode = std::fs::metadata(dir)?.permissions().mode();
        if mode & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode & 0o700))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

fn data_dir_from(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> PathBuf {
    let set = |k: &str| var(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = set("TESSERA_DATA") {
        return dir;
    }
    if let Some(dir) = set("XDG_DATA_HOME") {
        return dir.join("tessera");
    }
    match set("HOME") {
        Some(home) => home.join(".local/share/tessera"),
        None => PathBuf::from("tessera-data"),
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

    #[test]
    fn the_default_library_is_never_the_current_directory() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(name, _)| *name == k)
                    .map(|(_, v)| std::ffi::OsString::from(v))
            }
        };
        assert_eq!(
            data_dir_from(env(&[("TESSERA_DATA", "/srv/t"), ("HOME", "/home/m")])),
            PathBuf::from("/srv/t")
        );
        assert_eq!(
            data_dir_from(env(&[("XDG_DATA_HOME", "/x"), ("HOME", "/home/m")])),
            PathBuf::from("/x/tessera")
        );
        assert_eq!(
            data_dir_from(env(&[("TESSERA_DATA", ""), ("HOME", "/home/m")])),
            PathBuf::from("/home/m/.local/share/tessera")
        );
    }
}
