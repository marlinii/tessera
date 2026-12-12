//! Vector storage and nearest-neighbor search for embeddings.
//!
//! This trait is deliberately AI-free: it stores plain `f32` vectors and does
//! cosine math. The vectors themselves are produced by `tessera-ai` (the Pro
//! tier); keeping their storage here preserves the free/paid seam (spec §4, §6.1).

use crate::error::Result;
use crate::model::PhotoId;

/// A nearest-neighbor search hit: a photo and its cosine similarity to the query
/// (higher is closer, in `-1.0..=1.0`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VectorHit {
    /// The matched photo.
    pub photo_id: PhotoId,
    /// Cosine similarity to the query vector.
    pub score: f32,
}

/// Storage and cosine nearest-neighbor search for embedding vectors. Vectors are
/// namespaced by `model` so several embedding models can coexist.
pub trait VectorStore {
    /// Upsert a photo's embedding for `model`.
    fn put_embedding(&self, photo: PhotoId, model: &str, vector: &[f32]) -> Result<()>;

    /// Whether a photo already has an embedding for `model`.
    fn has_embedding(&self, photo: PhotoId, model: &str) -> Result<bool>;

    /// Active photos lacking an embedding for `model`, up to `limit` (the embed pass's work list).
    fn photos_without_embedding(&self, model: &str, limit: usize) -> Result<Vec<PhotoId>>;

    /// The number of those photos, counted without building the list.
    fn count_photos_without_embedding(&self, model: &str) -> Result<u64>;

    /// The `k` photos whose `model` embedding is most cosine-similar to `query`, best first.
    fn nearest(&self, model: &str, query: &[f32], k: usize) -> Result<Vec<VectorHit>>;

    /// A photo's stored embedding for `model`, if present (find-similar's seed).
    fn get_embedding(&self, photo: PhotoId, model: &str) -> Result<Option<Vec<f32>>>;

    /// The distinct embedding models present, most-populated first.
    fn embedding_models(&self) -> Result<Vec<String>>;

    /// Number of stored embeddings for `model`.
    fn embedding_count(&self, model: &str) -> Result<u64>;
}
