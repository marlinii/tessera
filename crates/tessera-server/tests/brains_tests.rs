//! Brains through the owner's API: a library starts with no AI; a brain on
//! this computer works through everything; a brain off this computer waits
//! for the warning, is given only what was ticked, and every photo it is
//! given is recorded — including one that answers on `localhost` and runs
//! somewhere else.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use image::{Rgb, RgbImage};
use serde_json::{json, Value};
use tower::ServiceExt;

use tessera_core::{
    AiBrainStore, AppearanceStore, CaptionStore, MediaKind, NewAppearance, OcrStore, PhotoId,
    PhotoStore, SensitivityTier, TagStore, VaultStore,
};
use tessera_index::{Indexer, Outcome};
use tessera_server::keychain::Keyring;
use tessera_server::{app, AppState, ThumbnailCache};
use tessera_store::SqliteStore;

// ---------------------------------------------------------------------------
// A model server: OpenAI-compatible, and Ollama's model list beside it
// ---------------------------------------------------------------------------

/// What the fake server was asked: the prompt's first words, and the
/// picture's size.
/// One request: the prompt's start, the picture's width and height, and
/// whether it carried EXIF.
type Request1 = (String, u32, u32, bool);

#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<Request1>>>);

async fn completions(State(asked): State<Asked>, Json(body): Json<Value>) -> Json<Value> {
    let parts = body["messages"][0]["content"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let prompt = parts
        .iter()
        .find(|p| p["type"] == "text")
        .and_then(|p| p["text"].as_str())
        .unwrap_or_default()
        .to_string();
    let url = parts
        .iter()
        .find(|p| p["type"] == "image_url")
        .and_then(|p| p["image_url"]["url"].as_str())
        .unwrap_or_default();
    let data = url
        .split_once("base64,")
        .map(|(_, d)| d)
        .unwrap_or_default();
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap_or_default();
    let exif = jpeg.windows(6).any(|w| w == b"Exif\0\0");
    let (w, h) = image::load_from_memory(&jpeg)
        .map(|i| (i.width(), i.height()))
        .unwrap_or((0, 0));
    asked
        .0
        .lock()
        .unwrap()
        .push((prompt.chars().take(12).collect(), w, h, exif));
    let answer = if prompt.starts_with("Transcribe") {
        "POLE 12\nINDEX 4471"
    } else if prompt.starts_with("Which of these labels") {
        "utility pole, Power Lines, a flamingo"
    } else if prompt.starts_with("Describe") {
        "<think>looking</think>A pole beside a road."
    } else {
        "Red and blue."
    };
    Json(json!({
        "choices": [{ "message": { "content": answer }, "finish_reason": "stop" }]
    }))
}

/// The models a key may use — to a caller with the right key.
async fn models(headers: axum::http::HeaderMap) -> (StatusCode, Json<Value>) {
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer the-right-key") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "message": "bad key" } })),
        );
    }
    (
        StatusCode::OK,
        Json(json!({ "data": [{ "id": "vision-large" }, { "id": "models/vision-small" }] })),
    )
}

/// Embeddings: the words of the input, hashed into a small space — and a
/// record of what words were sent.
async fn embeddings(State(asked): State<Asked>, Json(body): Json<Value>) -> Json<Value> {
    let text = body["input"].as_str().unwrap_or_default().to_string();
    let mut v = vec![0f32; 64];
    for word in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
    {
        let h = word
            .bytes()
            .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        v[(h % 64) as usize] += 1.0;
    }
    asked
        .0
        .lock()
        .unwrap()
        .push((format!("EMBED:{text}"), 0, 0, false));
    Json(json!({ "data": [{ "embedding": v }] }))
}

async fn tags() -> Json<Value> {
    Json(json!({ "models": [
        { "name": "near-model:latest" },
        { "name": "far-model", "remote_model": "far", "remote_host": "https://ollama.com:443" },
    ]}))
}

