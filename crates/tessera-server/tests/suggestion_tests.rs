//! Surfacing through the owner's API (spec §10.4): offered, taken, undone.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;

use tessera_core::{
    AlbumId, AlbumStore, BrainStore, ContentHash, FaceStore, NewFace, NewPhoto, PhotoStore,
    Timestamp,
};
use tessera_server::{
    app, AppState, MockCaptioner, MockEmbedder, MockObjectDetector, MockOcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

async fn call(
    router: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let resp = router.clone().oneshot(request).await.unwrap();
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
async fn a_suggestion_is_offered_taken_and_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("t.db")).unwrap());
    // Grandpa (1), last photographed in 2016, in nine photos none opened.
    for i in 0..9u8 {
        let mut p = NewPhoto::new(
            ContentHash::from_bytes([i + 1; 32]),
            format!("/lib/{i}.jpg"),
            "image/jpeg",
        );
        p.taken_at = Timestamp::from_civil(2012 + i64::from(i / 2), 7, 4);
        let id = store.insert_photo(&p).unwrap();
        store
            .put_faces(
                id,
                1,
                &[NewFace {
                    bbox: "[0,0,20,20]".into(),
                    embedding: vec![1.0],
                }],
            )
            .unwrap();
        let f = store.faces_for(id).unwrap()[0].id;
        store.assign_cluster(f, 1).unwrap();
    }
    store.name_person(1, "Grandpa").unwrap();
    let state = AppState::new(
        store.clone(),
        ThumbnailCache::new(dir.path().join("thumbs"), 128),
        Arc::new(MockEmbedder::new()),
        Arc::new(MockCaptioner::new()),
        Arc::new(MockOcrReader::new()),
        Arc::new(MockObjectDetector::new()),
    );
    let router = app(state);

    // Paused — no agreement on record to the consent as it reads now —
    // nothing about people is offered.
    let (_, got) = call(&router, "GET", "/api/suggestions", None).await;
    assert!(!got.to_string().contains("Grandpa"), "{got}");
    store
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();

    let (_, got) = call(&router, "GET", "/api/suggestions", None).await;
    let s = &got["suggestions"][0];
    assert_eq!(s["kind"], "faded");
    assert_eq!(s["title"], "Grandpa");
    assert_eq!(
        s["sentence"],
        "9 photos of Grandpa, 2012–2016 — the last from 2016, and none opened here. An album of them?"
    );
    let key = s["key"].as_str().unwrap().to_string();

    let (status, made) = call(
        &router,
        "POST",
        "/api/suggestions/answer",
        Some(json!({ "key": key, "yes": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let album = AlbumId(made["album"].as_i64().unwrap());
    assert_eq!(store.album_photos(album).unwrap().len(), 9);
    let (_, got) = call(&router, "GET", "/api/suggestions", None).await;
    assert_eq!(got["suggestions"], json!([]));
    let (status, _) = call(
        &router,
        "POST",
        "/api/suggestions/answer",
        Some(json!({ "key": key, "yes": true })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "answered already");

    // Undone from Corrections: the album goes, the suggestion comes back.
    let c = store.corrections_for("suggestion:").unwrap().remove(0);
    let (status, _) = call(
        &router,
        "DELETE",
        &format!("/api/corrections/{}", c.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(store.get_album(album).unwrap().is_none());
    let (_, got) = call(&router, "GET", "/api/suggestions", None).await;
    assert_eq!(got["suggestions"][0]["key"], json!(key));
}
