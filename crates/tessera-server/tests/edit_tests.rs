//! The draft-and-confirm loop (spec §8.3) through the daemon: an agent
//! composes, the owner decides, and the original never changes.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use tessera_core::{
    ContentHash, EditStore, NewPhoto, PhotoId, PhotoStore, PolicyStore, SensitivityTier, Timestamp,
    VaultStore,
};
use tessera_server::{
    app, AppState, Captioner, Embedder, MockCaptioner, MockEmbedder, MockObjectDetector,
    MockOcrReader, ObjectDetector, OcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

struct Library {
    router: axum::Router,
    store: Arc<SqliteStore>,
    _dir: tempfile::TempDir,
}

/// A library holding one real photograph on disk.
fn library() -> (Library, PhotoId, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mom.png");
    let mut img = image::RgbImage::new(480, 360);
    let mut seed = 0x1234_5678u32;
    for (x, y, px) in img.enumerate_pixels_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let n = ((seed >> 16) & 0x3f) as u8;
        *px = image::Rgb([90 + n, 120 + (x % 40) as u8, 150 + (y % 40) as u8]);
    }
    img.save(&path).unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let mut new = NewPhoto::new(
        ContentHash::from_bytes([7; 32]),
        path.to_string_lossy().to_string(),
        "image/png",
    );
    new.taken_at = Some(Timestamp(1_740_787_200_000));
    let id = store.insert_photo(&new).unwrap();

    let state = AppState::new(
        store.clone(),
        ThumbnailCache::new(dir.path().join("thumbs"), 128),
        Arc::new(MockEmbedder::new()) as Arc<dyn Embedder + Send + Sync>,
        Arc::new(MockCaptioner::new()) as Arc<dyn Captioner + Send + Sync>,
        Arc::new(MockOcrReader::new()) as Arc<dyn OcrReader + Send + Sync>,
        Arc::new(MockObjectDetector::new()) as Arc<dyn ObjectDetector + Send + Sync>,
    )
    .with_workshop(dir.path().join("tessera-edits"));

    (
        Library {
            router: app(state),
            store,
            _dir: dir,
        },
        id,
        path,
    )
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// Call an MCP tool over HTTP as `agent`, returning `(is_error, payload)`.
async fn tool(lib: &Library, agent: &str, name: &str, args: Value) -> (bool, Value) {
    let message = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args },
    });
    let resp = lib
        .router
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("content-type", "application/json")
                .header("x-tessera-agent", agent)
                .body(Body::from(message.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    let result = &j["result"];
    let text = result["content"][0]["text"].as_str().unwrap();
    (
        result["isError"].as_bool().unwrap_or(false),
        serde_json::from_str(text).unwrap_or(Value::String(text.to_string())),
    )
}

#[tokio::test]
async fn an_agent_drafts_the_owner_keeps_and_the_original_is_untouched() {
    let (lib, photo, path) = library();
    let original = std::fs::read(&path).unwrap();

    // The agent composes — nothing is saved, and it says so.
    let (err, draft) = tool(
        &lib,
        "claude",
        "preview_edit",
        json!({
            "photo_id": photo.0,
            "ops": [{ "op": "caption", "text": "when mom says five minutes", "position": "bottom", "size": "large" }],
        }),
    )
    .await;
    assert!(!err, "{draft}");
    assert_eq!(draft["saved"], false);
    assert_eq!(draft["source_photo_id"], photo.0);
    let token = draft["token"].as_str().unwrap().to_string();
    assert_eq!(lib.store.count().unwrap(), 1, "drafting added no photo");

    // "bigger, lower" — iterating costs nothing and keeps nothing.
    let (err, smaller) = tool(
        &lib,
        "claude",
        "preview_edit",
        json!({
            "photo_id": photo.0,
            "ops": [{ "op": "caption", "text": "when mom says five minutes", "position": "top", "size": "small" }],
        }),
    )
    .await;
    assert!(!err);
    assert_ne!(smaller["token"], draft["token"]);
    assert_eq!(lib.store.count().unwrap(), 1);

    // The owner can look at the draft before deciding.
    let resp = lib
        .router
        .clone()
        .oneshot(
            Request::get(format!("/api/edits/{token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get("content-type").unwrap(),
        "image/png",
        "a PNG source drafts losslessly"
    );

    // The owner keeps it — the human half of draft-and-confirm.
    let resp = lib
        .router
        .clone()
        .oneshot(
            Request::post(format!("/api/edits/{token}/commit"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let kept = body_json(resp).await;
    let new_id = PhotoId(kept["photo_id"].as_i64().unwrap());
    assert_ne!(new_id, photo);

    // The law: the original file is byte-for-byte what it was.
    assert_eq!(std::fs::read(&path).unwrap(), original);
    // And the edit is a separate file, in the library's own storage.
    let kept_path = kept["file_path"].as_str().unwrap();
    assert!(kept_path.contains("tessera-edits"), "{kept_path}");
    assert!(!kept_path.starts_with(path.parent().unwrap().join("mom").to_str().unwrap()));

    // Provenance: what it came from, what was done, who asked.
    let derivation = lib.store.derivation_of(new_id).unwrap().unwrap();
    assert_eq!(derivation.source_id, photo);
    assert_eq!(derivation.created_by, "owner");
    assert!(derivation.ops_json.contains("five minutes"));
    assert_eq!(
        lib.store.derivatives_of(photo).unwrap().len(),
        1,
        "the original knows what was made from it"
    );

    // The edit sits beside its original in time, not at the top of the library.
    let new_photo = lib.store.get_photo(new_id).unwrap().unwrap();
    assert_eq!(new_photo.taken_at, Some(Timestamp(1_740_787_200_000)));

    // Details expose the lineage, so nothing made can pass as captured.
    let resp = lib
        .router
        .clone()
        .oneshot(
            Request::get(format!("/api/photos/{}", new_id.0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let details = body_json(resp).await;
    assert_eq!(details["derived_from"]["source_id"], photo.0);
}

#[tokio::test]
async fn committing_is_denied_until_the_owner_grants_it() {
    let (lib, photo, _path) = library();

    let (_, draft) = tool(
        &lib,
        "scraper",
        "preview_edit",
        json!({
            "photo_id": photo.0,
            "ops": [{ "op": "caption", "text": "mine now" }],
        }),
    )
    .await;
    let token = draft["token"].as_str().unwrap().to_string();

    // Drafting is fine; keeping is a write, and writes ask (spec §8.2).
    let (err, refusal) = tool(&lib, "scraper", "commit_edit", json!({ "token": token })).await;
    assert!(err);
    assert!(
        refusal.as_str().unwrap().contains("permission denied"),
        "{refusal}"
    );
    assert_eq!(lib.store.count().unwrap(), 1, "nothing was written");

    // Once the owner grants it, the same agent can keep an edit — and the
    // library records that this agent, not the owner, made it.
    lib.store.set_grant("scraper", "commit_edit", true).unwrap();
    let (err, kept) = tool(&lib, "scraper", "commit_edit", json!({ "token": token })).await;
    assert!(!err, "{kept}");
    assert_eq!(kept["saved"], true);
    let new_id = PhotoId(kept["photo_id"].as_i64().unwrap());
    assert_eq!(
        lib.store.derivation_of(new_id).unwrap().unwrap().created_by,
        "scraper"
    );
}

#[tokio::test]
async fn sensitivity_travels_with_an_edit() {
    let (lib, photo, _path) = library();
    // A document, auto-tiered by Pass 2 or chosen by the owner.
    lib.store
        .set_sensitivity(photo, SensitivityTier::Sensitive)
        .unwrap();

    let (_, draft) = tool(
        &lib,
        "claude",
        "preview_edit",
        json!({ "photo_id": photo.0, "ops": [{ "op": "caption", "text": "note to self" }] }),
    )
    .await;
    let token = draft["token"].as_str().unwrap();

    let resp = lib
        .router
        .clone()
        .oneshot(
            Request::post(format!("/api/edits/{token}/commit"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let kept = body_json(resp).await;
    let new_id = PhotoId(kept["photo_id"].as_i64().unwrap());

    // A caption over a sensitive photo is still sensitive: the edit must not
    // be a way to launder something out of its tier (spec §9.1).
    assert_eq!(
        lib.store
            .get_photo(new_id)
            .unwrap()
            .unwrap()
            .sensitivity_tier,
        SensitivityTier::Sensitive
    );
}

#[tokio::test]
async fn vaulted_photos_cannot_be_edited_and_drafts_can_be_thrown_away() {
    let (lib, photo, _path) = library();

    let (_, draft) = tool(
        &lib,
        "claude",
        "preview_edit",
        json!({ "photo_id": photo.0, "ops": [{ "op": "caption", "text": "bye" }] }),
    )
    .await;
    let token = draft["token"].as_str().unwrap().to_string();

    // Discarding removes it; discarding again says there was nothing there.
    let (err, out) = tool(&lib, "claude", "discard_edit", json!({ "token": token })).await;
    assert!(!err);
    assert_eq!(out["discarded"], true);
    let (_, out) = tool(&lib, "claude", "discard_edit", json!({ "token": token })).await;
    assert_eq!(out["discarded"], false);
    // …and a discarded draft can never be committed.
    lib.store.set_grant("claude", "commit_edit", true).unwrap();
    let (err, _) = tool(&lib, "claude", "commit_edit", json!({ "token": token })).await;
    assert!(err);

    // A photo in a sealed vault is not editable, because it is not there.
    let away = lib.store.create_vault("Private").unwrap();
    lib.store.put_in_vault(photo, Some(away)).unwrap();
    let (err, refusal) = tool(
        &lib,
        "claude",
        "preview_edit",
        json!({ "photo_id": photo.0, "ops": [{ "op": "caption", "text": "hello" }] }),
    )
    .await;
    assert!(err);
    assert!(refusal.as_str().unwrap().contains("not found"), "{refusal}");
}

#[tokio::test]
async fn a_headless_harness_is_told_plainly_that_it_cannot_draw() {
    // The stdio server has no editing surface attached; the tool exists, and
    // says what is missing instead of failing obscurely.
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let path = dir.path().join("x.png");
    image::RgbImage::from_pixel(32, 32, image::Rgb([10, 20, 30]))
        .save(&path)
        .unwrap();
    let id = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([3; 32]),
            path.to_string_lossy().to_string(),
            "image/png",
        ))
        .unwrap();

    let server = tessera_mcp::McpServer::new(store);
    let line = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {
            "name": "preview_edit",
            "arguments": { "photo_id": id.0, "ops": [{ "op": "caption", "text": "hi" }] },
        },
    })
    .to_string();
    let resp: Value = serde_json::from_str(&server.handle_line(&line).unwrap()).unwrap();
    assert_eq!(resp["result"]["isError"], true);
    assert!(resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("no editing surface"));
}
