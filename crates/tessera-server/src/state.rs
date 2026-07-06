//! Shared daemon state.

use std::sync::Arc;

use tokio::sync::broadcast;

use crate::events::ServerEvent;
use tessera_store::SqliteStore;

/// State handed to every request handler. Cheap to clone (an `Arc` + a channel handle).
#[derive(Clone)]
pub struct AppState {
    /// The library store. Blocking DB calls are offloaded via `spawn_blocking`.
    pub store: Arc<SqliteStore>,
    /// Broadcast channel carrying live server events (scan progress, etc.).
    pub events: broadcast::Sender<ServerEvent>,
}

impl AppState {
    /// Build state around a store, creating the event broadcast channel.
    pub fn new(store: Arc<SqliteStore>) -> Self {
        let (events, _rx) = broadcast::channel(1024);
        Self { store, events }
    }
}
