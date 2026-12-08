//! # tessera-server
//!
//! The Tessera daemon: an axum HTTP API plus a live SSE event stream over the
//! local library (`tessera-store` + `tessera-index`). The GUI and agents are
//! clients of this surface (master spec §3, §4). **Zero AI dependencies.**
#![forbid(unsafe_code)]

mod api;
pub mod brains;
mod enrich;
mod events;
mod exports;
pub mod faces;
pub mod held;
pub mod keychain;
pub mod login;
mod mcp;
mod passes;
mod people;
pub mod phones;
pub mod providers;
mod relay_sync;
mod rescue;
mod security;
mod share_api;
mod state;
mod stories;
mod studio;
mod suggestions;
pub mod unlock;
mod watch;
mod workshop;

pub use api::{app, app_with_ui};
pub use enrich::{status as enrichment_status, Enricher};
pub use events::ServerEvent;
pub use mcp::{McpSession, McpSessions};
pub use state::AppState;
pub use tessera_ai::{
    AppearanceAnalyzer, Captioner, Embedder, FaceDetector, MockCaptioner, MockEmbedder,
    MockFaceDetector, MockObjectDetector, MockOcrReader, ObjectDetector, OcrReader, PixelAnalyzer,
};
pub use tessera_index::ThumbnailCache;
pub use watch::Watcher;
pub use workshop::Workshop;

#[cfg(feature = "clip")]
pub use tessera_ai::ClipEmbedder;

#[cfg(feature = "moondream")]
pub use tessera_ai::MoondreamCaptioner;

#[cfg(feature = "ocr")]
pub use tessera_ai::OcrsReader;
