//! Studio (spec §11) end to end: the owner drafts, keeps, and the kept
//! picture says what it is — in the library, on its tile, and inside its
//! own file — while the original stays byte for byte what it was. And a
//! picture a model generated says *that*, everywhere, for good.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use image::{DynamicImage, Rgb, RgbImage};
use serde_json::{json, Value};
use tower::ServiceExt;

use tessera_ai::{Made, Studio, StudioOp, Style};
use tessera_core::{EditStore, PhotoId, PhotoStore, VaultStore};
use tessera_index::{Indexer, Outcome};
use tessera_server::{
    app, AppState, MockCaptioner, MockEmbedder, MockObjectDetector, MockOcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

/// A provider that stands in for a generative model: it says it generates,
/// and what it returns is marked generated.
struct Dreamer;

impl Studio for Dreamer {
    fn name(&self) -> &str {
        "dreamer-test"
    }
    fn generates(&self) -> bool {
        true
    }
    fn styles(&self) -> Vec<Style> {
        vec![Style {
            name: "dream",
            what: "not the picture you took",
        }]
    }
    fn make(&self, source: &DynamicImage, _op: &StudioOp) -> tessera_core::Result<Made> {
        let mut image = source.to_rgb8();
        for p in image.pixels_mut() {
            *p = Rgb([255 - p[0], 255 - p[1], 255 - p[2]]);
        }
        Ok(Made {
            image,
            generated: true,
        })
    }
}

struct Library {
    router: Router,
    state: AppState,
    dir: tempfile::TempDir,
}

fn library(studio: Option<Arc<dyn Studio>>, with_key: bool) -> (Library, PhotoId) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let mut state = AppState::new(
        store,
        ThumbnailCache::new(dir.path().join("thumbs"), 128),
        Arc::new(MockEmbedder::new()),
        Arc::new(MockCaptioner::new()),
        Arc::new(MockOcrReader::new()),
        Arc::new(MockObjectDetector::new()),
    )
    .with_workshop(dir.path().join("tessera-edits"));
    if let Some(studio) = studio {
        state = state.with_studio(studio);
    }
    if with_key {
        state.hub_key(&dir.path().join("hub.key")).unwrap();
    }
    // A faded scan: little range, gone yellow.
    let path = dir.path().join("grandma.jpg");
    RgbImage::from_fn(240, 160, |x, y| {
        let v = 110 + ((x * 3 + y * 2) % 60) as u8;
        Rgb([v, v - 10, v - 45])
    })
    .save(&path)
    .unwrap();
    let Outcome::Imported(id) = Indexer::new(state.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("the scan imports");
    };
    (
        Library {
            router: app(state.clone()),
            state,
            dir,
        },
        id,
    )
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

async fn tool(l: &Library, agent: &str, name: &str, args: Value) -> (bool, Value) {
    let message = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args },
    });
    let resp = l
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
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let j: Value = serde_json::from_slice(&bytes).unwrap();
    let text = j["result"]["content"][0]["text"].as_str().unwrap();
    (
        j["result"]["isError"].as_bool().unwrap_or(false),
        serde_json::from_str(text).unwrap_or(Value::String(text.to_string())),
    )
}

