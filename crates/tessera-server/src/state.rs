//! Shared daemon state.

use std::sync::Arc;

use tokio::sync::broadcast;

use tessera_ai::{Captioner, Embedder, OcrReader};
use tessera_index::ThumbnailCache;
use tessera_store::SqliteStore;

use crate::events::ServerEvent;

/// State handed to every request handler. Cheap to clone (`Arc`s, a channel
/// handle, and a small cache handle).
#[derive(Clone)]
pub struct AppState {
    /// The library store. Blocking DB calls are offloaded via `spawn_blocking`.
    pub store: Arc<SqliteStore>,
    /// Broadcast channel carrying live server events (scan progress, etc.).
    pub events: broadcast::Sender<ServerEvent>,
    /// On-disk thumbnail cache for grid previews.
    pub thumbs: ThumbnailCache,
    /// The embedder backing semantic search (a mock by default; CLIP with the
    /// `clip` feature).
    pub embedder: Arc<dyn Embedder + Send + Sync>,
    /// The captioner backing the VLM pass (a mock by default; Moondream with
    /// the `moondream` feature).
    pub captioner: Arc<dyn Captioner + Send + Sync>,
    /// The text reader backing the OCR pass (a mock by default; ocrs with the
    /// `ocr` feature).
    pub ocr: Arc<dyn OcrReader + Send + Sync>,
}

impl AppState {
    /// Build state around a store, thumbnail cache, and the AI providers;
    /// creates the event broadcast channel.
    pub fn new(
        store: Arc<SqliteStore>,
        thumbs: ThumbnailCache,
        embedder: Arc<dyn Embedder + Send + Sync>,
        captioner: Arc<dyn Captioner + Send + Sync>,
        ocr: Arc<dyn OcrReader + Send + Sync>,
    ) -> Self {
        let (events, _rx) = broadcast::channel(1024);
        Self {
            store,
            events,
            thumbs,
            embedder,
            captioner,
            ocr,
        }
    }
}
