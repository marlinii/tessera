//! Integration tests driving the router directly (no network) via `oneshot`.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use tessera_core::{
    CaptionStore, ContentHash, FaceStore, Location, NewPhoto, PhotoStore, ShareStore, Timestamp,
    VaultStore,
};
use tessera_server::{
    app, AppState, Captioner, Embedder, MockCaptioner, MockEmbedder, MockObjectDetector,
    MockOcrReader, ObjectDetector, OcrReader, ServerEvent, ThumbnailCache,
};
use tessera_store::SqliteStore;

async fn body_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn photo(seed: u8, path: &str) -> NewPhoto {
    NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg")
}

fn thumbs() -> ThumbnailCache {
    ThumbnailCache::new(std::env::temp_dir().join("tessera-test-thumbs"), 128)
}

fn embedder() -> Arc<dyn Embedder + Send + Sync> {
    Arc::new(MockEmbedder::new())
}

fn captioner() -> Arc<dyn Captioner + Send + Sync> {
    Arc::new(MockCaptioner::new())
}

fn ocr() -> Arc<dyn OcrReader + Send + Sync> {
    Arc::new(MockOcrReader::new())
}

fn objects() -> Arc<dyn ObjectDetector + Send + Sync> {
    Arc::new(MockObjectDetector::new())
}

