//! Shared daemon state.

use std::sync::Arc;

use tokio::sync::broadcast;

use tessera_ai::{
    AppearanceAnalyzer, Captioner, Embedder, FaceDetector, ObjectDetector, OcrReader, PixelAnalyzer,
};
use tessera_index::ThumbnailCache;
use tessera_store::SqliteStore;

use crate::events::ServerEvent;
use crate::mcp::McpSessions;

/// State handed to every request handler. Cheap to clone (`Arc`s, a channel
/// handle, and a small cache handle).
#[derive(Clone)]
pub struct AppState {
    /// The library store. Blocking DB calls are offloaded via `spawn_blocking`.
    pub store: Arc<SqliteStore>,
    /// Broadcast channel carrying live server events (scan progress, etc.).
    pub events: broadcast::Sender<ServerEvent>,
    /// Live MCP-over-HTTP sessions (spec §8) — who is connected, as what.
    pub mcp: McpSessions,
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
    /// The object detector backing the tag pass (a mock by default; a
    /// YOLO-class model behind a feature later).
    pub objects: Arc<dyn ObjectDetector + Send + Sync>,
    /// The analyzer backing the appearance pass (aesthetics, dominant colors,
    /// screenshot/document classification). Weight-free pixel statistics by
    /// default, so unlike the other providers it needs no feature flag.
    pub appearance: Arc<dyn AppearanceAnalyzer + Send + Sync>,
    /// The face detector — **`None` unless the owner opted in** (Design Law
    /// 7: faces are off by default). When absent, the face pass never runs.
    pub faces: Option<Arc<dyn FaceDetector + Send + Sync>>,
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
        objects: Arc<dyn ObjectDetector + Send + Sync>,
    ) -> Self {
        let (events, _rx) = broadcast::channel(1024);
        Self {
            store,
            events,
            mcp: McpSessions::default(),
            thumbs,
            embedder,
            captioner,
            ocr,
            objects,
            appearance: Arc::new(PixelAnalyzer::new()),
            faces: None,
        }
    }

    /// Swap in a different appearance analyzer (e.g. a learned aesthetic
    /// scorer). Bumping its `pass_version` re-analyzes the library.
    pub fn with_appearance(mut self, analyzer: Arc<dyn AppearanceAnalyzer + Send + Sync>) -> Self {
        self.appearance = analyzer;
        self
    }

    /// Opt in to the face pass by supplying a detector (Design Law 7: this is
    /// the only way faces turn on).
    pub fn with_faces(mut self, detector: Arc<dyn FaceDetector + Send + Sync>) -> Self {
        self.faces = Some(detector);
        self
    }
}
