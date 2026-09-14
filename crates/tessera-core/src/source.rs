//! Watched folders — the places the owner pointed Tessera at (spec §5.1).
//!
//! A photo hub that only changes when you ask it to is a script with a GUI.
//! These are the folders the daemon keeps an eye on, so a photo that lands on
//! disk becomes part of the library on its own.
//!
//! What this deliberately is *not*: a claim on those folders. Tessera reads
//! them, and writes nothing into them — the owner's directory tree stays
//! arranged the way the owner arranged it.

use serde::Serialize;

use crate::error::Result;
use crate::model::Timestamp;

/// A folder the library watches.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct SourceFolder {
    /// Absolute path to the folder.
    pub path: String,
    /// When the owner added it.
    pub added_at: Timestamp,
    /// When it was last walked in full.
    pub last_scanned_at: Option<Timestamp>,
}

/// Storage for the watched-folder list.
pub trait SourceStore {
    /// Watch a folder (idempotent — re-adding keeps the original `added_at`).
    fn add_source(&self, path: &str) -> Result<()>;

    /// Stop watching a folder. `false` if it was not watched.
    ///
    /// Photos already imported from it stay in the library: forgetting where
    /// something came from is not the same as deleting it.
    fn remove_source(&self, path: &str) -> Result<bool>;

    /// Every watched folder, in the order they were added.
    fn list_sources(&self) -> Result<Vec<SourceFolder>>;

    /// Record that a folder has just been walked in full.
    fn mark_scanned(&self, path: &str) -> Result<()>;
}