#[tokio::test]
async fn overview_search_and_photo_404() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store
        .insert_photo(&photo(1, "/x/beach_sunset.jpg"))
        .unwrap();
    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let resp = router
        .clone()
        .oneshot(Request::get("/api/overview").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["photos"], 1);

    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/search?q=beach")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 1);
    assert_eq!(j[0]["file_path"], "/x/beach_sunset.jpg");

    let resp = router
        .oneshot(Request::get("/api/photos/999").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn album_create_list_and_membership() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let pid = store.insert_photo(&photo(2, "/x/a.jpg")).unwrap();
    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/albums")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"name":"Trip"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let album_id = body_json(resp).await["id"].as_i64().unwrap();

    let resp = router
        .clone()
        .oneshot(Request::get("/api/albums").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 1);
    assert_eq!(j[0]["name"], "Trip");

    let resp = router
        .clone()
        .oneshot(
            Request::post(format!("/api/albums/{album_id}/photos"))
                .header("content-type", "application/json")
                .body(Body::from(format!(r#"{{"photo_id":{}}}"#, pid.0)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .oneshot(
            Request::get(format!("/api/albums/{album_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["photo_ids"].as_array().unwrap().len(), 1);
    assert_eq!(j["photo_ids"][0], pid.0);
}

#[tokio::test]
async fn scan_streams_events_and_imports() {
    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([10, 20, 30]))
        .save(dir.path().join("x.png"))
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects());
    let mut rx = state.events.subscribe();
    let router = app(state);

    let body = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/scan")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // Await the terminal ScanComplete event.
    let imported = loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("an event within 10s")
            .expect("event channel open");
        if let ServerEvent::ScanComplete { imported, .. } = ev {
            break imported;
        }
    };
    assert_eq!(imported, 1);

    let resp = router
        .oneshot(Request::get("/api/overview").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(body_json(resp).await["photos"], 1);
}

#[tokio::test]
async fn serves_photo_bytes_and_hides_vaulted() {
    use std::io::Write;

    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(b"PNG-BYTES-XYZ").unwrap();
    let path = file.path().to_string_lossy().to_string();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let mut np = NewPhoto::new(ContentHash::from_bytes([9; 32]), path.clone(), "image/png");
    let id = store.insert_photo(&np).unwrap();
    np.content_hash = ContentHash::from_bytes([8; 32]);
    let away = store.create_vault("Private").unwrap();
    np.vault = Some(away);
    let vaulted_id = store.insert_photo(&np).unwrap();

    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/photos/{}/file", id.0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("content-type").unwrap(), "image/png");
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&bytes[..], b"PNG-BYTES-XYZ");

    // Vaulted content is not served.
    let resp = router
        .oneshot(
            Request::get(format!("/api/photos/{}/file", vaulted_id.0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn serves_generated_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let img_path = dir.path().join("pic.png");
    image::RgbImage::from_pixel(300, 200, image::Rgb([90, 140, 90]))
        .save(&img_path)
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let id = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([5; 32]),
            img_path.to_string_lossy(),
            "image/png",
        ))
        .unwrap();

    let cache = ThumbnailCache::new(dir.path().join("thumbs"), 64);
    let router = app(AppState::new(
        store,
        cache,
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let resp = router
        .oneshot(
            Request::get(format!("/api/photos/{}/thumb", id.0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("content-type").unwrap(), "image/jpeg");
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    // A JPEG begins with the SOI marker.
    assert_eq!(&bytes[0..2], &[0xFF, 0xD8]);
}

#[tokio::test]
async fn semantic_search_over_scanned_photos() {
    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::from_pixel(16, 16, image::Rgb([230, 20, 20]))
        .save(dir.path().join("red.png"))
        .unwrap();
    image::RgbImage::from_pixel(16, 16, image::Rgb([20, 20, 230]))
        .save(dir.path().join("blue.png"))
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects());
    let mut rx = state.events.subscribe();
    // The daemon starts the enrichment worker; a test that waits on a pass
    // has to start it too.
    state.start_enrichment();
    let router = app(state);

    let body = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    router
        .clone()
        .oneshot(
            Request::post("/api/scan")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    // ScanComplete means the files are in — not that they are enriched. The
    // embed pass belongs to the scheduler now, and says when it has caught up.
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .expect("event within 20s")
            .expect("channel open");
        if matches!(ev, ServerEvent::EmbedComplete { .. }) {
            break;
        }
    }

    // A semantic query for "red" ranks the red image first (mock colour embedder).
    let resp = router
        .oneshot(
            Request::get("/api/search?q=red&mode=semantic")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    let arr = j.as_array().unwrap();
    assert!(!arr.is_empty(), "semantic search returned nothing");
    assert!(
        arr[0]["file_path"].as_str().unwrap().contains("red"),
        "top semantic hit should be the red image, got {}",
        arr[0]["file_path"]
    );
}

#[tokio::test]
async fn caption_pass_after_scan_makes_photos_describable_and_searchable() {
    let dir = tempfile::tempdir().unwrap();
    // Neutral filename: any "red" hit must come from the generated caption.
    image::RgbImage::from_pixel(16, 16, image::Rgb([230, 20, 20]))
        .save(dir.path().join("IMG_0001.png"))
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects());
    let mut rx = state.events.subscribe();
    // The daemon starts the enrichment worker; a test that waits on a pass
    // has to start it too.
    state.start_enrichment();
    let router = app(state);

    let body = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    router
        .clone()
        .oneshot(
            Request::post("/api/scan")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    // The caption pass runs after ScanComplete and reports per-photo progress.
    let (id, streamed_caption) = loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("event within 10s")
            .expect("channel open");
        if let ServerEvent::PhotoCaptioned { id, caption } = ev {
            break (id, caption);
        }
    };
    assert!(streamed_caption.contains("red"), "got: {streamed_caption}");
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("event within 10s")
            .expect("channel open");
        if let ServerEvent::CaptionComplete { captioned } = ev {
            assert_eq!(captioned, 1);
            break;
        }
    }

    // Photo details expose the stored caption…
    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/photos/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["captions"][0]["text"], "a solid red image");

    // …and plain keyword search now finds the photo by its description.
    let resp = router
        .oneshot(
            Request::get("/api/search?q=red")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 1);
    assert_eq!(j[0]["id"], id);
}

#[tokio::test]
async fn ocr_pass_after_scan_finds_tags_and_tiers_documents() {
    let dir = tempfile::tempdir().unwrap();
    // The mock OCR reader "recognizes" [BRACKETED] filename segments, so these
    // stand in for a field photo with a visible tag and a scanned document.
    // Distinct pixels keep exact-dedup from collapsing them into one photo.
    for (shade, name) in [
        (100u8, "pole [TX-4471].png"),
        (180u8, "scan [PASSPORT] [No 12345].png"),
    ] {
        image::RgbImage::from_pixel(8, 8, image::Rgb([shade, shade, shade]))
            .save(dir.path().join(name))
            .unwrap();
    }

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects());
    let mut rx = state.events.subscribe();
    // The daemon starts the enrichment worker; a test that waits on a pass
    // has to start it too.
    state.start_enrichment();
    let router = app(state);

    let body = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    router
        .clone()
        .oneshot(
            Request::post("/api/scan")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    // The OCR pass runs right after ScanComplete and reports totals.
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("event within 10s")
            .expect("channel open");
        if let ServerEvent::OcrComplete {
            scanned,
            with_text,
            tiered_sensitive,
        } = ev
        {
            assert_eq!(scanned, 2);
            assert_eq!(with_text, 2);
            assert_eq!(tiered_sensitive, 1);
            break;
        }
    }

    // The equipment tag is now keyword-searchable.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/search?q=TX-4471")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 1);
    let tagged_id = j[0]["id"].as_i64().unwrap();
    assert_eq!(j[0]["sensitivity_tier"], "personal");

    // Photo details expose the recognized text.
    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/photos/{tagged_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["ocr"][0]["text"], "TX-4471");

    // The document photo was auto-promoted to sensitive (spec §9.1).
    let resp = router
        .oneshot(
            Request::get("/api/search?q=PASSPORT")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j[0]["sensitivity_tier"], "sensitive");
}

#[tokio::test]
async fn brain_rebuild_exposes_events_and_rollups() {
    // 2025-03-01 00:00 UTC in ms.
    const MARCH: i64 = 1_740_787_200_000;
    let ms = |day: i64, hour: i64| MARCH + (day - 1) * 86_400_000 + hour * 3_600_000;

    // Home in Fenton (Mar 1–3), a trip to Nashville (Mar 14–16), one vaulted
    // photo inside the trip window that must stay invisible.
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let mut seed = 0u8;
    let mut add = |taken: i64, place: &str, vaulted: bool| {
        seed += 1;
        let mut np = photo(seed, &format!("/lib/{seed}.jpg"));
        np.taken_at = Some(Timestamp(taken));
        np.vault = vaulted.then(|| {
            store
                .list_vaults()
                .unwrap()
                .first()
                .map(|v| v.id)
                .unwrap_or_else(|| store.create_vault("Private").unwrap())
        });
        let id = store.insert_photo(&np).unwrap();
        let loc = Location {
            place_name: Some(place.to_string()),
            ..Location::default()
        };
        store.set_location(id, &loc).unwrap();
        store
            // A real captioner's id: the brain ignores placeholder models, so
            // a caption from "mock" would never reach a summary.
            .put_caption(id, "moondream2", 1, "a dog by a truck")
            .unwrap();
        id
    };
    for day in 1..=3 {
        add(ms(day, 9), "Fenton", false);
        add(ms(day, 10), "Fenton", false);
    }
    let trip_photo = add(ms(14, 15), "Nashville", false);
    add(ms(14, 16), "Nashville", false);
    add(ms(15, 11), "Nashville", false);
    add(ms(15, 12), "Nashville", false);
    add(ms(16, 9), "Nashville", false);
    add(ms(16, 10), "Nashville", false);
    let vaulted_photo = add(ms(15, 13), "Nashville", true);

    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects());
    let mut rx = state.events.subscribe();
    let router = app(state);

    // Rebuild on demand; the report comes back and BrainUpdated is broadcast.
    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/brain/rebuild")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let report = body_json(resp).await;
    assert_eq!(report["entities"], 2);
    assert_eq!(report["events"], 1);
    // 1 event + 1 month + 1 year + 2 places.
    assert_eq!(report["rollups"], 5);
    let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("event within 10s")
        .expect("channel open");
    assert!(matches!(
        ev,
        ServerEvent::BrainUpdated {
            entities: 2,
            events: 1,
            rollups: 5
        }
    ));

    // The overview now counts brain facts.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/overview").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["entities"], 2);
    assert_eq!(j["events"], 1);

    // The event list carries the detected trip.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/brain/events")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 1);
    assert_eq!(j[0]["title"], "Trip to Nashville");
    assert_eq!(j[0]["kind"], "trip");
    let event_id = j[0]["id"].as_i64().unwrap();

    // Event detail: rollup summary + time-range members, vaulted excluded.
    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/brain/events/{event_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["event"]["place"], "Nashville");
    let summary = j["rollup"]["summary_text"].as_str().unwrap();
    assert!(summary.contains("Trip to Nashville"), "got: {summary}");
    let ids: Vec<i64> = j["photo_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 6);
    assert!(ids.contains(&trip_photo.0));
    assert!(!ids.contains(&vaulted_photo.0));

    // Rollups are directly addressable by scope and key.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/brain/rollups/month/2025-03")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let j = body_json(resp).await;
    let summary = j["summary_text"].as_str().unwrap();
    assert!(
        summary.contains("12 photos across 6 days"),
        "got: {summary}"
    );
    assert!(summary.contains("dog"), "got: {summary}");

    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/brain/rollups/place")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 2);

    // Unknown scopes and missing keys are 404s.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/brain/rollups/decade")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let resp = router
        .oneshot(
            Request::get("/api/brain/rollups/month/1999-01")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn mcp_policy_endpoints_manage_grants_and_audit() {
    use tessera_core::PolicyStore;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    // An agent's calls have already been audited (the MCP server writes these).
    store
        .record_audit("claude", "get_overview", "{}", true, true)
        .unwrap();
    let router = app(AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    // Deny a tool for one agent.
    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/mcp/grants")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"agent":"claude","tool":"find_similar","allowed":false}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        store.grant_for("claude", "find_similar").unwrap(),
        Some(false)
    );

    // The owner can list the agent's explicit rules…
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/mcp/grants/claude")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["grants"][0]["tool"], "find_similar");
    assert_eq!(j["grants"][0]["allowed"], false);

    // …read the audit trail…
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/mcp/audit?limit=5")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["entries"][0]["agent"], "claude");
    assert_eq!(j["entries"][0]["tool"], "get_overview");

    // …and clear a rule back to the default.
    let resp = router
        .oneshot(
            Request::delete("/api/mcp/grants/claude/find_similar")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(store.grant_for("claude", "find_similar").unwrap(), None);
}

#[tokio::test]
async fn opt_in_face_pass_builds_people_after_scan() {
    let dir = tempfile::tempdir().unwrap();
    // Al in two photos, Bo in one (distinct pixels to dodge exact-dedup).
    for (shade, name) in [
        (60u8, "one (face-al).png"),
        (120u8, "two (face-al) (face-bo).png"),
        (180u8, "three-empty.png"),
    ] {
        image::RgbImage::from_pixel(8, 8, image::Rgb([shade, shade, shade]))
            .save(dir.path().join(name))
            .unwrap();
    }

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    // Opt-in: without with_faces(...) the pass would never run.
    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects())
        .with_faces(Arc::new(tessera_server::MockFaceDetector::new()));
    let mut rx = state.events.subscribe();
    // The daemon starts the enrichment worker; a test that waits on a pass
    // has to start it too.
    state.start_enrichment();
    let router = app(state);

    let body = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    router
        .clone()
        .oneshot(
            Request::post("/api/scan")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("event within 10s")
            .expect("channel open");
        if let ServerEvent::FacesComplete {
            scanned,
            faces,
            clusters,
        } = ev
        {
            assert_eq!(scanned, 3);
            assert_eq!(faces, 3);
            assert_eq!(clusters, 2);
            break;
        }
    }

    // Two anonymous people, largest first.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/people").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    let people = j["people"].as_array().unwrap();
    assert_eq!(people.len(), 2);
    assert_eq!(people[0]["faces"], 2);
    assert_eq!(people[0]["display_name"], serde_json::Value::Null);
    let al = people[0]["cluster_id"].as_i64().unwrap();

    // One-tap label, then the person view carries name + photos.
    let resp = router
        .clone()
        .oneshot(
            Request::post(format!("/api/people/{al}/name"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"name":"Al"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/people/{al}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["person"]["display_name"], "Al");
    assert_eq!(j["photo_ids"].as_array().unwrap().len(), 2);

    // The circles: Al and Bo share one photo. Bo is in only that one, so
    // the default floor of two leaves them out.
    let get = |uri: String| {
        let router = router.clone();
        async move {
            body_json(
                router
                    .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                    .await
                    .unwrap(),
            )
            .await
        }
    };
    let j = get("/api/circles".into()).await;
    assert_eq!(j["people"].as_array().unwrap().len(), 1);
    assert!(j["ties"].as_array().unwrap().is_empty());
    let j = get("/api/circles?min_photos=1".into()).await;
    assert_eq!(j["people"][0]["display_name"], "Al");
    assert_eq!(j["ties"][0]["photos"], 1);
    let bo = people[1]["cluster_id"].as_i64().unwrap();
    let j = get(format!("/api/people/{al}/with/{bo}")).await;
    assert_eq!(j["photo_ids"].as_array().unwrap().len(), 1);

    // The dashboard: three undated, unplaced pngs, and Al most photographed.
    let j = get("/api/you".into()).await;
    assert_eq!(j["photos"], 3);
    assert_eq!(j["dated"], 0);
    assert!(j["months"].as_array().unwrap().is_empty());
    assert_eq!(j["people"][0]["display_name"], "Al");

    // Renamed twice more, then taken back out of order. The label is always
    // the last name still on record — never the `before` of whatever was
    // undone — and with none left the person is anonymous again.
    let name = |who: &'static str| {
        let router = router.clone();
        async move {
            let resp = router
                .oneshot(
                    Request::post(format!("/api/people/{al}/name"))
                        .header("content-type", "application/json")
                        .body(Body::from(format!(r#"{{"name":"{who}"}}"#)))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }
    };
    let label = || {
        let router = router.clone();
        async move {
            let resp = router
                .oneshot(
                    Request::get(format!("/api/people/{al}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            body_json(resp).await["person"]["display_name"].clone()
        }
    };
    let undo = |id: i64| {
        let router = router.clone();
        async move {
            let resp = router
                .oneshot(
                    Request::delete(format!("/api/corrections/{id}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }
    };
    name("Bo").await;
    name("Cy").await;
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/corrections")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // Newest first: Cy, Bo, Al.
    let ids: Vec<i64> = body_json(resp).await["corrections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    undo(ids[1]).await;
    assert_eq!(label().await, "Cy", "a later name still stands");
    undo(ids[0]).await;
    assert_eq!(label().await, "Al");
    undo(ids[2]).await;
    assert_eq!(
        label().await,
        serde_json::Value::Null,
        "a first name taken back leaves no name"
    );

    // Unknown clusters are 404s.
    let resp = router
        .oneshot(Request::get("/api/people/999").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn corrections_apply_immediately_via_rebuild() {
    use tessera_core::BrainStore;

    const MARCH: i64 = 1_740_787_200_000;
    let ms = |day: i64, hour: i64| MARCH + (day - 1) * 86_400_000 + hour * 3_600_000;

    // Reuse the trip-shaped library from the brain test, seeded directly.
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let mut seed = 100u8;
    let mut add = |taken: i64, place: &str| {
        seed += 1;
        let mut np = photo(seed, &format!("/lib/c{seed}.jpg"));
        np.taken_at = Some(Timestamp(taken));
        let id = store.insert_photo(&np).unwrap();
        store
            .set_location(
                id,
                &Location {
                    place_name: Some(place.to_string()),
                    ..Location::default()
                },
            )
            .unwrap();
    };
    for day in 1..=3 {
        add(ms(day, 9), "Fenton");
        add(ms(day, 10), "Fenton");
    }
    for (day, hours) in [(14, vec![15, 16]), (15, vec![11, 12]), (16, vec![9, 10])] {
        for h in hours {
            add(ms(day, h), "Nashville");
        }
    }

    let state = AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    );
    let mut rx = state.events.subscribe();
    let router = app(state);

    // Build the brain, then correct the trip's title through the API.
    router
        .clone()
        .oneshot(
            Request::post("/api/brain/rebuild")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let trip_start = ms(14, 15);
    let body =
        format!(r#"{{"target":"event:{trip_start}","after":{{"title":"Nashville send-off"}}}}"#);
    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/corrections")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // The correction applied immediately: BrainUpdated fired (twice — one
    // per rebuild) and the event now carries the corrected title.
    let mut updates = 0;
    while updates < 2 {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("event within 10s")
            .expect("channel open");
        if matches!(ev, ServerEvent::BrainUpdated { .. }) {
            updates += 1;
        }
    }
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/brain/events")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j[0]["title"], "Nashville send-off");

    // The corrections list shows the owner's change.
    let resp = router
        .oneshot(
            Request::get("/api/corrections")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["corrections"][0]["user"], "owner");
    assert_eq!(j["corrections"][0]["target"], format!("event:{trip_start}"));
    // And name_person-style corrections share the same trail (sanity).
    assert!(!store.list_corrections(10).unwrap().is_empty());
}

#[tokio::test]
async fn object_pass_tags_photos_and_user_tags_join() {
    let dir = tempfile::tempdir().unwrap();
    for (shade, name) in [
        (70u8, "site {ladder} {truck}.png"),
        (140u8, "yard {ladder}.png"),
        (210u8, "plain.png"),
    ] {
        image::RgbImage::from_pixel(8, 8, image::Rgb([shade, shade, shade]))
            .save(dir.path().join(name))
            .unwrap();
    }

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects());
    let mut rx = state.events.subscribe();
    // The daemon starts the enrichment worker; a test that waits on a pass
    // has to start it too.
    state.start_enrichment();
    let router = app(state);

    let body = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    router
        .clone()
        .oneshot(
            Request::post("/api/scan")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("event within 10s")
            .expect("channel open");
        if let ServerEvent::ObjectsComplete {
            scanned,
            tagged,
            labels,
        } = ev
        {
            assert_eq!(scanned, 3);
            assert_eq!(tagged, 2);
            assert_eq!(labels, 3);
            break;
        }
    }

    // "Every photo with a ladder in it" is now one keyword search.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/search?q=ladder")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 2);
    let photo_id = j[0]["id"].as_i64().unwrap();

    // Details carry the tags; a user tag joins and is removable.
    let resp = router
        .clone()
        .oneshot(
            Request::post(format!("/api/photos/{photo_id}/tags"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"tag":"Pole 12"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/photos/{photo_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    let tags: Vec<&str> = j["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["tag"].as_str().unwrap())
        .collect();
    assert!(tags.contains(&"pole 12") && tags.contains(&"ladder"));

    // Tag counts rank by reach.
    let resp = router
        .oneshot(Request::get("/api/tags").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["tags"][0]["tag"], "ladder");
    assert_eq!(j["tags"][0]["photos"], 2);
}

/// A photograph-like fixture: a light ramp plus per-channel grain around a
/// base color. Flat fills are (correctly) read as screenshots, so a test that
/// wants a photograph has to supply something with the texture of one.
fn save_photo_like(dir: &std::path::Path, name: &str, base: [u8; 3], mut seed: u32) {
    let (w, h) = (400u32, 300u32);
    let mut img = image::RgbImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let ramp = 0.7 + 0.45 * (x as f32 / w as f32) * (1.0 - 0.4 * y as f32 / h as f32);
        let mut ch = [0u8; 3];
        for (i, out) in ch.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = ((seed >> 16) & 0xff) as i32 - 128;
            *out = (base[i] as f32 * ramp + grain as f32 * 30.0 / 128.0).clamp(0.0, 255.0) as u8;
        }
        *px = image::Rgb(ch);
    }
    img.save(dir.join(name)).unwrap();
}

#[tokio::test]
async fn appearance_pass_scores_colors_and_classifies_screenshots() {
    let dir = tempfile::tempdir().unwrap();
    save_photo_like(dir.path(), "truck.png", [200, 45, 40], 11);
    save_photo_like(dir.path(), "field.png", [40, 160, 70], 29);
    // A flat, screen-sized capture with no camera EXIF: a screenshot.
    image::RgbImage::from_pixel(1080, 1920, image::Rgb([245, 245, 247]))
        .save(dir.path().join("capture.png"))
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects());
    let mut rx = state.events.subscribe();
    // The daemon starts the enrichment worker; a test that waits on a pass
    // has to start it too.
    state.start_enrichment();
    let router = app(state);

    let body = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    router
        .clone()
        .oneshot(
            Request::post("/api/scan")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    loop {
        let ev = tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .expect("event within 20s")
            .expect("channel open");
        if let ServerEvent::AppearanceComplete {
            analyzed,
            screenshots,
            documents,
            ..
        } = ev
        {
            assert_eq!(analyzed, 3);
            assert_eq!(screenshots, 1);
            assert_eq!(documents, 0);
            break;
        }
    }

    // Colors are keyword-searchable with zero AI in the query path.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/search?q=red")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 1);
    let red_id = j[0]["id"].as_i64().unwrap();

    // …and so is the screenshot kind.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/search?q=screenshot")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body_json(resp).await.as_array().unwrap().len(), 1);

    // Details carry the appearance facts.
    let resp = router
        .clone()
        .oneshot(
            Request::get(format!("/api/photos/{red_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["appearance"]["kind"], "photo");
    assert_eq!(j["appearance"]["colors"][0]["name"], "red");
    assert!(j["appearance"]["colors"][0]["hex"]
        .as_str()
        .unwrap()
        .starts_with('#'));
    assert!(j["appearance"]["aesthetic"].as_f64().unwrap() > 0.0);

    // Highlights rank photographs only — the screenshot never headlines.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/highlights").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j.as_array().unwrap().len(), 2);

    // The palette browser, and the overview's kind breakdown.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/colors").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    let names: Vec<&str> = j
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"red") && names.contains(&"green"));

    let resp = router
        .oneshot(Request::get("/api/overview").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    let kinds: Vec<(&str, u64)> = j["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| (k["kind"].as_str().unwrap(), k["photos"].as_u64().unwrap()))
        .collect();
    assert!(kinds.contains(&("photo", 2)));
    assert!(kinds.contains(&("screenshot", 1)));
}

#[tokio::test]
async fn the_timeline_starts_at_now_and_pages_back_through_everything() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let day = 86_400_000i64;
    // Ten dated photos, plus one with no capture date at all.
    for i in 0..10u8 {
        let mut p = photo(i + 1, &format!("/lib/{i}.jpg"));
        p.taken_at = Some(Timestamp(1_740_787_200_000 + i64::from(i) * day));
        store.insert_photo(&p).unwrap();
    }
    let undated = store.insert_photo(&photo(200, "/lib/scan.png")).unwrap();

    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let page = |cursor: Option<(i64, i64)>| {
        let router = router.clone();
        async move {
            let url = match cursor {
                Some((ts, id)) => format!("/api/timeline?limit=4&before_ts={ts}&before_id={id}"),
                None => "/api/timeline?limit=4".to_string(),
            };
            body_json(
                router
                    .oneshot(Request::get(url).body(Body::empty()).unwrap())
                    .await
                    .unwrap(),
            )
            .await
        }
    };

    let first = page(None).await;
    assert_eq!(first["total"], 11);
    let ids: Vec<i64> = first["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 4);
    // A photo with no EXIF date is still a photo, and its import time puts it
    // at the top here — the first page must not quietly omit it.
    assert!(ids.contains(&undated.0), "undated photo missing: {ids:?}");

    // Walk the whole timeline through the cursors the server hands back.
    let mut seen = ids;
    let mut next = first["next"].clone();
    while !next.is_null() {
        let cursor = (
            next["before_ts"].as_i64().unwrap(),
            next["before_id"].as_i64().unwrap(),
        );
        let p = page(Some(cursor)).await;
        seen.extend(
            p["photos"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["id"].as_i64().unwrap()),
        );
        next = p["next"].clone();
    }
    assert_eq!(seen.len(), 11, "every photo appears exactly once: {seen:?}");
    let unique: std::collections::HashSet<i64> = seen.iter().copied().collect();
    assert_eq!(unique.len(), 11, "pages overlapped");
}

#[tokio::test]
async fn what_could_not_be_read_is_listed_with_a_reason() {
    use tessera_core::DecodeStore;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let readable = store.insert_photo(&photo(1, "/lib/ok.jpg")).unwrap();
    let heic = store
        .insert_photo(&photo(2, "/lib/from_a_phone.heic"))
        .unwrap();
    store
        .record_decode_failure(heic, 2, "from_a_phone.heic: unsupported or corrupt image")
        .unwrap();

    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let out = body_json(
        router
            .oneshot(Request::get("/api/unreadable").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;

    let files = out["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    // The name, so the owner knows which file, and the reason, so they know
    // whether it is a format gap or a broken download.
    assert_eq!(files[0]["photo_id"], heic.0);
    assert_eq!(files[0]["file_path"], "/lib/from_a_phone.heic");
    assert!(
        files[0]["reason"].as_str().unwrap().contains("unsupported"),
        "{}",
        files[0]["reason"]
    );
    // And which build gave up, because a later one retries them all.
    assert_eq!(files[0]["decoder_version"], 2);
    assert_eq!(out["decoder_version"], tessera_index::DECODER_VERSION);
    assert!(
        !files.iter().any(|f| f["photo_id"] == readable.0),
        "a readable photo was listed as unreadable"
    );
}

#[tokio::test]
async fn the_owner_can_see_the_things_the_library_learned_it_has_photos_of() {
    use tessera_core::{BrainStore, EntityKind};

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let pole = store.put_entity(EntityKind::Object, "index 4471").unwrap();
    let town = store.put_entity(EntityKind::Place, "Edwardsville").unwrap();
    let secret = store.put_entity(EntityKind::Object, "index 9999").unwrap();

    // Three visits to one pole, one photo of the town, and a pole whose only
    // photo is vaulted.
    for i in 0..3u8 {
        let id = store
            .insert_photo(&photo(i + 1, &format!("/lib/p{i}.jpg")))
            .unwrap();
        store.add_appearance(pole, id, 1.0).unwrap();
    }
    let town_photo = store.insert_photo(&photo(50, "/lib/town.jpg")).unwrap();
    store.add_appearance(town, town_photo, 1.0).unwrap();
    let mut hidden = photo(60, "/lib/private.jpg");
    let away = store.create_vault("Private").unwrap();
    hidden.vault = Some(away);
    let hidden = store.insert_photo(&hidden).unwrap();
    store.add_appearance(secret, hidden, 1.0).unwrap();

    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let listed = body_json(
        router
            .clone()
            .oneshot(Request::get("/api/entities").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    let entities = listed["entities"].as_array().unwrap();
    // Most photographed first, and the entity whose every photo is vaulted is
    // not listed at all: the vault is invisible, not greyed out (Design Law 6).
    assert_eq!(entities.len(), 2, "{entities:?}");
    assert_eq!(entities[0]["label"], "index 4471");
    assert_eq!(entities[0]["photos"], 3);
    assert_eq!(entities[1]["label"], "Edwardsville");
    assert!(
        !entities.iter().any(|e| e["label"] == "index 9999"),
        "a vaulted-only entity was listed: {entities:?}"
    );

    // Filters: by kind, and by what the owner typed.
    let places = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/entities?kind=place")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(places["entities"].as_array().unwrap().len(), 1);
    let matched = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/entities?q=4471")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(matched["entities"].as_array().unwrap().len(), 1);

    // And one thing, with its photos — the view behind /asset/:id.
    let one = body_json(
        router
            .clone()
            .oneshot(
                Request::get(format!("/api/entities/{}", pole.0))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(one["entity"]["label"], "index 4471");
    assert_eq!(one["entity"]["kind"], "object");
    assert_eq!(one["photos"].as_array().unwrap().len(), 3);

    // A vaulted photo does not appear even when its entity is asked for by id.
    let vaulted = body_json(
        router
            .clone()
            .oneshot(
                Request::get(format!("/api/entities/{}", secret.0))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(vaulted["photos"].as_array().unwrap().is_empty());

    let missing = router
        .oneshot(
            Request::get("/api/entities/9999")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_burst_travels_as_one_thing_with_its_keeper_named() {
    use tessera_core::Quality;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    // Five frames of one pole, two seconds apart, and one unrelated photo.
    let base = 1_740_787_200_000i64;
    let mut frames = Vec::new();
    for i in 0..5u8 {
        let mut p = photo(i + 1, &format!("/lib/burst_{i}.jpg"));
        p.taken_at = Some(Timestamp(base + i64::from(i) * 2_000));
        // The third frame is the sharp one — the keeper is a measurement,
        // not the first or last frame.
        p.quality = Some(Quality::new(if i == 2 { 0.9 } else { 0.2 }, 0.5, 1.0));
        frames.push(store.insert_photo(&p).unwrap());
    }
    let mut alone = photo(99, "/lib/alone.jpg");
    alone.taken_at = Some(Timestamp(base - 60_000));
    let alone = store.insert_photo(&alone).unwrap();
    for id in &frames {
        store.set_live_photo_pair(*id, "burst:1").unwrap();
    }

    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let page = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/timeline?limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;

    // Every frame knows how big its burst is — five, not "however many of them
    // happen to be on this page" — and exactly one is the keeper.
    let photos = page["photos"].as_array().unwrap();
    let in_burst: Vec<&serde_json::Value> =
        photos.iter().filter(|p| p["group"] == "burst:1").collect();
    assert_eq!(in_burst.len(), 5);
    assert!(in_burst.iter().all(|p| p["group_size"] == 5));
    let keepers: Vec<i64> = in_burst
        .iter()
        .filter(|p| p["group_best"] == true)
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(
        keepers,
        vec![frames[2].0],
        "the sharpest frame is the keeper"
    );

    // A photo that is not part of a burst says nothing about bursts, rather
    // than claiming to be a group of one.
    let solo = photos.iter().find(|p| p["id"] == alone.0).unwrap();
    assert!(solo["group"].is_null());
    assert!(solo.get("group_size").is_none(), "{solo}");

    // And the frames a collapsed tile stands for can be asked for by name —
    // nothing is hidden, it is one click away.
    let group = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/groups/burst:1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let ids: Vec<i64> = group["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, frames.iter().map(|f| f.0).collect::<Vec<_>>());

    let missing = router
        .oneshot(
            Request::get("/api/groups/burst:nothing")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_thing_says_where_and_when_it_was_last_seen() {
    use tessera_core::{BrainStore, EntityKind};

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let pole = store.put_entity(EntityKind::Object, "index 4471").unwrap();

    // One pole, three visits, two towns — and the visits are inserted out of
    // order, so nothing can pass by accident of row order.
    let day = 86_400_000i64;
    let base = 1_740_787_200_000i64;
    for (seed, when, place) in [
        (1u8, base + day, "Marble Hill"),
        (2, base + 3 * day, "Cape Girardeau"),
        (3, base, "Marble Hill"),
    ] {
        let mut np = photo(seed, &format!("/lib/visit{seed}.jpg"));
        np.taken_at = Some(Timestamp(when));
        let id = store.insert_photo(&np).unwrap();
        store
            .set_location(
                id,
                &Location {
                    place_name: Some(place.to_string()),
                    ..Location::default()
                },
            )
            .unwrap();
        store.add_appearance(pole, id, 1.0).unwrap();
    }

    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));
    let listed = body_json(
        router
            .oneshot(Request::get("/api/entities").body(Body::empty()).unwrap())
            .await
            .unwrap(),
    )
    .await;
    let e = &listed["entities"][0];
    assert_eq!(e["label"], "index 4471");
    assert_eq!(e["photos"], 3);
    assert_eq!(
        e["last_seen"].as_i64().unwrap(),
        base + 3 * day,
        "the last visit, not the first or whichever row came back first"
    );
    // The place travels with that same visit: a bare column beside one MAX()
    // is answered from the row that produced the maximum, so this is where
    // the pole was last photographed rather than an arbitrary one of its
    // towns.
    assert_eq!(e["place"], "Cape Girardeau");
}

#[tokio::test]
async fn a_correction_can_be_taken_back() {
    const MARCH: i64 = 1_740_787_200_000;
    let ms = |day: i64, hour: i64| MARCH + (day - 1) * 86_400_000 + hour * 3_600_000;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let mut seed = 60u8;
    let mut add = |taken: i64, place: &str| {
        seed += 1;
        let mut np = photo(seed, &format!("/lib/u{seed}.jpg"));
        np.taken_at = Some(Timestamp(taken));
        let id = store.insert_photo(&np).unwrap();
        store
            .set_location(
                id,
                &Location {
                    place_name: Some(place.to_string()),
                    ..Location::default()
                },
            )
            .unwrap();
    };
    // Home, so that the days away from it read as a trip at all.
    for day in 1..=3 {
        add(ms(day, 9), "Fenton");
        add(ms(day, 10), "Fenton");
    }
    for (day, hours) in [(14, vec![15, 16]), (15, vec![11, 12]), (16, vec![9, 10])] {
        for h in hours {
            add(ms(day, h), "Nashville");
        }
    }

    let router = app(AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));
    router
        .clone()
        .oneshot(
            Request::post("/api/brain/rebuild")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let title_now = |router: axum::Router| async move {
        let j = body_json(
            router
                .oneshot(
                    Request::get("/api/brain/events")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        j[0]["title"].as_str().unwrap().to_string()
    };
    let found = title_now(router.clone()).await;

    // The owner retitles the trip…
    let start = ms(14, 15);
    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/corrections")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"target":"event:{start}","after":{{"title":"A mistake"}}}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(title_now(router.clone()).await, "A mistake");

    let j = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/corrections")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let id = j["corrections"][0]["id"].as_i64().unwrap();

    // …and takes it back. What returns is what the library read for itself,
    // because the corrections that are left are folded from scratch — an undo
    // is the sentence being withdrawn, not a second one arguing with it.
    let resp = router
        .clone()
        .oneshot(
            Request::delete(format!("/api/corrections/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["status"], "undone");
    assert_eq!(
        title_now(router.clone()).await,
        found,
        "the library's own reading comes back"
    );

    let j = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/corrections")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(j["corrections"].as_array().unwrap().len(), 0);

    // Undoing it twice is not an undo of something else.
    let resp = router
        .oneshot(
            Request::delete(format!("/api/corrections/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

/// A sealed vault is the same absence everywhere, and unlocking it is the
/// same presence everywhere.
///
/// This is the whole point of a vault, and the thing the old boolean got
/// wrong: it hid a photo's pixels and served its facts. The timeline and
/// search listed it by path, `/api/photos/:id` returned its location, EXIF
/// and text in full, and only the thumbnail and the file answered 404 — so
/// the grid drew a tile with a hole in it and anything that could reach the
/// daemon could read what the library had learned about a photo the owner
/// had put away.
#[tokio::test]
async fn a_locked_vault_is_absent_everywhere_and_an_open_one_is_not() {
    use tessera_core::CaptionStore;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let base = 1_740_787_200_000i64;

    let mut open = photo(1, "/lib/harbour.jpg");
    open.taken_at = Some(Timestamp(base));
    let open_id = store.insert_photo(&open).unwrap();

    let mut secret = photo(2, "/lib/paperwork.jpg");
    secret.taken_at = Some(Timestamp(base + 1_000));
    let secret_id = store.insert_photo(&secret).unwrap();
    store
        .set_location(
            secret_id,
            &Location {
                place_name: Some("Fenton".to_string()),
                ..Location::default()
            },
        )
        .unwrap();
    store
        .put_caption(secret_id, "mock-x", 1, "a letter about the settlement")
        .unwrap();

    let away = store.create_vault("Paperwork").unwrap();
    store.put_in_vault(secret_id, Some(away)).unwrap();

    let router = app(AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    /// Everywhere the library says what it holds.
    async fn sightings(router: &axum::Router, secret: i64) -> Vec<&'static str> {
        let mut seen = Vec::new();
        let get = |path: String| {
            let r = router.clone();
            async move {
                r.oneshot(Request::get(&path).body(Body::empty()).unwrap())
                    .await
                    .unwrap()
            }
        };

        let timeline = body_json(get("/api/timeline?limit=50".into()).await).await;
        if timeline["photos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == secret)
        {
            seen.push("timeline");
        }
        if timeline["total"].as_u64().unwrap() > 1 {
            seen.push("timeline total");
        }

        let search = body_json(get("/api/search?q=paperwork".into()).await).await;
        if !search.as_array().unwrap().is_empty() {
            seen.push("search by name");
        }
        let search = body_json(get("/api/search?q=settlement".into()).await).await;
        if !search.as_array().unwrap().is_empty() {
            seen.push("search by caption");
        }

        let overview = body_json(get("/api/overview".into()).await).await;
        if overview["photos"].as_u64().unwrap() > 1 {
            seen.push("overview count");
        }

        if get(format!("/api/photos/{secret}")).await.status() == StatusCode::OK {
            seen.push("details");
        }
        if get(format!("/api/photos/{secret}/file")).await.status() == StatusCode::OK {
            seen.push("file");
        }
        seen
    }

    // Sealed: nothing anywhere mentions it, and nothing hints that anything
    // is missing — the counts are the counts of what is there.
    let seen = sightings(&router, secret_id.0).await;
    assert!(seen.is_empty(), "a sealed vault showed through in {seen:?}");

    // The photo that is not in a vault is unaffected throughout.
    let timeline = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/timeline?limit=50")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(timeline["photos"].as_array().unwrap().len(), 1);
    assert_eq!(timeline["photos"][0]["id"], open_id.0);

    // Open: everything the library knows is the owner's to see again.
    store.unlock_vault(away).unwrap();
    let seen = sightings(&router, secret_id.0).await;
    for expected in [
        "timeline",
        "timeline total",
        "search by name",
        "search by caption",
        "overview count",
        "details",
    ] {
        assert!(
            seen.contains(&expected),
            "an open vault hid {expected}: {seen:?}"
        );
    }

    // Sealed again, and it is as if it had never been open. Nothing the
    // unlocking produced outlives it.
    store.lock_vault(away).unwrap();
    let seen = sightings(&router, secret_id.0).await;
    assert!(seen.is_empty(), "locking again left {seen:?} behind");
}

/// Making, opening, filling, sharing and deleting vaults — and above all,
/// what deleting one does to what is inside it.
///
/// There is no default disposition, because the two obvious readings of
/// "delete this vault" are opposites: one puts private photos back in the
/// timeline, the other drops them out of the library.
#[tokio::test]
async fn the_owner_makes_opens_fills_and_deletes_vaults() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let ids: Vec<i64> = (1..=4u8)
        .map(|i| {
            store
                .insert_photo(&photo(i, &format!("/lib/v{i}.jpg")))
                .unwrap()
                .0
        })
        .collect();

    let router = app(AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    let post = |path: String, body: String| {
        let r = router.clone();
        async move {
            r.oneshot(
                Request::post(&path)
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    };
    let get = |path: String| {
        let r = router.clone();
        async move {
            r.oneshot(Request::get(&path).body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
    };
    let del = |path: String| {
        let r = router.clone();
        async move {
            r.oneshot(Request::delete(&path).body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
    };
    let timeline_len = |r: axum::Router| async move {
        let j = body_json(
            r.oneshot(
                Request::get("/api/timeline?limit=50")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
        )
        .await;
        j["photos"].as_array().unwrap().len()
    };

    // Two vaults, and a name cannot be used twice.
    let paperwork = body_json(post("/api/vaults".into(), r#"{"name":"Paperwork"}"#.into()).await)
        .await["id"]
        .as_i64()
        .unwrap();
    let keepsakes = body_json(post("/api/vaults".into(), r#"{"name":"Keepsakes"}"#.into()).await)
        .await["id"]
        .as_i64()
        .unwrap();
    assert_ne!(
        post("/api/vaults".into(), r#"{"name":"Paperwork"}"#.into())
            .await
            .status(),
        StatusCode::OK
    );

    // Fill one. Its photos leave the timeline as they go in.
    for id in &ids[..3] {
        assert_eq!(
            post(
                format!("/api/vaults/{paperwork}/photos"),
                format!(r#"{{"photo_id":{id}}}"#)
            )
            .await
            .status(),
            StatusCode::OK
        );
    }
    assert_eq!(timeline_len(router.clone()).await, 1);

    // The vault is listed while sealed — the owner has to find it to open it
    // — and says how much it holds, which is the number they need before
    // answering what should become of it. What it does not give up is what
    // is in it.
    let listed = body_json(get("/api/vaults".into()).await).await;
    let v = listed["vaults"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == paperwork)
        .unwrap()
        .clone();
    assert_eq!(v["photos"], 3);
    assert_eq!(v["unlocked"], false);
    let sealed = body_json(get(format!("/api/vaults/{paperwork}")).await).await;
    assert!(sealed["photos"].as_array().unwrap().is_empty());

    // Opened, it hands over its contents and they are in the timeline again.
    assert_eq!(
        post(format!("/api/vaults/{paperwork}/unlock"), "{}".into())
            .await
            .status(),
        StatusCode::OK
    );
    let open = body_json(get(format!("/api/vaults/{paperwork}")).await).await;
    assert_eq!(open["photos"].as_array().unwrap().len(), 3);
    assert_eq!(timeline_len(router.clone()).await, 4);
    post(format!("/api/vaults/{paperwork}/lock"), "{}".into()).await;
    assert_eq!(timeline_len(router.clone()).await, 1);

    // Shared with nobody: a vault is shared by a share whose scope names it
    // (`share_api_tests`, `tessera-share`'s `vaults` tests), and there is
    // none yet.
    let listed = body_json(get("/api/vaults".into()).await).await;
    let v = listed["vaults"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == paperwork)
        .unwrap()
        .clone();
    assert_eq!(v["shared_with"], serde_json::json!([]));

    // Deleting says nothing about the photos, so it is refused.
    assert_ne!(
        del(format!("/api/vaults/{paperwork}")).await.status(),
        StatusCode::OK
    );
    assert_ne!(
        del(format!("/api/vaults/{paperwork}?contents=maybe"))
            .await
            .status(),
        StatusCode::OK
    );
    // …and "move them" with nowhere to move them to is refused too.
    assert_ne!(
        del(format!("/api/vaults/{paperwork}?contents=move_to"))
            .await
            .status(),
        StatusCode::OK
    );

    // Move them: they are in the other vault, and still out of sight.
    assert_eq!(
        del(format!(
            "/api/vaults/{paperwork}?contents=move_to&to={keepsakes}"
        ))
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(timeline_len(router.clone()).await, 1);
    assert!(get(format!("/api/vaults/{paperwork}")).await.status() == StatusCode::NOT_FOUND);
    let listed = body_json(get("/api/vaults".into()).await).await;
    assert_eq!(listed["vaults"].as_array().unwrap().len(), 1);
    assert_eq!(listed["vaults"][0]["photos"], 3);

    // Release them: back in the library, visible like any other photo.
    assert_eq!(
        del(format!("/api/vaults/{keepsakes}?contents=release"))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(timeline_len(router.clone()).await, 4);
    assert_eq!(store.count_active().unwrap(), 4);

    // Forget them: out of the library altogether — and the files on disk are
    // not this library's to delete, so they are not touched.
    let scrap = body_json(post("/api/vaults".into(), r#"{"name":"Scrap"}"#.into()).await).await
        ["id"]
        .as_i64()
        .unwrap();
    post(
        format!("/api/vaults/{scrap}/photos"),
        format!(r#"{{"photo_id":{}}}"#, ids[0]),
    )
    .await;
    let gone = body_json(del(format!("/api/vaults/{scrap}?contents=forget")).await).await;
    assert_eq!(gone["photos"], 1);
    assert_eq!(store.count_active().unwrap(), 3);
    assert!(store
        .get_photo(tessera_core::PhotoId(ids[0]))
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_vaulted_frame_is_not_in_the_burst_it_was_in() {
    use tessera_core::Quality;

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let away = store.create_vault("Private").unwrap();
    // Four frames of one burst. The third is the sharpest — and the owner has
    // put it away, which is the hard case: the frame the library would have
    // chosen is the one it is not allowed to mention.
    let base = 1_740_787_200_000i64;
    let mut frames = Vec::new();
    for i in 0..4u8 {
        let mut p = photo(i + 1, &format!("/lib/vaulted_burst_{i}.jpg"));
        p.taken_at = Some(Timestamp(base + i64::from(i) * 2_000));
        p.quality = Some(Quality::new(if i == 2 { 0.99 } else { 0.2 }, 0.5, 1.0));
        p.vault = (i == 2).then_some(away);
        frames.push(store.insert_photo(&p).unwrap());
    }
    for id in &frames {
        store.set_live_photo_pair(*id, "burst:v").unwrap();
    }
    let visible: Vec<i64> = frames
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 2)
        .map(|(_, f)| f.0)
        .collect();

    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));

    // Asking for the burst by name gives back the frames that exist, and the
    // vaulted one is not among them (Design Law 6).
    let group = body_json(
        router
            .clone()
            .oneshot(
                Request::get("/api/groups/burst:v")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let ids: Vec<i64> = group["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, visible, "a vaulted frame is not one of the frames");

    // And the burst does not count it either. A badge reading "+3" over a
    // burst the owner can only open three of is the vault leaking as
    // arithmetic: the number is how many there are, so it is three.
    for p in group["photos"].as_array().unwrap() {
        assert_eq!(p["group_size"], 3, "{p}");
    }

    // The keeper is the best frame the owner can actually see. The sharpest
    // one is vaulted, so the burst is represented by the next best.
    let keepers: Vec<i64> = group["photos"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["group_best"] == true)
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(
        keepers.len(),
        1,
        "exactly one frame stands for the burst, {keepers:?}"
    );
    assert!(
        !keepers.contains(&frames[2].0),
        "a vaulted frame never stands for the burst"
    );
}

#[tokio::test]
async fn the_daemon_serves_the_app_and_the_api_on_one_port() {
    // A built GUI, as `npm run build` would leave it.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        "<!doctype html><title>Tessera</title>",
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/app.js"), "console.log('hi')").unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store.insert_photo(&photo(1, "/x/one.jpg")).unwrap();
    let router = tessera_server::app_with_ui(
        AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects()),
        Some(dir.path().to_path_buf()),
    );

    let get = |path: &str| {
        let router = router.clone();
        let path = path.to_string();
        async move {
            router
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
    };

    // The app is at the root...
    let resp = get("/").await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&body).contains("Tessera"));

    // ...its assets are served...
    assert_eq!(get("/assets/app.js").await.status(), StatusCode::OK);

    // ...unknown paths fall through to the app rather than 404ing, so a deep
    // link opens the app instead of an error page...
    assert_eq!(get("/anything/else").await.status(), StatusCode::OK);

    // ...and none of that shadows the API or the agent endpoint.
    let resp = get("/api/overview").await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["photos"], 1);
    assert_eq!(get("/api/photos/999").await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn without_a_built_gui_the_daemon_is_still_a_daemon() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let router = tessera_server::app_with_ui(
        AppState::new(store, thumbs(), embedder(), captioner(), ocr(), objects()),
        None,
    );
    // No UI: the root is simply not found, and the API is unaffected.
    let resp = router
        .clone()
        .oneshot(Request::get("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let resp = router
        .oneshot(Request::get("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn on_this_day_groups_earlier_years_for_the_viewers_today() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let day = |y, seed: u8| {
        let mut p = photo(seed, &format!("/x/{seed}.jpg"));
        p.taken_at = Some(tessera_core::Timestamp(
            tessera_core::Timestamp::from_civil(y, 10, 14).unwrap().0 + 9 * 3_600_000,
        ));
        p
    };
    store.insert_photo(&day(2024, 1)).unwrap();
    store.insert_photo(&day(2021, 2)).unwrap();
    store.insert_photo(&day(2021, 3)).unwrap();
    store.insert_photo(&day(2026, 4)).unwrap();
    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));
    let get = |uri: &str| {
        router
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
    };

    let j = body_json(get("/api/on-this-day?date=2026-10-14").await.unwrap()).await;
    let years: Vec<(i64, usize)> = j["years"]
        .as_array()
        .unwrap()
        .iter()
        .map(|y| {
            (
                y["year"].as_i64().unwrap(),
                y["photos"].as_array().unwrap().len(),
            )
        })
        .collect();
    assert_eq!(
        years,
        vec![(2024, 1), (2021, 2)],
        "newest first; not this year"
    );

    let resp = get("/api/on-this-day?date=October").await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_forgotten_gem_is_no_longer_one_once_it_is_opened() {
    use tessera_core::{AppearanceStore, MediaKind, NewAppearance};
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let mut ids = Vec::new();
    for (seed, year) in [(1u8, 2019), (2, 2020), (3, 2026)] {
        let mut p = photo(seed, &format!("/x/{seed}.jpg"));
        p.taken_at = Some(tessera_core::Timestamp::from_civil(year, 6, 1).unwrap());
        let id = store.insert_photo(&p).unwrap();
        store
            .put_appearance(
                id,
                1,
                &NewAppearance {
                    kind: MediaKind::Photo,
                    sharpness: 0.5,
                    exposure: 0.5,
                    colorfulness: 0.5,
                    aesthetic: 0.9,
                    colors: vec![],
                },
            )
            .unwrap();
        ids.push(id.0);
    }
    let router = app(AppState::new(
        store,
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));
    let gems = || async {
        let j = body_json(
            router
                .clone()
                .oneshot(
                    Request::get("/api/forgotten-gems?date=2026-10-15")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        j["gems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["photo"]["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    let mut first = gems().await;
    first.sort();
    assert_eq!(first, vec![ids[0], ids[1]], "not this year's");

    let resp = router
        .clone()
        .oneshot(
            Request::post(format!("/api/photos/{}/viewed", ids[0]))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(gems().await, vec![ids[1]]);

    let resp = router
        .clone()
        .oneshot(
            Request::post("/api/photos/999/viewed")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

/// Faces are on without asking: they start with the daemon and find faces.
/// The agreement to share people is asked only for what leaves this
/// computer, once. Turning faces off destroys what they made and is
/// remembered across a restart, until the owner turns them on again.
#[tokio::test]
async fn faces_are_on_without_asking_and_off_stays_off() {
    let dir = tempfile::tempdir().unwrap();
    for (shade, name) in [
        (60u8, "a (face-al).png"),
        (120u8, "b (face-al) (face-bo).png"),
    ] {
        image::RgbImage::from_pixel(8, 8, image::Rgb([shade, shade, shade]))
            .save(dir.path().join(name))
            .unwrap();
    }
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    )
    .with_face_loader(Arc::new(|| {
        let d: Arc<dyn tessera_server::FaceDetector + Send + Sync> =
            Arc::new(tessera_server::MockFaceDetector::new());
        Ok(d)
    }));
    // Nowhere to keep the face key: faces cannot run.
    let keyless = app(state.clone());
    let keys = Arc::new(tessera_server::keychain::MemoryKeyring::default());
    let state = state.with_face_keyring(keys.clone());
    let mut rx = state.events.subscribe();
    state.start_enrichment();
    let router = app(state.clone());
    let call = |req: Request<Body>| {
        let router = router.clone();
        async move {
            let resp = router.oneshot(req).await.unwrap();
            let status = resp.status();
            (status, body_json(resp).await)
        }
    };
    let json_post = |uri: &str, body: String| {
        Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap()
    };
    let resp = keyless
        .oneshot(Request::post("/api/faces").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // The daemon starts: faces wait only to know where the owner lives —
    // the law there decides whether they may start by themselves.
    tessera_server::faces::resume(&state);
    let (_, j) = call(Request::get("/api/faces").body(Body::empty()).unwrap()).await;
    assert_eq!(j["paused"], "region");
    assert!(state.face_detector().is_none());
    let (status, _) = call(json_post(
        "/api/faces/region",
        r#"{"region":"nowhere"}"#.into(),
    ))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(json_post(
        "/api/faces/region",
        r#"{"region":"us-tx"}"#.into(),
    ))
    .await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..100 {
        if state.face_detector().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_, j) = call(Request::get("/api/faces").body(Body::empty()).unwrap()).await;
    assert_eq!(j["available"], true);
    assert_eq!(j["on"], true);
    assert_eq!(j["off"], serde_json::Value::Null);
    assert_eq!(j["agreed"], serde_json::Value::Null);
    assert!(j["notice"].as_str().unwrap().contains("face template"));
    assert!(j["text"].as_str().unwrap().starts_with("Share people?"));
    // Sealed from the first template, under a key kept in the keychain.
    assert_eq!(j["sealed"], true);
    assert_eq!(keys.len(), 1);
    let version = j["version"].as_str().unwrap().to_string();

    let scan = format!(
        r#"{{"path":{}}}"#,
        serde_json::json!(dir.path().to_string_lossy())
    );
    call(json_post("/api/scan", scan.clone())).await;
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("faces within 10s")
            .expect("channel open");
        if let ServerEvent::FacesComplete { faces, .. } = ev {
            if faces > 0 {
                break;
            }
        }
    }
    assert_eq!(store.face_count().unwrap(), 3);
    let al = store.list_people().unwrap()[0].cluster_id;
    call(json_post(
        &format!("/api/people/{al}/name"),
        r#"{"name":"Al"}"#.into(),
    ))
    .await;
    assert!(!tessera_core::may_share_people(store.as_ref()).unwrap());

    // Agreeing to share people: a stale page agrees to nothing.
    let (status, _) = call(json_post(
        "/api/faces/consent",
        r#"{"version":"old"}"#.into(),
    ))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(store.face_consent().unwrap().is_none());
    let (status, j) = call(json_post(
        "/api/faces/consent",
        format!(r#"{{"version":"{version}"}}"#),
    ))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(j["agreed"]["version"], version.as_str());
    assert!(tessera_core::may_share_people(store.as_ref()).unwrap());

    let (status, j) = call(Request::delete("/api/faces").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(j["on"], false);
    assert!(j["off"].is_number());
    assert_eq!(j["paused"], serde_json::Value::Null);
    assert_eq!(j["deleted"]["faces"], 3);
    assert_eq!(j["deleted"]["names"], 1);
    // The key went first: no copy of the database opens again.
    assert_eq!(j["deleted"]["key_destroyed"], true);
    assert!(keys.is_empty());
    assert_eq!(j["sealed"], false);
    assert_eq!(j["faces"], 0);
    assert_eq!(j["people"], 0);
    assert!(store.face_consent().unwrap().is_none());
    // Agreeing while faces are off agrees to nothing.
    let (status, _) = call(json_post(
        "/api/faces/consent",
        format!(r#"{{"version":"{version}"}}"#),
    ))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // And it stays off — across a restart too: nothing loads, nothing is
    // found in a photo added since.
    tessera_server::faces::resume(&state);
    image::RgbImage::from_pixel(8, 8, image::Rgb([200, 200, 200]))
        .save(dir.path().join("c (face-al).png"))
        .unwrap();
    call(json_post("/api/scan", scan.clone())).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(state.face_detector().is_none());
    assert!(!state.face_loading());
    assert_eq!(store.face_count().unwrap(), 0);
    assert!(keys.is_empty());

    // Until the owner turns them on: one press, no agreement asked.
    let (status, j) = call(Request::post("/api/faces").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(j["on"], true);
    assert_eq!(j["off"], serde_json::Value::Null);
    assert_eq!(j["agreed"], serde_json::Value::Null);
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("faces within 10s")
            .expect("channel open");
        if let ServerEvent::FacesComplete { faces, .. } = ev {
            if faces > 0 {
                break;
            }
        }
    }
    assert_eq!(store.face_count().unwrap(), 4);
}

/// The owner's side of sharing by person: naming two clusters alike asks
/// before merging; confirming and "not them" decide what a share by person
/// would send; each is a correction, and undoing it puts the faces back.
#[tokio::test]
async fn people_are_merged_on_request_confirmed_one_by_one_and_undone() {
    let dir = tempfile::tempdir().unwrap();
    // Al twice, Al seen from the side once (the stand-in detector's `al2`,
    // its own cluster), and Bo beside Al once.
    for (shade, name) in [
        (40u8, "a (face-al).png"),
        (80u8, "b (face-al) (face-bo).png"),
        (120u8, "c (face-al2).png"),
    ] {
        image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([shade, x as u8, y as u8]))
            .save(dir.path().join(name))
            .unwrap();
    }
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let state = AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    )
    .with_faces(Arc::new(tessera_server::MockFaceDetector::new()));
    let mut rx = state.events.subscribe();
    state.start_enrichment();
    let router = app(state);
    let send = |method: &str, uri: String, body: Option<serde_json::Value>| {
        let router = router.clone();
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        async move {
            let resp = router.oneshot(req).await.unwrap();
            let status = resp.status();
            let ctype = resp
                .headers()
                .get("content-type")
                .map(|v| v.to_str().unwrap().to_string());
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, ctype, bytes)
        }
    };
    let json = |r: (StatusCode, Option<String>, axum::body::Bytes)| -> serde_json::Value {
        assert!(
            r.0.is_success(),
            "{} {:?}",
            r.0,
            String::from_utf8_lossy(&r.2)
        );
        serde_json::from_slice(&r.2).unwrap()
    };

    send(
        "POST",
        "/api/scan".into(),
        Some(serde_json::json!({ "path": dir.path().to_string_lossy() })),
    )
    .await;
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("faces within 10s")
            .expect("channel open");
        if let ServerEvent::FacesComplete { faces, .. } = ev {
            if faces > 0 {
                break;
            }
        }
    }
    let people = store.list_people().unwrap();
    assert_eq!(people.len(), 3);
    let cluster_of = |photos: u64| {
        people
            .iter()
            .find(|p| p.photos == photos)
            .unwrap()
            .cluster_id
    };
    let al = cluster_of(2);
    let side = people
        .iter()
        .find(|p| {
            p.cluster_id != al
                && store.person_photos(p.cluster_id).unwrap().len() == 1
                && store
                    .faces_for(store.person_photos(p.cluster_id).unwrap()[0])
                    .unwrap()
                    .len()
                    == 1
        })
        .unwrap()
        .cluster_id;

    // --- Naming. The second "Al" is asked about, not merged by guess.
    json(
        send(
            "POST",
            format!("/api/people/{al}/name"),
            Some(serde_json::json!({ "name": "Al" })),
        )
        .await,
    );
    json(
        send(
            "POST",
            format!("/api/people/{side}/name"),
            Some(serde_json::json!({ "name": "Al side" })),
        )
        .await,
    );
    let side_key = store
        .named_people()
        .unwrap()
        .into_iter()
        .find(|p| p.cluster_id == side)
        .unwrap()
        .key;
    let asked = json(
        send(
            "POST",
            format!("/api/people/{side}/name"),
            Some(serde_json::json!({ "name": " al " })),
        )
        .await,
    );
    assert_eq!(asked["status"], "same_name");
    assert_eq!(asked["other"]["cluster_id"], al);
    assert_eq!(store.list_people().unwrap().len(), 3, "nothing changed yet");
    let merged = json(
        send(
            "POST",
            format!("/api/people/{side}/name"),
            Some(serde_json::json!({ "name": "Al", "merge": true })),
        )
        .await,
    );
    assert_eq!(merged["status"], "merged");
    assert_eq!(store.list_people().unwrap().len(), 2);
    // A share made of the side's key now holds Al's photos too.
    assert_eq!(
        store.scope_person(&side_key).unwrap().unwrap().cluster_id,
        al
    );

    // --- The share form offers Al, with a key and nothing confirmed.
    let offered = json(send("GET", "/api/share/people".into(), None).await);
    let al_key = offered["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["cluster_id"] == al)
        .unwrap()["key"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(offered["people"][0]["confirmed"], 0);
    let preview = |key: String| {
        send(
            "POST",
            "/api/share/preview".into(),
            Some(serde_json::json!({ "scope": { "include": [{ "person": key }] } })),
        )
    };
    let p = json(preview(al_key.clone()).await);
    assert_eq!(
        (p["photos"].as_u64(), p["people"]["waiting"].as_u64()),
        (Some(0), Some(3))
    );
    // Never the owner's name for them: a share of someone is called only
    // what the owner writes (Design Law 7).
    assert_eq!(p["name"], "Someone");

    // --- Confirming, one face; then "not them" on another.
    let faces = json(send("GET", format!("/api/people/{al}/faces"), None).await);
    let ids: Vec<i64> = faces["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_i64().unwrap())
        .collect();
    assert_eq!((ids.len(), faces["unconfirmed"].as_u64()), (3, Some(3)));
    let done = json(
        send(
            "POST",
            format!("/api/people/{al}/confirm"),
            Some(serde_json::json!({ "faces": [ids[0]] })),
        )
        .await,
    );
    assert_eq!(done["confirmed"], 1);
    let p = json(preview(al_key.clone()).await);
    assert_eq!(
        (p["photos"].as_u64(), p["people"]["waiting"].as_u64()),
        (Some(1), Some(2))
    );
    json(send("POST", format!("/api/faces/{}/not-them", ids[1]), None).await);
    let p = json(preview(al_key.clone()).await);
    assert_eq!(
        (p["photos"].as_u64(), p["people"]["waiting"].as_u64()),
        (Some(1), Some(1))
    );

    // --- The face itself, to check by.
    let (status, ctype, bytes) = send("GET", format!("/api/faces/{}/crop", ids[0]), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ctype.as_deref(), Some("image/jpeg"));
    assert!(image::load_from_memory(&bytes).is_ok());

    // --- Each was a correction; undone, the faces go back.
    let corrections = json(send("GET", "/api/corrections".into(), None).await);
    let find = |prefix: &str| -> i64 {
        corrections["corrections"]
            .as_array()
            .unwrap()
            .iter()
            // Newest first: the one just made.
            .find(|c| c["target"].as_str().unwrap().starts_with(prefix))
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    json(
        send(
            "DELETE",
            format!("/api/corrections/{}", find("face:")),
            None,
        )
        .await,
    );
    let p = json(preview(al_key.clone()).await);
    assert_eq!(p["people"]["waiting"], 2, "the face is Al's again");
    json(
        send(
            "DELETE",
            format!("/api/corrections/{}", find("faces:")),
            None,
        )
        .await,
    );
    assert_eq!(json(preview(al_key.clone()).await)["photos"], 0);
    let merge = corrections["corrections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| {
            c["after_json"]
                .as_str()
                .is_some_and(|a| a.contains("merged_into"))
        })
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    json(send("DELETE", format!("/api/corrections/{merge}"), None).await);
    assert_eq!(store.list_people().unwrap().len(), 3, "the merge is undone");
    assert_eq!(
        store.scope_person(&side_key).unwrap().unwrap().cluster_id,
        side
    );
    assert_eq!(
        store
            .list_people()
            .unwrap()
            .iter()
            .find(|p| p.cluster_id == side)
            .unwrap()
            .display_name
            .as_deref(),
        Some("Al side"),
        "and it has the name it had before"
    );
}

/// The face layer, guarded at the door: a page that rebinds its own name to
/// this machine reads nothing; nothing the API says about people is kept by
/// the browser; nobody but the owner's own screens writes the corrections
/// whose undo moves faces; and kept face data can always be deleted, even
/// with no detector to run.
#[tokio::test]
async fn the_face_layer_is_guarded_at_the_door() {
    use tessera_core::{BrainStore, NewFace};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.png");
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([90, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let tessera_index::Outcome::Imported(p) = tessera_index::Indexer::new(store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("imports");
    };
    store
        .put_faces(
            p,
            1,
            &[NewFace {
                bbox: "[4,4,20,20]".into(),
                embedding: vec![1.0, 0.0],
            }],
        )
        .unwrap();
    let face = store.faces_for(p).unwrap()[0].id.0;
    store.assign_cluster(tessera_core::FaceId(face), 1).unwrap();
    store.name_person(1, "Al").unwrap();
    // Agreed once, to words since changed: the agreement still stands.
    store.set_owner_region("other").unwrap();
    store.record_face_consent("an older wording").unwrap();
    assert!(tessera_core::may_share_people(store.as_ref()).unwrap());
    // No detector this build: what is kept must still be deletable.
    let state = AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    );
    let router = app(state);
    let send = |req: Request<Body>| {
        let router = router.clone();
        async move { router.oneshot(req).await.unwrap() }
    };

    // DNS rebinding: same-origin to the browser, so no Origin header — but
    // the Host it was sent to is not this machine.
    for uri in [
        "/api/people",
        &format!("/api/faces/{face}/crop"),
        "/api/circles",
    ] {
        let resp = send(
            Request::get(uri)
                .header("host", "photos.attacker.example:4321")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{uri}");
        let j = body_json(resp).await;
        assert!(!j.to_string().contains("Al"), "{j}");
    }

    // From this machine, the owner's screen reads them — and nothing that
    // names people or shows a face is kept by the browser.
    let resp = send(
        Request::get("/api/people")
            .header("host", "127.0.0.1:4321")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["cache-control"], "no-store");
    assert!(body_json(resp).await.to_string().contains("Al"));
    let resp = send(
        Request::get(format!("/api/faces/{face}/crop"))
            .header("host", "localhost:4321")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["cache-control"], "no-store");

    // The corrections whose undo moves faces, names people, empties an
    // album or trashes a photo are written only by the screens that make
    // them.
    for target in [
        "face:1",
        "faces:1",
        "person:1",
        "suggestion:faded:x",
        "rescue:1",
        "sensitivity:1",
    ] {
        let resp = send(
            Request::post("/api/corrections")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "target": target, "before": { "cluster": 1, "confirmed": true }, "after": { "cluster": 9 } })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{target}");
    }
    assert!(store.corrections_for("").unwrap().is_empty());

    // No detector built in: kept, said so, and deletable.
    let j = body_json(send(Request::get("/api/faces").body(Body::empty()).unwrap()).await).await;
    assert_eq!(j["on"], false);
    assert_eq!(j["paused"], "not_built");
    assert_eq!(j["agreed"]["version"], "an older wording");
    assert_eq!(j["kept"], true);
    assert_eq!(j["faces"], 1);
    let resp = send(Request::delete("/api/faces").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let j = body_json(resp).await;
    assert_eq!(j["deleted"]["faces"], 1);
    assert_eq!(j["deleted"]["names"], 1);
    assert_eq!(j["kept"], false);
    assert_eq!(j["paused"], serde_json::Value::Null);
    assert!(store.face_consent().unwrap().is_none());
}

/// The face key across restarts: loaded from the keychain at every start;
/// a locked keychain pauses faces, and they can still be turned off —
/// the key then destroyed at the next start it can be; a key the keychain
/// lost loses only the templates, never the names.
#[tokio::test]
async fn the_face_key_lives_in_the_keychain_across_restarts() {
    use std::sync::atomic::Ordering;
    use tessera_server::keychain::MemoryKeyring;

    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([70, 70, 70]))
        .save(dir.path().join("a (face-al).png"))
        .unwrap();
    let db = dir.path().join("t.db");
    let keys = Arc::new(MemoryKeyring::default());
    let daemon = |keys: Arc<MemoryKeyring>| {
        let store = Arc::new(SqliteStore::open(&db).unwrap());
        store.set_owner_region("other").unwrap();
        let state = AppState::new(
            store.clone(),
            thumbs(),
            embedder(),
            captioner(),
            ocr(),
            objects(),
        )
        .with_face_loader(Arc::new(|| {
            let d: Arc<dyn tessera_server::FaceDetector + Send + Sync> =
                Arc::new(tessera_server::MockFaceDetector::new());
            Ok(d)
        }))
        .with_face_keyring(keys);
        tessera_server::faces::resume(&state);
        // Faces load in the background at start; wait them out.
        while state.face_loading() {
            std::thread::sleep(Duration::from_millis(10));
        }
        (store, state)
    };
    let json_post = |uri: &str, body: String| {
        Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap()
    };
    let status = |state: &AppState| {
        let router = app(state.clone());
        async move {
            body_json(
                router
                    .oneshot(Request::get("/api/faces").body(Body::empty()).unwrap())
                    .await
                    .unwrap(),
            )
            .await
        }
    };

    // On from the first start, a photo scanned, its person named.
    let (store, state) = daemon(keys.clone());
    assert!(state.face_detector().is_some());
    let mut rx = state.events.subscribe();
    state.start_enrichment();
    app(state.clone())
        .oneshot(json_post(
            "/api/scan",
            serde_json::json!({ "path": dir.path().to_string_lossy() }).to_string(),
        ))
        .await
        .unwrap();
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("faces within 10s")
            .expect("channel open");
        if let ServerEvent::FacesComplete { faces, .. } = ev {
            if faces > 0 {
                break;
            }
        }
    }
    let al = store.list_people().unwrap()[0].cluster_id;
    store.name_person(al, "Al").unwrap();
    let template = store.all_face_embeddings().unwrap()[0].embedding.clone();
    drop((store, state));

    // A restart: the key comes back from the keychain.
    let (store, state) = daemon(keys.clone());
    assert!(state.face_detector().is_some());
    assert_eq!(store.all_face_embeddings().unwrap()[0].embedding, template);
    drop((store, state));

    // The keychain lost it: the templates are let go, Al is not.
    keys.clear();
    let (store, state) = daemon(keys.clone());
    assert!(state.face_detector().is_some(), "a new key, and on");
    assert_eq!(keys.len(), 1);
    assert!(store.all_face_embeddings().unwrap().is_empty());
    let faces = store.person_faces(al).unwrap();
    assert!(faces[0].earlier, "waiting to be found again");
    assert!(store
        .list_people()
        .unwrap()
        .iter()
        .any(|p| p.display_name.as_deref() == Some("Al")));
    drop((store, state));

    // Locked at start: paused — nothing scanned, nothing written in the
    // clear — and still deletable.
    keys.unavailable.store(true, Ordering::SeqCst);
    let (store, state) = daemon(keys.clone());
    assert!(state.face_detector().is_none());
    assert!(!store.face_key_loaded());
    let j = status(&state).await;
    assert_eq!(j["paused"], "key_unavailable");
    assert_eq!(j["kept"], true);
    let resp = app(state.clone())
        .oneshot(Request::delete("/api/faces").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["deleted"]["key_destroyed"], false);
    assert_eq!(store.face_count().unwrap(), 0);
    assert_eq!(keys.len(), 1, "the keychain would not let go of it yet");
    drop((store, state));

    // Unlocked: the next start destroys it.
    keys.unavailable.store(false, Ordering::SeqCst);
    let (_store, _state) = daemon(keys.clone());
    assert!(keys.is_empty());
}

/// The owner's word on a photo's tier (spec §9.1: automatic, overridable):
/// set from their screen, on the record, undone back to what it was — and
/// never onto a vaulted photo.
#[tokio::test]
async fn the_owner_sets_a_photos_tier_and_takes_it_back() {
    use tessera_core::{BrainStore, SensitivityTier, VaultStore};

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let p = store.insert_photo(&photo(1, "/lib/passport.jpg")).unwrap();
    store
        .set_sensitivity(p, SensitivityTier::Sensitive)
        .unwrap();
    let router = app(AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    ));
    let set = |id: i64, tier: &str| {
        Request::put(format!("/api/photos/{id}/sensitivity"))
            .header("content-type", "application/json")
            .body(Body::from(serde_json::json!({ "tier": tier }).to_string()))
            .unwrap()
    };
    let tier = |store: &SqliteStore| store.get_photo(p).unwrap().unwrap().sensitivity_tier;

    let resp = router.clone().oneshot(set(p.0, "personal")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(tier(&store), SensitivityTier::Personal);
    assert!(tessera_core::store::owner_tiered(store.as_ref(), p).unwrap());
    let said = store.corrections_for("sensitivity:").unwrap();
    assert_eq!(said.len(), 1);

    // A vault is not a tier.
    let resp = router.clone().oneshot(set(p.0, "vaulted")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // Undone: sensitive again, and no longer the owner's word.
    let resp = router
        .clone()
        .oneshot(
            Request::delete(format!("/api/corrections/{}", said[0].id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(tier(&store), SensitivityTier::Sensitive);
    assert!(!tessera_core::store::owner_tiered(store.as_ref(), p).unwrap());

    // A photo in a vault keeps the vault's rules.
    let v = store.create_vault("Private").unwrap();
    store.put_in_vault(p, Some(v)).unwrap();
    let resp = router
        .clone()
        .oneshot(set(p.0, "public-ish"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// Where the owner lives decides whether faces start by themselves: in
/// Illinois they wait until the owner confirms the consent of the people in
/// their photos is theirs to get. People never named are destroyed on
/// schedule; a person is forgotten whole at the owner's word, or exported
/// without a template; and the record of what was destroyed — dates and
/// counts, no names — outlives turning faces off.
#[tokio::test]
async fn faces_follow_the_law_where_the_owner_lives_and_keep_their_schedule() {
    let dir = tempfile::tempdir().unwrap();
    for (shade, name) in [
        (60u8, "a (face-al).png"),
        (120u8, "b (face-al) (face-bo).png"),
    ] {
        image::RgbImage::from_pixel(8, 8, image::Rgb([shade, shade, shade]))
            .save(dir.path().join(name))
            .unwrap();
    }
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let keys = Arc::new(tessera_server::keychain::MemoryKeyring::default());
    let state = AppState::new(
        store.clone(),
        thumbs(),
        embedder(),
        captioner(),
        ocr(),
        objects(),
    )
    .with_face_loader(Arc::new(|| {
        let d: Arc<dyn tessera_server::FaceDetector + Send + Sync> =
            Arc::new(tessera_server::MockFaceDetector::new());
        Ok(d)
    }))
    .with_face_keyring(keys.clone());
    let mut rx = state.events.subscribe();
    state.start_enrichment();
    let router = app(state.clone());
    let call = |req: Request<Body>| {
        let router = router.clone();
        async move {
            let resp = router.oneshot(req).await.unwrap();
            let status = resp.status();
            let disposition = resp
                .headers()
                .get("content-disposition")
                .map(|v| v.to_str().unwrap().to_string());
            let body = body_json(resp).await;
            (status, body, disposition)
        }
    };
    let post = |uri: &str, body: String| {
        Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap()
    };

    // Illinois: off, and nothing turns them on but the owner taking on the
    // consent of the people in their photos.
    let (_, j, _) = call(post("/api/faces/region", r#"{"region":"us-il"}"#.into())).await;
    assert_eq!(j["paused"], "illinois");
    assert!(j["responsibility_text"]
        .as_str()
        .unwrap()
        .contains("Biometric Information Privacy Act"));
    assert!(j["policy"]
        .as_str()
        .unwrap()
        .contains("How long it is kept"));
    assert!(!tessera_core::faces_on(store.as_ref()).unwrap());
    let (status, _, _) = call(Request::post("/api/faces").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = call(post(
        "/api/faces/responsible",
        r#"{"version":"old"}"#.into(),
    ))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(state.face_detector().is_none());
    let version = j["responsibility_version"].as_str().unwrap().to_string();
    let (status, j, _) = call(post(
        "/api/faces/responsible",
        format!(r#"{{"version":"{version}"}}"#),
    ))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(j["responsible"]["version"], version.as_str());
    for _ in 0..100 {
        if state.face_detector().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(state.face_detector().is_some());
    call(post(
        "/api/scan",
        serde_json::json!({ "path": dir.path().to_string_lossy() }).to_string(),
    ))
    .await;
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("faces within 10s")
            .expect("channel open");
        if let ServerEvent::FacesComplete { faces, .. } = ev {
            if faces > 0 {
                break;
            }
        }
    }
    assert_eq!(store.face_count().unwrap(), 3);
    let clusters: Vec<i64> = store
        .list_people()
        .unwrap()
        .iter()
        .map(|p| p.cluster_id)
        .collect();
    let al = *clusters
        .iter()
        .find(|c| store.person_faces(**c).unwrap().len() == 2)
        .unwrap();
    store.name_person(al, "Al").unwrap();

    // Exported for them: their name and photos — never a template, never
    // where the face is.
    let (status, export, disposition) = call(
        Request::get(format!("/api/people/{al}/export"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(disposition.unwrap().starts_with("attachment"));
    assert_eq!(export["name"], "Al");
    assert_eq!(export["photos"].as_array().unwrap().len(), 2);
    let text = export.to_string();
    assert!(!text.contains("bbox") && !text.contains("embedding"));

    // The schedule: Bo was never named, so once the retention period has
    // passed since he was last found, his face goes; Al stays.
    let later = tessera_core::Timestamp(tessera_core::Timestamp::now().0 + 86_400_000);
    assert_eq!(store.expire_unnamed_faces(later).unwrap(), 1);
    assert_eq!(store.face_count().unwrap(), 2);
    // A retention of a year runs it now too — and finds nothing more due.
    let (_, j, _) = call(post("/api/faces/retention", r#"{"years":1}"#.into())).await;
    assert_eq!(j["retention_years"], 1);
    assert_eq!(j["expired"], 0);
    let (status, _, _) = call(post("/api/faces/retention", r#"{"years":7}"#.into())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Forgotten at the owner's word: every face, the name, and the record
    // says so.
    let (status, j, _) = call(post(&format!("/api/people/{al}/forget"), String::new())).await;
    assert_eq!(status, StatusCode::OK, "{j}");
    assert_eq!(j["forgotten"]["templates"], 2);
    assert_eq!(store.face_count().unwrap(), 0);
    assert!(store.named_people().unwrap().is_empty());

    // Faces off: the statement goes with everything else; the record of
    // what was destroyed stays — and names no one.
    call(Request::delete("/api/faces").body(Body::empty()).unwrap()).await;
    assert!(store.faces_responsibility().unwrap().is_none());
    let (_, j, _) = call(Request::get("/api/faces").body(Body::empty()).unwrap()).await;
    let reasons: Vec<&str> = j["destroyed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["reason"].as_str().unwrap())
        .collect();
    assert_eq!(
        reasons,
        ["person", "schedule"],
        "faces off had nothing left to destroy"
    );
    assert!(!j["destroyed"].to_string().contains("Al"));
    // And in Illinois, on again means taking it on again.
    let (status, _, _) = call(Request::post("/api/faces").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
