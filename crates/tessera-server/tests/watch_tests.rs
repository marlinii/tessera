//! Watched folders end to end: registering one imports what is already there,
//! and a photo dropped in afterwards arrives on its own.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use tessera_core::{PhotoStore, SourceStore};
use tessera_server::{
    app, AppState, Captioner, Embedder, MockCaptioner, MockEmbedder, MockObjectDetector,
    MockOcrReader, ObjectDetector, OcrReader, ServerEvent, ThumbnailCache, Watcher,
};
use tessera_store::SqliteStore;

fn photo_file(path: &std::path::Path, shade: u8) {
    let mut img = image::RgbImage::new(64, 48);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([shade, (x * 3 % 255) as u8, (y * 5 % 255) as u8]);
    }
    img.save(path).unwrap();
}

fn state_for(store: Arc<SqliteStore>, dir: &std::path::Path) -> AppState {
    AppState::new(
        store,
        ThumbnailCache::new(dir.join("thumbs"), 128),
        Arc::new(MockEmbedder::new()) as Arc<dyn Embedder + Send + Sync>,
        Arc::new(MockCaptioner::new()) as Arc<dyn Captioner + Send + Sync>,
        Arc::new(MockOcrReader::new()) as Arc<dyn OcrReader + Send + Sync>,
        Arc::new(MockObjectDetector::new()) as Arc<dyn ObjectDetector + Send + Sync>,
    )
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn registering_a_folder_watches_it_and_imports_what_is_already_there() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    photo_file(&photos.join("already-here.png"), 30);

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = state_for(store.clone(), dir.path());
    let mut events = state.events.subscribe();
    let router = app(state);

    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/sources")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "path": photos.to_string_lossy() }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["status"], "watching");

    // Registering walks the folder once, so what was already there arrives.
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), events.recv())
            .await
            .expect("a scan event within 20s")
            .unwrap();
        if matches!(event, ServerEvent::ScanComplete { imported: 1, .. }) {
            break;
        }
    }
    assert_eq!(store.count().unwrap(), 1);

    // The folder is listed, and it remembers when it was walked.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/sources").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["sources"].as_array().unwrap().len(), 1);
    assert!(j["sources"][0]["last_scanned_at"].as_i64().is_some());

    // Un-watching stops the watching, and keeps the photos.
    let resp = router
        .oneshot(
            Request::delete(format!(
                "/api/sources/{}",
                urlencoding(&photos.to_string_lossy())
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(store.list_sources().unwrap().is_empty());
    assert_eq!(store.count().unwrap(), 1, "photos outlive the folder entry");
}

fn urlencoding(path: &str) -> String {
    path.replace('/', "%2F")
}

#[tokio::test]
async fn a_photo_dropped_into_a_watched_folder_arrives_on_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("inbox");
    std::fs::create_dir_all(&photos).unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store.add_source(&photos.to_string_lossy()).unwrap();
    let state = state_for(store.clone(), dir.path());
    let mut events = state.events.subscribe();
    // The watcher ingests and hands off; the worker does the enriching — both
    // run in the daemon, so both run here.
    state.start_enrichment();

    let _watcher = Watcher::start(state).expect("the watcher starts");
    // The watcher picks its folders up on its first settle tick.
    tokio::time::sleep(Duration::from_secs(3)).await;

    // Nobody asks for anything: a file simply appears.
    photo_file(&photos.join("dropped.png"), 200);

    let mut imported = None;
    while imported.is_none() {
        let event = tokio::time::timeout(Duration::from_secs(30), events.recv())
            .await
            .expect("the watcher notices within 30s")
            .unwrap();
        if let ServerEvent::PhotoImported { id, path } = event {
            assert!(path.ends_with("dropped.png"));
            imported = Some(id);
        }
    }
    assert_eq!(store.count().unwrap(), 1);

    // And it was enriched on the way in, not just filed.
    let id = tessera_core::PhotoId(imported.unwrap());
    let mut enriched = false;
    for _ in 0..40 {
        if tessera_core::AppearanceStore::appearance_for(store.as_ref(), id)
            .unwrap()
            .is_some()
        {
            enriched = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(enriched, "the enrichment chain ran for the new photo");
}