async fn model_server() -> (SocketAddr, Asked) {
    let asked = Asked::default();
    let router = Router::new()
        .route("/v1/chat/completions", post(completions))
        .route("/api/tags", get(tags))
        .route("/v1/models", get(models))
        .route("/v1/embeddings", post(embeddings))
        .with_state(asked.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (addr, asked)
}

// ---------------------------------------------------------------------------
// A library with no AI
// ---------------------------------------------------------------------------

struct Library {
    router: Router,
    state: AppState,
    dir: tempfile::TempDir,
    keys: Arc<tessera_server::keychain::MemoryKeyring>,
}

fn library() -> Library {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let keys = Arc::new(tessera_server::keychain::MemoryKeyring::default());
    // The appearance pass's facts below are the pixel analyzer's, as in a
    // library it has already looked at.
    tessera_core::ProviderStore::adopt_provider(
        store.as_ref(),
        tessera_core::Pass::Appearance,
        tessera_ai::AppearanceAnalyzer::provider(&tessera_ai::PixelAnalyzer::new()),
    )
    .unwrap();
    let state =
        AppState::without_brains(store, ThumbnailCache::new(dir.path().join("thumbs"), 256))
            .with_secrets(keys.clone());
    Library {
        router: app(state.clone()),
        state,
        dir,
        keys,
    }
}

/// A photograph-ish picture, already looked at by the local appearance pass
/// and found to be `kind`.
fn photo(l: &Library, name: &str, seed: u8, kind: MediaKind) -> PhotoId {
    let path = l.dir.path().join(name);
    RgbImage::from_fn(2400, 1600, |x, y| {
        Rgb([seed.wrapping_add((x / 9) as u8), (y / 7) as u8, 120])
    })
    .save(&path)
    .unwrap();
    let Outcome::Imported(id) = Indexer::new(l.state.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("{name} imports");
    };
    l.state
        .store
        .put_appearance(
            id,
            1_000,
            &NewAppearance {
                kind,
                ..NewAppearance::default()
            },
        )
        .unwrap();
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

/// Run the enrichment worker until nothing it can do is left. Waited for by
/// the clock, not by a count of tries: two large pictures through three
/// passes take a few seconds here, and several times that on a shared
/// two-core CI runner in a debug build.
async fn enrich(l: &Library) {
    l.state.start_enrichment();
    l.state.nudge_enrichment();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        // Counted afresh each time, not the few-seconds-old tally.
        *l.state.enrichment.lock().unwrap() = None;
        let (_, e) = call(l, "GET", "/api/enrichment", None).await;
        if e["total_pending"] == 0 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            return;
        }
    }
    panic!("enrichment did not finish");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_library_starts_with_no_ai_and_says_so() {
    let l = library();
    let id = photo(&l, "a.png", 10, MediaKind::Photo);
    enrich(&l).await;

    let (_, e) = call(&l, "GET", "/api/enrichment", None).await;
    for pass in ["captions", "text", "objects", "embedding", "faces"] {
        assert_eq!(e["providers"][pass], Value::Null, "{pass} has no brain");
    }
    assert!(l.state.store.captions_for(id).unwrap().is_empty());
    let (status, body) = call(&l, "GET", "/api/search?q=red&mode=semantic", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("Brains"), "{body}");
    let (status, _) = call(&l, "GET", "/api/search?q=a", None).await;
    assert_eq!(status, StatusCode::OK, "searching by words needs no brain");

    let (_, brains) = call(&l, "GET", "/api/brains", None).await;
    assert!(brains["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["brain"].is_null()));
    // A local model this build cannot run is not added, and never fetched.
    let (status, _) = call(&l, "POST", "/api/brains", Some(json!({ "family": "clip" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(&l, "POST", "/api/brains/fetch/clip", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_brain_on_this_computer_needs_no_warning_and_reads_everything() {
    let (addr, asked) = model_server().await;
    let l = library();
    let plain = photo(&l, "pole.png", 10, MediaKind::Photo);
    let sensitive = photo(&l, "id.png", 40, MediaKind::Document);
    l.state
        .store
        .set_sensitivity(sensitive, SensitivityTier::Sensitive)
        .unwrap();

    let (status, brain) = call(
        &l,
        "POST",
        "/api/brains",
        Some(json!({
            "api": "openai",
            "endpoint": format!("http://{addr}/v1"),
            "model": "near-model",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{brain}");
    assert_eq!(brain["locality"], "this_computer");
    let id = brain["id"].as_i64().unwrap();

    // Tested with a picture Tessera drew.
    let (status, tested) = call(&l, "POST", &format!("/api/brains/{id}/test"), None).await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!(tested["answer"], "Red and blue.");

    for capability in ["descriptions", "text", "tags"] {
        let (status, body) = call(
            &l,
            "PUT",
            "/api/brains/assign",
            Some(json!({ "capability": capability, "brain": id })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capability}: {body}");
    }
    // A service cannot do what no service API offers.
    let (status, _) = call(
        &l,
        "PUT",
        "/api/brains/assign",
        Some(json!({ "capability": "faces", "brain": id })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    enrich(&l).await;
    for p in [plain, sensitive] {
        let caption = l.state.store.captions_for(p).unwrap();
        assert_eq!(
            caption[0].text, "A pole beside a road.",
            "thinking stripped"
        );
        assert_eq!(caption[0].model, "openai:near-model@127.0.0.1");
        let text: Vec<String> = l
            .state
            .store
            .ocr_for(p)
            .unwrap()
            .into_iter()
            .map(|r| r.text)
            .collect();
        assert_eq!(text, vec!["POLE 12", "INDEX 4471"]);
        let tags: Vec<String> = l
            .state
            .store
            .tags_for(p)
            .unwrap()
            .into_iter()
            .map(|t| t.tag)
            .collect();
        assert!(tags.contains(&"utility pole".to_string()), "{tags:?}");
        assert!(tags.contains(&"power lines".to_string()), "{tags:?}");
        assert!(
            !tags.iter().any(|t| t.contains("flamingo")),
            "only the vocabulary"
        );
    }
    // Nothing left this computer, so nothing is recorded as sent.
    assert!(l.state.store.send_tallies().unwrap().is_empty());
    // What was sent was a picture alone, no bigger than it needed to be.
    let seen = asked.0.lock().unwrap().clone();
    assert!(seen
        .iter()
        .all(|(_, w, h, exif)| *w <= 1568 && *h <= 1568 && !exif));
    assert!(seen.iter().any(|(_, w, _, _)| *w == 1568));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_brain_off_this_computer_waits_for_the_warning_and_takes_only_what_was_ticked() {
    let (addr, asked) = model_server().await;
    let l = library();
    let plain = photo(&l, "street.png", 10, MediaKind::Photo);
    let sensitive = photo(&l, "letter.png", 40, MediaKind::Photo);
    l.state
        .store
        .set_sensitivity(sensitive, SensitivityTier::Sensitive)
        .unwrap();
    let screenshot = photo(&l, "chat.png", 70, MediaKind::Screenshot);
    let vaulted = photo(&l, "private.png", 100, MediaKind::Photo);
    let vault = l.state.store.create_vault("Private").unwrap();
    l.state.store.put_in_vault(vaulted, Some(vault)).unwrap();

    // On localhost — and run by Ollama on its own servers.
    let (_, brain) = call(
        &l,
        "POST",
        "/api/brains",
        Some(json!({
            "api": "openai",
            "endpoint": format!("http://{addr}/v1"),
            "model": "far-model",
            "key": "sk-test-not-a-real-key",
        })),
    )
    .await;
    assert_eq!(brain["locality"], "internet", "{brain}");
    assert_eq!(
        brain["destination"],
        "ollama.com (through Ollama on this computer)"
    );
    assert_eq!(brain["has_key"], true);
    let id = brain["id"].as_i64().unwrap();
    // The key is in the keychain, not the library.
    let key_id = l
        .state
        .store
        .get_brain(id)
        .unwrap()
        .unwrap()
        .key_id
        .unwrap();
    assert_eq!(
        l.keys.load_hex(&key_id).unwrap().unwrap().as_str(),
        "sk-test-not-a-real-key"
    );

    // Not without the warning — the server says so, whatever the screen did.
    let (status, body) = call(
        &l,
        "PUT",
        "/api/brains/assign",
        Some(json!({ "capability": "descriptions", "brain": id })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("warning"), "{body}");
    let (_, warning) = call(&l, "GET", &format!("/api/brains/{id}/warning"), None).await;
    assert_eq!(warning["leaves"], true);
    assert!(warning["text"].as_str().unwrap().contains("ollama.com"));
    assert_eq!(
        warning["held"]["ordinary"], 1,
        "what goes with nothing ticked"
    );
    assert_eq!(warning["held"]["sensitive"], 1);
    assert_eq!(warning["held"]["screenshots_and_documents"], 1);
    assert_eq!(warning["held"]["vaulted"], 1);
    let (status, _) = call(
        &l,
        "PUT",
        "/api/brains/assign",
        Some(json!({
            "capability": "descriptions", "brain": id,
            "accepted_warning": "an older warning",
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an old warning does not count"
    );
    let (status, _) = call(
        &l,
        "PUT",
        "/api/brains/assign",
        Some(json!({
            "capability": "descriptions", "brain": id,
            "accepted_warning": warning["version"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    enrich(&l).await;
    // Only the ordinary photo went.
    assert_eq!(asked.0.lock().unwrap().len(), 1);
    assert!(!l.state.store.captions_for(plain).unwrap().is_empty());
    for kept in [sensitive, screenshot, vaulted] {
        assert!(l.state.store.captions_for(kept).unwrap().is_empty());
        assert!(l.state.store.sends_of(kept).unwrap().is_empty());
    }
    // And it is on the record.
    let sent = l.state.store.sends_of(plain).unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].destination,
        "ollama.com (through Ollama on this computer)"
    );
    let (_, overview) = call(&l, "GET", "/api/brains", None).await;
    assert_eq!(overview["off_this_computer"], true);
    assert_eq!(overview["sent"][0]["photos"], 1);
    let descriptions = overview["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["capability"] == "descriptions")
        .unwrap()
        .clone();
    assert_eq!(descriptions["held_back"], 3);

    // Ticked: sensitive photos, screenshots, and vaults — the open ones.
    let (status, _) = call(
        &l,
        "PUT",
        "/api/brains/assign",
        Some(json!({
            "capability": "descriptions", "brain": id,
            "sensitive": true, "vaulted": true,
            "accepted_warning": warning["version"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    enrich(&l).await;
    assert!(!l.state.store.captions_for(sensitive).unwrap().is_empty());
    assert!(!l.state.store.captions_for(screenshot).unwrap().is_empty());
    assert!(
        l.state.store.captions_for(vaulted).unwrap().is_empty(),
        "a locked vault is not sent, ticked or not"
    );
    l.state.store.unlock_vault(vault).unwrap();
    l.state.nudge_enrichment();
    enrich(&l).await;
    assert!(!l.state.store.captions_for(vaulted).unwrap().is_empty());
    assert_eq!(l.state.store.sends_of(vaulted).unwrap().len(), 1);
    // One worker, so each photo went once: four photos, four requests.
    assert_eq!(asked.0.lock().unwrap().len(), 4);

    // Removing it stops it and destroys its key; what it said, and the
    // record of what it was sent, stay.
    let (status, _) = call(&l, "DELETE", &format!("/api/brains/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(l.keys.load_hex(&key_id).unwrap().is_none());
    let (_, e) = call(&l, "GET", "/api/enrichment", None).await;
    assert_eq!(e["providers"]["captions"], Value::Null);
    assert!(!l.state.store.captions_for(plain).unwrap().is_empty());
    assert_eq!(l.state.store.send_tallies().unwrap()[0].photos, 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_checks_the_key_and_lists_what_it_may_use() {
    let (addr, asked) = model_server().await;
    let l = library();
    let (_, overview) = call(&l, "GET", "/api/brains", None).await;
    let providers = overview["providers"].as_array().unwrap();
    for wanted in [
        "anthropic",
        "openai",
        "google",
        "xai",
        "mistral",
        "openrouter",
        "azure",
        "bedrock",
        "ollama",
        "other",
    ] {
        assert!(
            providers.iter().any(|p| p["id"] == wanted),
            "{wanted} is offered"
        );
    }

    let endpoint = format!("http://{addr}/v1");
    let (status, body) = call(
        &l,
        "POST",
        "/api/brains/sign-in",
        Some(json!({ "api": "openai", "endpoint": endpoint, "key": "a-wrong-key" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.to_string().contains("refused the key"), "{body}");

    let (status, body) = call(
        &l,
        "POST",
        "/api/brains/sign-in",
        Some(json!({ "api": "openai", "endpoint": endpoint, "key": " the-right-key " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["models"], json!(["vision-large", "vision-small"]));
    assert_eq!(
        body["key_checked"], true,
        "the list did not come without the key"
    );
    assert_eq!(body["locality"], "this_computer");

    // Signing in kept nothing and sent no picture.
    assert!(l.state.store.list_brains().unwrap().is_empty());
    assert!(asked.0.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_service_searches_by_meaning_over_what_the_library_knows_in_words() {
    let (addr, asked) = model_server().await;
    let l = library();
    let truck = photo(&l, "IMG_0001.png", 10, MediaKind::Photo);
    let lake = photo(&l, "IMG_0002.png", 60, MediaKind::Photo);
    l.state
        .store
        .put_caption(
            truck,
            "a-real-model",
            1,
            "A red bucket truck under power lines.",
        )
        .unwrap();
    l.state
        .store
        .put_caption(
            lake,
            "a-real-model",
            1,
            "A still lake at dusk with pine trees.",
        )
        .unwrap();

    // Two brains at one provider: the key is given once.
    let endpoint = format!("http://{addr}/v1");
    let (_, first) = call(
        &l,
        "POST",
        "/api/brains",
        Some(json!({ "api": "openai", "endpoint": endpoint, "model": "near-model", "key": "the-right-key" })),
    )
    .await;
    let (status, signed) = call(
        &l,
        "POST",
        "/api/brains/sign-in",
        Some(json!({ "api": "openai", "endpoint": endpoint })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the kept key signs in: {signed}");
    assert_eq!(signed["used_kept_key"], true);
    let (_, embedder) = call(
        &l,
        "POST",
        "/api/brains",
        Some(json!({ "api": "openai", "endpoint": endpoint, "model": "embed-small" })),
    )
    .await;
    assert_eq!(
        embedder["has_key"], true,
        "it shares the first brain's key: {embedder}"
    );
    assert!(embedder["does"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "search"));
    let id = embedder["id"].as_i64().unwrap();

    let (status, _) = call(
        &l,
        "PUT",
        "/api/brains/assign",
        Some(json!({ "capability": "search", "brain": id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    enrich(&l).await;

    let found = |q: &'static str| {
        let l = &l;
        async move {
            let (status, hits) =
                call(l, "GET", &format!("/api/search?mode=semantic&q={q}"), None).await;
            assert_eq!(status, StatusCode::OK, "{hits}");
            hits[0]["id"].as_i64().unwrap()
        }
    };
    assert_eq!(found("truck%20under%20power%20lines").await, truck.0);
    assert_eq!(found("lake%20with%20pine%20trees").await, lake.0);

    // What went to the service was words — never a path or a file name.
    let sent: Vec<String> = asked
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|a| a.0.clone())
        .collect();
    assert!(
        sent.iter().any(|s| s.contains("red bucket truck")),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .all(|s| !s.contains("IMG_") && !s.contains(".png")),
        "{sent:?}"
    );

    // Removing one brain leaves the shared key for the other; removing the
    // last destroys it.
    let key_id = l
        .state
        .store
        .get_brain(id)
        .unwrap()
        .unwrap()
        .key_id
        .unwrap();
    call(&l, "DELETE", &format!("/api/brains/{}", first["id"]), None).await;
    assert!(l.keys.load_hex(&key_id).unwrap().is_some());
    call(&l, "DELETE", &format!("/api/brains/{id}"), None).await;
    assert!(l.keys.load_hex(&key_id).unwrap().is_none());

    // An Anthropic-dialect or subscription brain cannot search: no embeddings.
    assert!(!tessera_core::Capability::Search.by_api(tessera_core::ServiceApi::Anthropic));
    assert!(!tessera_core::Capability::Search.by_api(tessera_core::ServiceApi::App));
}
