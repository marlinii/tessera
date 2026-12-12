//! Caption storage: the VLM narrative layer (spec §6 Pass 3, §7.1 `caption`).
//!
//! Like [`crate::vector`], this trait is deliberately AI-free: it stores plain
//! text produced by `tessera-ai` (the Pro tier). Captions are namespaced by
//! `model` and versioned by `pass_version`, so a library first captioned on a
//! weak floor model can be re-run on a stronger one with **no re-ingest**:
//! adoption and quality are a time axis, not a fixed tradeoff (spec §6 Pass 3).

use serde::Serialize;

use crate::error::Result;
use crate::model::{PhotoId, Timestamp};

/// A stored photo description produced by a captioning model.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Caption {
    /// The captioned photo.
    pub photo_id: PhotoId,
    /// The model that produced this caption (e.g. `"moondream2-q4_0"`).
    pub model: String,
    /// The caption pass revision; bumping it marks captions stale for re-run.
    pub pass_version: i64,
    /// The description text.
    pub text: String,
    /// When the caption was written.
    pub created_at: Timestamp,
}

/// Storage for per-photo, per-model captions. Implementations index caption
/// text for full-text search, so descriptions are keyword-searchable.
pub trait CaptionStore {
    /// Upsert a photo's caption for `model` at `pass_version`.
    fn put_caption(&self, photo: PhotoId, model: &str, pass_version: i64, text: &str)
        -> Result<()>;

    /// A photo's caption for `model`, if present.
    fn get_caption(&self, photo: PhotoId, model: &str) -> Result<Option<Caption>>;

    /// All captions stored for a photo (one per model).
    fn captions_for(&self, photo: PhotoId) -> Result<Vec<Caption>>;

    /// Active photos whose `model` caption is missing or older than
    /// `pass_version`, up to `limit` (the caption pass's work list).
    fn photos_needing_caption(
        &self,
        model: &str,
        pass_version: i64,
        limit: usize,
    ) -> Result<Vec<PhotoId>>;

    /// The number of those photos, counted without building the list.
    fn count_photos_needing_caption(&self, model: &str, pass_version: i64) -> Result<u64>;

    /// Number of stored captions for `model`.
    fn caption_count(&self, model: &str) -> Result<u64>;
}
