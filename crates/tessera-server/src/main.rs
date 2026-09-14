//! The Tessera daemon binary.
//!
//! Usage: `tessera-server [db-path] [listen-addr]`
//! Defaults: `tessera.db` and `127.0.0.1:4321`.

use std::sync::Arc;

use tessera_core::SourceStore;
use tessera_server::{app, AppState, ThumbnailCache};
use tessera_store::SqliteStore;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let db = args.next().unwrap_or_else(|| "tessera.db".to_string());
    let addr = args.next().unwrap_or_else(|| "127.0.0.1:4321".to_string());

    let store = Arc::new(SqliteStore::open(&db)?);
    let thumb_dir = std::path::Path::new(&db)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("tessera-thumbnails");

    #[cfg(feature = "clip")]
    let embedder: Arc<dyn tessera_ai::Embedder + Send + Sync> = {
        eprintln!("loading CLIP embedder (first run downloads weights)…");
        Arc::new(tessera_ai::ClipEmbedder::load()?)
    };
    #[cfg(not(feature = "clip"))]
    let embedder: Arc<dyn tessera_ai::Embedder + Send + Sync> =
        Arc::new(tessera_ai::MockEmbedder::new());

    #[cfg(feature = "moondream")]
    let captioner: Arc<dyn tessera_ai::Captioner + Send + Sync> = {
        eprintln!("loading Moondream captioner (first run downloads weights)…");
        Arc::new(tessera_ai::MoondreamCaptioner::load()?)
    };
    #[cfg(not(feature = "moondream"))]
    let captioner: Arc<dyn tessera_ai::Captioner + Send + Sync> =
        Arc::new(tessera_ai::MockCaptioner::new());

    #[cfg(feature = "ocr")]
    let ocr: Arc<dyn tessera_ai::OcrReader + Send + Sync> = {
        eprintln!("loading ocrs text reader (first run downloads ~20MB)…");
        Arc::new(tessera_ai::OcrsReader::load()?)
    };
    #[cfg(not(feature = "ocr"))]
    let ocr: Arc<dyn tessera_ai::OcrReader + Send + Sync> =
        Arc::new(tessera_ai::MockOcrReader::new());

    // Real tagging rides the embedder that is already loaded for semantic
    // search (spec §6 Pass 2): no second model, no second download. Without
    // the `clip` feature there is no real embedder to ask, so the pass falls
    // back to the mock.
    #[cfg(feature = "clip")]
    let objects: Arc<dyn tessera_ai::ObjectDetector + Send + Sync> = {
        eprintln!("preparing object tags over the CLIP embedder…");
        match tessera_ai::EmbeddingTagger::new(embedder.clone()) {
            Ok(tagger) => Arc::new(tagger),
            Err(e) => {
                eprintln!("  tagger unavailable ({e}); falling back to the mock detector");
                Arc::new(tessera_ai::MockObjectDetector::new())
            }
        }
    };
    #[cfg(not(feature = "clip"))]
    let objects: Arc<dyn tessera_ai::ObjectDetector + Send + Sync> =
        Arc::new(tessera_ai::MockObjectDetector::new());

    let library_root = std::path::Path::new(&db)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();

    let state = AppState::new(
        store,
        ThumbnailCache::new(thumb_dir, 384),
        embedder,
        captioner,
        ocr,
        objects,
    )
    // Drafts and committed edits live with the library, never in the owner's
    // photo folders (spec §8.3).
    .with_workshop(library_root.join("tessera-edits"));

    // Watch the folders the owner registered, so the library keeps itself
    // current (spec §5.1). Held for the process's lifetime: dropping the
    // handle stops watching.
    let _watcher = match tessera_server::Watcher::start(state.clone()) {
        Ok(watcher) => {
            let watched = state.store.list_sources().map(|s| s.len()).unwrap_or(0);
            eprintln!("watching {watched} folder(s) for new photos");
            Some(watcher)
        }
        Err(e) => {
            eprintln!("filesystem watching unavailable ({e}); scans still work");
            None
        }
    };

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    eprintln!("tessera-server listening on http://{addr}  (db: {db})");
    eprintln!("  MCP (streamable HTTP): http://{addr}/mcp  — name your agent with the X-Tessera-Agent header");
    axum::serve(listener, app(state).into_make_service()).await?;
    Ok(())
}
