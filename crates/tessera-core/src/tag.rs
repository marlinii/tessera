//! Tag storage: object labels and user keywords (spec §6 Pass 2, §7.1 `tag`).
//!
//! Two sources share one table: `ai` tags come from the object-detection
//! pass (replaced wholesale per photo when the pass re-runs at a newer
//! version), `user` tags are the owner's own words (additive, never touched
//! by any pass). Both fold into full-text search, so "ladder" finds every
//! photo with a ladder: zero AI in the query path.

use serde::Serialize;

use crate::error::Result;
use crate::model::PhotoId;

/// Where a tag came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TagSource {
    /// The owner (or an agent the owner granted `tag_photos`).
    User,
    /// The object-detection pass.
    Ai,
}

impl TagSource {
    /// The stable string stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            TagSource::User => "user",
            TagSource::Ai => "ai",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "user" => TagSource::User,
            "ai" => TagSource::Ai,
            other => {
                return Err(crate::Error::InvalidData(format!(
                    "unknown tag source: {other}"
                )))
            }
        })
    }
}

/// One stored tag on a photo.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Tag {
    /// The tagged photo.
    pub photo_id: PhotoId,
    /// The tag text (stored lowercase).
    pub tag: String,
    /// Who put it there.
    pub source: TagSource,
    /// Detection confidence (`1.0` for user tags).
    pub confidence: f32,
}

/// An AI tag to store, produced by the object detector.
#[derive(Clone, PartialEq, Debug)]
pub struct NewTag {
    /// The label (stored lowercase).
    pub tag: String,
    /// Detection confidence in `0.0..=1.0`.
    pub confidence: f32,
}

/// A tag with how many photos carry it (the browse/overview view).
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct TagCount {
    /// The tag text.
    pub tag: String,
    /// Distinct photos carrying it (any source).
    pub photos: u64,
}

/// Storage for photo tags. Object scans are versioned per photo (like OCR):
/// an empty scan still completes, and bumping the pass version re-detects
/// over the whole library with no re-ingest.
pub trait TagStore {
    /// Record a completed object scan of `photo` at `pass_version`, replacing
    /// the photo's previous `ai` tags. User tags are never touched.
    fn replace_ai_tags(&self, photo: PhotoId, pass_version: i64, tags: &[NewTag]) -> Result<()>;

    /// Add (or refresh) a user tag on a photo.
    fn add_user_tag(&self, photo: PhotoId, tag: &str) -> Result<()>;

    /// Remove a user tag from a photo. AI tags are not user-removable:
    /// correcting the detector is a corrections-loop concern.
    fn remove_user_tag(&self, photo: PhotoId, tag: &str) -> Result<()>;

    /// A photo's tags, user tags first, then AI by descending confidence.
    fn tags_for(&self, photo: PhotoId) -> Result<Vec<Tag>>;

    /// Active photos never object-scanned (or scanned before `pass_version`),
    /// up to `limit`.
    fn photos_needing_objects(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>>;

    /// The number of those photos, counted without building the list.
    fn count_photos_needing_objects(&self, pass_version: i64) -> Result<u64>;

    /// The most common tags with photo counts, most-used first.
    fn tag_counts(&self, limit: usize) -> Result<Vec<TagCount>>;
}