#[tokio::test]
async fn the_owner_restores_a_scan_and_the_kept_copy_says_what_it_is() {
    let (l, scan) = library(None, true);
    let path = l.dir.path().join("grandma.jpg");
    let original = std::fs::read(&path).unwrap();

    let (_, about) = call(&l, "GET", "/api/studio", None).await;
    assert_eq!(about["provider"], "pixel");
    assert_eq!(about["generates"], false);
    assert_eq!(about["credentials"], true);
    assert!(about["styles"].as_array().unwrap().len() >= 5);

    let (status, draft) = call(
        &l,
        "POST",
        "/api/studio/draft",
        Some(json!({ "photo": scan.0, "op": { "op": "restore", "upscale": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["generated"], false);
    assert_eq!(draft["what"], "restore and enlarge");
    assert_eq!(
        (draft["width"].as_u64(), draft["height"].as_u64()),
        (Some(480), Some(320))
    );
    assert_eq!(l.state.store.count().unwrap(), 1, "a draft is not a photo");

    let token = draft["token"].as_str().unwrap();
    let (status, kept) = call(&l, "POST", &format!("/api/edits/{token}/commit"), None).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    let made = PhotoId(kept["photo_id"].as_i64().unwrap());

    // The library's own record.
    let d = l.state.store.derivation_of(made).unwrap().unwrap();
    assert_eq!(d.source_id, scan);
    assert_eq!(d.model.as_deref(), Some("pixel"));
    assert!(!d.generated);
    assert!(d.credentialed);
    assert_eq!(d.created_by, "owner");

    // The file's own account of itself, signed by this library.
    let (_, p) = call(
        &l,
        "GET",
        &format!("/api/photos/{}/provenance", made.0),
        None,
    )
    .await;
    assert_eq!(p["by_this_hub"], true, "{p}");
    assert_eq!(p["credential"]["intact"], true);
    assert_eq!(p["credential"]["generated"], false);
    assert!(p["credential"]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a == "c2pa.edited: restore and enlarge"));
    // Naming its source by content hash only.
    let made_bytes = std::fs::read(kept["file_path"].as_str().unwrap()).unwrap();
    let source_hash = l
        .state
        .store
        .get_photo(scan)
        .unwrap()
        .unwrap()
        .content_hash
        .to_hex();
    let text = String::from_utf8_lossy(&made_bytes);
    assert!(text.contains(&source_hash));
    assert!(!text.contains(&l.dir.path().to_string_lossy().into_owned()));

    // The tile says so, and the scan's does not.
    let (_, timeline) = call(&l, "GET", "/api/timeline", None).await;
    let tile = |id: PhotoId| {
        timeline["photos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id.0)
            .unwrap()
            .clone()
    };
    assert_eq!(tile(made)["made"], "edited");
    assert!(tile(scan).get("made").is_none());

    // The scan has no credential, and is exactly the file it was.
    let (_, p) = call(
        &l,
        "GET",
        &format!("/api/photos/{}/provenance", scan.0),
        None,
    )
    .await;
    assert_eq!(p["credential"], Value::Null);
    assert_eq!(std::fs::read(&path).unwrap(), original);

    // The kept file changed behind the library's back: its credential says so.
    let mut changed = made_bytes.clone();
    let at = changed.len() - 60;
    changed[at] ^= 0x5a;
    std::fs::write(kept["file_path"].as_str().unwrap(), changed).unwrap();
    let (_, p) = call(
        &l,
        "GET",
        &format!("/api/photos/{}/provenance", made.0),
        None,
    )
    .await;
    assert_eq!(p["credential"]["intact"], false, "{p}");
}

#[tokio::test]
async fn a_generated_picture_says_so_everywhere_for_good() {
    let (l, scan) = library(Some(Arc::new(Dreamer)), true);
    let (_, about) = call(&l, "GET", "/api/studio", None).await;
    assert_eq!(about["generates"], true);

    let (status, draft) = call(
        &l,
        "POST",
        "/api/studio/draft",
        Some(json!({ "photo": scan.0, "op": { "op": "stylize", "style": "dream" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["generated"], true, "said before anything is kept");
    let token = draft["token"].as_str().unwrap();
    let (_, kept) = call(&l, "POST", &format!("/api/edits/{token}/commit"), None).await;
    let made = kept["photo_id"].as_i64().unwrap();

    let d = l.state.store.derivation_of(PhotoId(made)).unwrap().unwrap();
    assert!(d.generated);
    assert_eq!(d.model.as_deref(), Some("dreamer-test"));

    let (_, details) = call(&l, "GET", &format!("/api/photos/{made}"), None).await;
    assert_eq!(details["derived_from"]["generated"], true);
    let (_, timeline) = call(&l, "GET", "/api/timeline", None).await;
    assert!(timeline["photos"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == made && p["made"] == "generated"));
    let (_, p) = call(&l, "GET", &format!("/api/photos/{made}/provenance"), None).await;
    assert_eq!(p["credential"]["generated"], true);
    assert_eq!(p["credential"]["intact"], true);

    // Made from a made picture, it is still made: the label does not wash out.
    let (_, again) = call(
        &l,
        "POST",
        "/api/studio/draft",
        Some(json!({ "photo": made, "op": { "op": "stylize", "style": "dream" } })),
    )
    .await;
    assert_eq!(again["generated"], true);
}

#[tokio::test]
async fn studio_asks_for_one_thing_and_refuses_what_it_cannot_do() {
    let (l, scan) = library(None, false);
    for (op, why) in [
        (
            json!({ "op": "stylize", "style": "ghibli" }),
            "no style called",
        ),
        (json!({ "op": "expand", "aspect": "3:2" }), "already 3:2"),
        (
            json!({ "op": "caption", "text": "hi" }),
            "not a Studio request",
        ),
    ] {
        let (status, body) = call(
            &l,
            "POST",
            "/api/studio/draft",
            Some(json!({ "photo": scan.0, "op": op })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{op}");
        assert!(body.to_string().contains(why), "{body}");
    }
    let (status, _) = call(
        &l,
        "POST",
        "/api/studio/draft",
        Some(json!({ "photo": 9999, "op": { "op": "restore" } })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A library with no key yet keeps the picture, and says it carries no
    // credential rather than pretending.
    let (_, about) = call(&l, "GET", "/api/studio", None).await;
    assert_eq!(about["credentials"], false);
    let (_, draft) = call(
        &l,
        "POST",
        "/api/studio/draft",
        Some(json!({ "photo": scan.0, "op": { "op": "expand", "aspect": "1:1" } })),
    )
    .await;
    assert_eq!(
        (draft["width"].as_u64(), draft["height"].as_u64()),
        (Some(240), Some(240))
    );
    let token = draft["token"].as_str().unwrap();
    let (_, kept) = call(&l, "POST", &format!("/api/edits/{token}/commit"), None).await;
    let made = PhotoId(kept["photo_id"].as_i64().unwrap());
    let d = l.state.store.derivation_of(made).unwrap().unwrap();
    assert!(!d.credentialed);
    assert_eq!(d.model.as_deref(), Some("pixel"));
    assert!(!d.generated);

    // Generated is for good. Say a model made that picture: whatever is
    // made from it — by plain arithmetic, by a caption — is generated too.
    l.state
        .store
        .mark_made(made, Some("a-model"), true, false)
        .unwrap();
    let (_, draft) = call(
        &l,
        "POST",
        "/api/studio/draft",
        Some(json!({ "photo": made.0, "op": { "op": "stylize", "style": "mono" } })),
    )
    .await;
    assert_eq!(draft["generated"], true, "{draft}");
    let token = draft["token"].as_str().unwrap();
    let (_, kept) = call(&l, "POST", &format!("/api/edits/{token}/commit"), None).await;
    let child = PhotoId(kept["photo_id"].as_i64().unwrap());
    assert!(
        l.state
            .store
            .derivation_of(child)
            .unwrap()
            .unwrap()
            .generated
    );

    l.state.store.mark_made(child, None, true, false).unwrap();
    let captioned = l
        .state
        .workshop
        .draft(child, &json!([{ "op": "caption", "text": "hello" }]))
        .unwrap();
    assert!(captioned.generated);
    let kept = l.state.workshop.keep(&captioned.token, "owner").unwrap();
    assert!(
        l.state
            .store
            .derivation_of(PhotoId(kept.photo_id))
            .unwrap()
            .unwrap()
            .generated
    );
}

#[tokio::test]
async fn an_agent_uses_studio_only_once_the_owner_turns_it_on() {
    let (l, scan) = library(Some(Arc::new(Dreamer)), true);

    // Off by default: the tool is refused, and nothing is drafted.
    let (err, refused) = tool(
        &l,
        "claude",
        "stylize",
        json!({ "photo_id": scan.0, "style": "dream" }),
    )
    .await;
    assert!(err, "{refused}");

    let (status, _) = call(
        &l,
        "POST",
        "/api/mcp/grants",
        Some(json!({ "agent": "claude", "tool": "stylize", "allowed": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (err, draft) = tool(
        &l,
        "claude",
        "stylize",
        json!({ "photo_id": scan.0, "style": "dream" }),
    )
    .await;
    assert!(!err, "{draft}");
    assert_eq!(draft["generated"], true);
    assert_eq!(draft["saved"], false);
    assert!(draft["note"]
        .as_str()
        .unwrap()
        .contains("trained model generated"));
    assert_eq!(l.state.store.count().unwrap(), 1);

    // Keeping is still a write the agent was not given.
    let (err, _) = tool(
        &l,
        "claude",
        "commit_edit",
        json!({ "token": draft["token"] }),
    )
    .await;
    assert!(err);

    // A photo in a closed vault is not there to restyle.
    let vault = l.state.store.create_vault("Private").unwrap();
    l.state.store.put_in_vault(scan, Some(vault)).unwrap();
    l.state.store.lock_vault(vault).unwrap();
    let (err, _) = tool(
        &l,
        "claude",
        "stylize",
        json!({ "photo_id": scan.0, "style": "dream" }),
    )
    .await;
    assert!(err);
}
