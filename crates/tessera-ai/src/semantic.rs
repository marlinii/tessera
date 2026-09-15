//! The semantic index: embed photos into the vector store, and answer text queries.

use tessera_core::{PhotoId, PhotoStore, Result, VectorStore};

use crate::embedder::Embedder;

/// Ties an [`Embedder`] to a store that is both a [`PhotoStore`] and a
/// [`VectorStore`]: it embeds photos (the CLIP pass) and answers semantic queries.
/// `E` may be a trait object (`dyn Embedder`), so the daemon can hold a boxed
/// embedder chosen at runtime.
pub struct SemanticIndex<'a, E: ?Sized, S> {
    embedder: &'a E,
    store: &'a S,
}

impl<'a, E, S> SemanticIndex<'a, E, S>
where
    E: Embedder + ?Sized,
    S: PhotoStore + VectorStore,
{
    /// Create an index over `embedder` and `store`.
    pub fn new(embedder: &'a E, store: &'a S) -> Self {
        Self { embedder, store }
    }

    /// Embed up to `batch` photos that lack this model's embedding; returns how
    /// many were embedded. Files that can't be decoded are skipped.
    pub fn index_pending(&self, batch: usize) -> Result<usize> {
        let model = self.embedder.model_id();
        let ids = self.store.photos_without_embedding(model, batch)?;
        let mut embedded = 0;
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            if let Ok(image) = tessera_index::decode::open(std::path::Path::new(&photo.file_path)) {
                let vector = self.embedder.embed_image(&image)?;
                self.store.put_embedding(id, model, &vector)?;
                embedded += 1;
            }
        }
        Ok(embedded)
    }

    /// Photos still lacking this model's embedding — the pass's work list, so
    /// a scheduler can see how much is left without doing any of it.
    pub fn pending(&self) -> Result<Vec<PhotoId>> {
        self.store
            .photos_without_embedding(self.embedder.model_id(), usize::MAX)
    }

    /// Semantic search: embed `query` and return the nearest photo ids, best first.
    pub fn search(&self, query: &str, k: usize) -> Result<Vec<PhotoId>> {
        let vector = self.embedder.embed_text(query)?;
        let hits = self.store.nearest(self.embedder.model_id(), &vector, k)?;
        Ok(hits.into_iter().map(|h| h.photo_id).collect())
    }
}
