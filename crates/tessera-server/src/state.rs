//! Shared daemon state.

use std::sync::Arc;

use tokio::sync::broadcast;

use tessera_index::ThumbnailCache;
use tessera_store::SqliteStore;

use crate::events::ServerEvent;

/// State handed to every request handler. Cheap to clone (an `Arc`, a channel
/// handle, and a small cache handle).
#[derive(Clone)]
pub struct AppState {
    /// The library store. Blocking DB calls are offloaded via `spawn_blocking`.
    pub store: Arc<SqliteStore>,
    /// Broadcast channel carrying live server events (scan progress, etc.).
    pub events: broadcast::Sender<ServerEvent>,
    /// On-disk thumbnail cache for grid previews.
    pub thumbs: ThumbnailCache,
}

impl AppState {
    /// Build state around a store and thumbnail cache, creating the event channel.
    pub fn new(store: Arc<SqliteStore>, thumbs: ThumbnailCache) -> Self {
        let (events, _rx) = broadcast::channel(1024);
        Self {
            store,
            events,
            thumbs,
        }
    }
}
