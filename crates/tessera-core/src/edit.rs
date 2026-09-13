//! Derivation — the record that an image in the library was made from
//! another one (spec §8.3 `commit_edit`, and the provenance §14.1 builds on).
//!
//! Tessera never modifies an original: an edit produces a **new** file, and
//! this is the row that says where it came from and who asked for it. That
//! matters twice over. The owner can always find the untouched frame behind
//! an edited one; and an image that was composed rather than captured is
//! permanently marked as such, so the library can never quietly present a
//! made thing as a photographed one.

use serde::Serialize;

use crate::error::Result;
use crate::model::{PhotoId, Timestamp};

/// One derived image and where it came from.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Derivation {
    /// The derived photo.
    pub photo_id: PhotoId,
    /// The original it was made from — still in the library, untouched.
    pub source_id: PhotoId,
    /// What was done, as the JSON op list the editor was given.
    pub ops_json: String,
    /// Who asked: an agent's name, or `"owner"`.
    pub created_by: String,
    /// When the derived image was committed.
    pub created_at: Timestamp,
}

/// Storage for derivation records.
pub trait EditStore {
    /// Record that `photo` was derived from `source`.
    fn record_derivation(
        &self,
        photo: PhotoId,
        source: PhotoId,
        ops_json: &str,
        created_by: &str,
    ) -> Result<()>;

    /// Where a photo came from, if it was derived rather than captured.
    fn derivation_of(&self, photo: PhotoId) -> Result<Option<Derivation>>;

    /// Everything made from a photo, oldest first.
    fn derivatives_of(&self, source: PhotoId) -> Result<Vec<Derivation>>;
}
