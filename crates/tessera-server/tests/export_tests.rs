//! Exports and receipts through the owner's API (spec §13.2, §14.1): an
//! export is made beside the library, listed, checked and deleted; every
//! photo gets the hub's receipt, and the receipt says when the file is no
//! longer the one that was taken in.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use image::{Rgb, RgbImage};
use serde_json::{json, Value};
use tower::ServiceExt;

use tessera_core::{CaptionStore, PhotoId, ReceiptStore, VaultStore};
use tessera_index::{Indexer, Outcome};
use tessera_server::{
    app, AppState, MockCaptioner, MockEmbedder, MockObjectDetector, MockOcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

struct Library {
    router: Router,
    state: AppState,
    dir: tempfile::TempDir,
}

fn library() -> Library {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let state = AppState::new(
        store,
        ThumbnailCache::new(dir.path().join("thumbs"), 384),
        Arc::new(MockEmbedder::new()),
        Arc::new(MockCaptioner::new()),
        Arc::new(MockOcrReader::new()),
        Arc::new(MockObjectDetector::new()),
    )
    .with_exports(dir.path().join("exports"));
    Library {
        router: app(state.clone()),
        state,
        dir,
    }
}

fn photo(l: &Library, name: &str, shade: u8) -> PhotoId {
    let path = l.dir.path().join(name);
    RgbImage::from_fn(48, 32, |x, y| Rgb([shade, (x * 5) as u8, (y * 7) as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(id) = Indexer::new(l.state.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("{name} imports");
    };
    id
}

async fn call(l: &Library, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.map_or_else(String::new, |b| b.to_string())))
        .unwrap();
    let resp = l.router.clone().oneshot(request).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn an_export_is_made_listed_checked_and_deleted() {
    let l = library();
    let a = photo(&l, "a.png", 10);
    photo(&l, "b.png", 200);
    l.state
        .store
        .put_caption(a, "moondream2", 1, "A gradient of greens.")
        .unwrap();

    // Before the library has a key of its own, there is nothing to sign with.
    let (status, _) = call(&l, "POST", "/api/exports", Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    l.state.hub_key(&l.dir.path().join("hub.key")).unwrap();

    let (status, made) = call(
        &l,
        "POST",
        "/api/exports",
        Some(json!({ "pictures": true, "usage": "family-use" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let name = made["name"].as_str().unwrap().to_string();
    assert_eq!(made["report"]["manifest"]["photos"], 2);
    assert_eq!(made["report"]["manifest"]["pictures"], 1);
    assert_eq!(made["report"]["manifest"]["usage"], "family-use");
    let dir = l.dir.path().join("exports").join(&name);
    assert!(dir.join("manifest.sig").is_file());
    // Receipts were signed on the way: both photos have theirs in it.
    let receipts = std::fs::read_to_string(dir.join("receipts.jsonl")).unwrap();
    assert_eq!(receipts.lines().count(), 2);

    let (_, listed) = call(&l, "GET", "/api/exports", None).await;
    assert_eq!(listed["exports"][0]["name"], name.as_str());
    assert_eq!(listed["exports"][0]["by_this_hub"], true);

    let (status, checked) = call(&l, "GET", &format!("/api/exports/{name}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(checked["ok"], true, "{checked}");

    // Touched after signing, it no longer checks out.
    std::fs::write(dir.join("captions.jsonl"), "{}\n").unwrap();
    let (_, checked) = call(&l, "GET", &format!("/api/exports/{name}"), None).await;
    assert_eq!(checked["ok"], false);

    // A name is a folder inside the exports folder, or nothing.
    for bad in ["..", "thumbs", "%2e%2e", "2025x"] {
        let (status, _) = call(&l, "DELETE", &format!("/api/exports/{bad}"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad}");
    }
    assert!(l.dir.path().join("tessera.db").exists());

    let (status, _) = call(&l, "DELETE", &format!("/api/exports/{name}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!dir.exists());
    let (_, listed) = call(&l, "GET", "/api/exports", None).await;
    assert_eq!(listed["exports"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn every_photo_gets_a_receipt_that_notices_a_changed_file() {
    let l = library();
    let a = photo(&l, "a.png", 10);
    let b = photo(&l, "b.png", 200);
    l.state.hub_key(&l.dir.path().join("hub.key")).unwrap();

    // The enrichment worker signs them, unasked.
    l.state.start_enrichment();
    l.state.nudge_enrichment();
    for _ in 0..200 {
        if l.state.store.count_needing_receipt().unwrap() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(l.state.store.count_needing_receipt().unwrap(), 0);

    let (_, all) = call(&l, "GET", "/api/receipts", None).await;
    assert_eq!(all["receipts"], 2);
    assert_eq!(all["owed"], 0);
    let root = all["root"].as_str().unwrap().to_string();
    assert_eq!(root.len(), 64);

    let (status, r) = call(&l, "GET", &format!("/api/photos/{}/receipt", a.0), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(r["signed"], true);
    assert_eq!(r["by_this_hub"], true);
    assert_eq!(r["file"], "same");
    assert_eq!(r["receipt"]["hub"], all["hub"]);

    // The file is edited where it lies: the receipt still stands, and says so.
    std::fs::write(l.dir.path().join("a.png"), b"something else").unwrap();
    let (_, r) = call(&l, "GET", &format!("/api/photos/{}/receipt", a.0), None).await;
    assert_eq!(r["signed"], true);
    assert_eq!(r["file"], "changed");
    std::fs::remove_file(l.dir.path().join("a.png")).unwrap();
    let (_, r) = call(&l, "GET", &format!("/api/photos/{}/receipt", a.0), None).await;
    assert_eq!(r["file"], "missing");

    // A photo in a closed vault has no receipt to show.
    let vault = l.state.store.create_vault("Private").unwrap();
    l.state.store.put_in_vault(b, Some(vault)).unwrap();
    l.state.store.lock_vault(vault).unwrap();
    let (status, _) = call(&l, "GET", &format!("/api/photos/{}/receipt", b.0), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A third photo moves the root: it stands for all of them.
    photo(&l, "c.png", 90);
    l.state.nudge_enrichment();
    for _ in 0..200 {
        if l.state.store.count_needing_receipt().unwrap() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (_, all) = call(&l, "GET", "/api/receipts", None).await;
    assert_eq!(all["receipts"], 3);
    assert_ne!(all["root"].as_str().unwrap(), root);
}
