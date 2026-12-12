//! MCP over streamable HTTP (spec §8): the same protocol the stdio binary
//! serves, driven through the daemon's router. Covers the handshake,
//! sessions, agent identity, batches, and the origin guard that keeps the
//! open web out.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use tessera_core::{BrainStore, ContentHash, NewPhoto, PhotoStore, PolicyStore};
use tessera_server::{
    app, AppState, Captioner, Embedder, MockCaptioner, MockEmbedder, MockObjectDetector,
    MockOcrReader, ObjectDetector, OcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

type Router = axum::Router;

fn state(store: Arc<SqliteStore>) -> AppState {
    AppState::new(
        store,
        ThumbnailCache::new(std::env::temp_dir().join("tessera-test-thumbs"), 128),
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

/// POST a JSON-RPC message with optional session / agent / origin headers.
async fn rpc(
    router: &Router,
    message: Value,
    session: Option<&str>,
    agent: Option<&str>,
    origin: Option<&str>,
) -> axum::response::Response {
    let mut req = Request::post("/mcp").header("content-type", "application/json");
    if let Some(s) = session {
        req = req.header("mcp-session-id", s);
    }
    if let Some(a) = agent {
        req = req.header("x-tessera-agent", a);
    }
    if let Some(o) = origin {
        req = req.header("origin", o);
    }
    router
        .clone()
        .oneshot(req.body(Body::from(message.to_string())).unwrap())
        .await
        .unwrap()
}

fn session_of(resp: &axum::response::Response) -> String {
    resp.headers()
        .get("mcp-session-id")
        .expect("initialize mints a session")
        .to_str()
        .unwrap()
        .to_string()
}

fn seeded() -> (Router, Arc<SqliteStore>) {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([1; 32]),
            "/lib/beach.jpg",
            "image/jpeg",
        ))
        .unwrap();
    (app(state(store.clone())), store)
}

#[tokio::test]
async fn handshake_mints_a_session_then_tools_work() {
    let (router, _store) = seeded();

    let resp = rpc(
        &router,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        None,
        Some("claude"),
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let session = session_of(&resp);
    assert_eq!(session.len(), 32);
    let j = body_json(resp).await;
    assert_eq!(j["result"]["serverInfo"]["name"], "tessera-mcp");
    // The revision that defines this transport.
    assert_eq!(j["result"]["protocolVersion"], "2025-03-26");

    // Session in hand, the read tools answer.
    let resp = rpc(
        &router,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        Some(&session),
        None,
        None,
    )
    .await;
    let j = body_json(resp).await;
    let tools: Vec<&str> = j["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(tools.contains(&"get_overview") && tools.contains(&"get_highlights"));

    let resp = rpc(
        &router,
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "get_overview", "arguments": {} },
        }),
        Some(&session),
        None,
        None,
    )
    .await;
    let j = body_json(resp).await;
    let text = j["result"]["content"][0]["text"].as_str().unwrap();
    let payload: Value = serde_json::from_str(text).unwrap();
    assert_eq!(payload["photos"], 1);
    assert_eq!(j["result"]["isError"], false);

    // The owner can see who is connected (spec §8.7): agents, not ids.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/mcp/sessions")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    assert_eq!(j["sessions"][0]["agent"], "claude");
    assert!(j["sessions"][0].get("id").is_none());
}

#[tokio::test]
async fn sessions_expire_into_a_404_and_can_be_ended() {
    let (router, _store) = seeded();

    // An id the daemon never minted: 404, the client's cue to re-initialize.
    let resp = rpc(
        &router,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        Some("deadbeefdeadbeefdeadbeefdeadbeef"),
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let resp = rpc(
        &router,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
        None,
        None,
        None,
    )
    .await;
    let session = session_of(&resp);

    let end = |session: String| {
        let router = router.clone();
        async move {
            router
                .oneshot(
                    Request::delete("/mcp")
                        .header("mcp-session-id", session)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
        }
    };
    assert_eq!(end(session.clone()).await.status(), StatusCode::NO_CONTENT);
    // Ending it twice is a 404, and so is using it afterwards.
    assert_eq!(end(session.clone()).await.status(), StatusCode::NOT_FOUND);
    let resp = rpc(
        &router,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
        Some(&session),
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn notifications_and_batches_follow_the_transport() {
    let (router, _store) = seeded();

    // A notification has nothing to answer: 202, empty body.
    let resp = rpc(
        &router,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::ACCEPTED);

    // A batch answers as an array, skipping the notification inside it.
    let resp = rpc(
        &router,
        json!([
            { "jsonrpc": "2.0", "id": 1, "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/initialized" },
            { "jsonrpc": "2.0", "id": 2, "method": "tools/list" },
        ]),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let j = body_json(resp).await;
    let responses = j.as_array().unwrap();
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[1]["id"], 2);

    // Malformed JSON is a parse error, not a panic.
    let resp = router
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("content-type", "application/json")
                .body(Body::from("{not json"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(resp).await["error"]["code"], -32700);
}

#[tokio::test]
async fn the_origin_guard_keeps_the_open_web_out() {
    let (router, _store) = seeded();
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });

    // A page on the internet cannot drive the hub through the owner's machine…
    let resp = rpc(
        &router,
        message.clone(),
        None,
        None,
        Some("https://evil.example"),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // …and neither can a look-alike host.
    let resp = rpc(
        &router,
        message.clone(),
        None,
        None,
        Some("http://localhost.evil.example"),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // The GUI (dev server or Tauri shell) is local and passes.
    for origin in ["http://localhost:5173", "tauri://localhost"] {
        let resp = rpc(&router, message.clone(), None, None, Some(origin)).await;
        assert_eq!(resp.status(), StatusCode::OK, "origin {origin}");
    }

    // The guard covers the whole daemon, not just /mcp.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/overview")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn http_agents_are_permissioned_and_audited_like_stdio_ones() {
    let (router, store) = seeded();

    // `record_correction` is a write: denied by default (spec §8.2).
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {
            "name": "record_correction",
            "arguments": { "target": "place:Fenton", "after": { "label": "Home" } },
        },
    });
    let resp = rpc(&router, call.clone(), None, Some("scraper"), None).await;
    let j = body_json(resp).await;
    assert_eq!(j["result"]["isError"], true);
    assert!(j["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("permission denied"));

    // The owner grants it to one agent by name…
    store
        .set_grant("librarian", "record_correction", true)
        .unwrap();
    let resp = rpc(&router, call.clone(), None, Some("librarian"), None).await;
    assert_eq!(body_json(resp).await["result"]["isError"], false);

    // …and the other still cannot, even over HTTP.
    let resp = rpc(&router, call, None, Some("scraper"), None).await;
    assert_eq!(body_json(resp).await["result"]["isError"], true);

    // Both attempts are in the audit trail, attributed by agent.
    let audit = store.recent_audit(50).unwrap();
    let entries: Vec<(&str, &str, bool)> = audit
        .iter()
        .map(|e| (e.agent.as_str(), e.tool.as_str(), e.allowed))
        .collect();
    assert!(entries.contains(&("librarian", "record_correction", true)));
    assert!(entries.contains(&("scraper", "record_correction", false)));
    // The write landed exactly once.
    assert_eq!(store.list_corrections(10).unwrap().len(), 1);
}

#[tokio::test]
async fn the_server_stream_opens_for_push() {
    let (router, _store) = seeded();
    let resp = router
        .clone()
        .oneshot(
            Request::get("/mcp")
                .header("accept", "text/event-stream")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/event-stream")
    );

    // A stream naming a session that does not exist is refused like any
    // other stale-session request.
    let resp = router
        .oneshot(
            Request::get("/mcp")
                .header("mcp-session-id", "00000000000000000000000000000000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn presentation_tools_drive_the_gui_over_the_event_stream() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let photo = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([1; 32]),
            "/lib/beach.jpg",
            "image/jpeg",
        ))
        .unwrap();
    let st = state(store);
    // A GUI is listening on /api/events…
    let mut gui = st.events.subscribe();
    let router = app(st);

    let resp = rpc(
        &router,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "display_photo", "arguments": { "id": photo.0 } },
        }),
        None,
        Some("claude"),
        None,
    )
    .await;
    let j = body_json(resp).await;
    let payload: Value =
        serde_json::from_str(j["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    // …so the agent is told its view actually landed in front of someone.
    assert_eq!(payload["shown"], true);

    let event = tokio::time::timeout(std::time::Duration::from_secs(5), gui.recv())
        .await
        .expect("event within 5s")
        .expect("channel open");
    match event {
        tessera_server::ServerEvent::Present { agent, view } => {
            assert_eq!(agent, "claude");
            assert_eq!(view["view"], "photo");
            assert_eq!(view["photo_id"], photo.0);
        }
        other => panic!("expected a present event, got {other:?}"),
    }

    // navigate_to speaks the same channel.
    rpc(
        &router,
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "navigate_to", "arguments": { "target": "highlights" } },
        }),
        None,
        Some("claude"),
        None,
    )
    .await;
    let event = tokio::time::timeout(std::time::Duration::from_secs(5), gui.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&event, tessera_server::ServerEvent::Present { view, .. } if view["view"] == "highlights"),
        "got {event:?}"
    );
}

#[tokio::test]
async fn with_no_gui_listening_presentation_answers_but_claims_nothing() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let photo = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([2; 32]),
            "/lib/yard.jpg",
            "image/jpeg",
        ))
        .unwrap();
    // No subscriber: the daemon is running headless.
    let router = app(state(store));

    let resp = rpc(
        &router,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "display_photo", "arguments": { "id": photo.0 } },
        }),
        None,
        None,
        None,
    )
    .await;
    let j = body_json(resp).await;
    let payload: Value =
        serde_json::from_str(j["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["shown"], false);
    // The data still comes back, so the agent can describe what it found.
    assert_eq!(payload["photo"]["id"], photo.0);
    assert_eq!(payload["file_url"], format!("/api/photos/{}/file", photo.0));
}

#[tokio::test]
async fn the_owner_can_see_and_steer_every_agent() {
    let (router, store) = seeded();

    // Two agents do things: one reads, one is refused a write.
    for (agent, tool, args) in [
        ("reader", "get_overview", json!({})),
        ("scraper", "vault_photo", json!({ "photo_id": 1 })),
    ] {
        rpc(
            &router,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": tool, "arguments": args },
            }),
            None,
            Some(agent),
            None,
        )
        .await;
    }

    // The catalog is the control surface's source of truth: every tool the
    // server ships, what it is, and what happens when the owner says nothing.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/mcp/tools").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    let tools = j["tools"].as_array().unwrap();
    let find = |name: &str| {
        tools
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("{name} missing from the catalog"))
            .clone()
    };
    assert_eq!(find("get_overview")["category"], "read");
    assert_eq!(find("get_overview")["default_granted"], true);
    assert_eq!(find("display_photo")["category"], "presentation");
    assert_eq!(find("vault_photo")["category"], "write");
    assert_eq!(find("vault_photo")["default_granted"], false);
    assert_eq!(find("commit_edit")["category"], "edit");
    assert_eq!(find("commit_edit")["default_granted"], false);
    assert_eq!(find("get_person")["category"], "faces");
    assert_eq!(find("get_person")["default_granted"], false);

    // Who has been talking to the library, and how it went.
    let resp = router
        .clone()
        .oneshot(Request::get("/api/mcp/agents").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let j = body_json(resp).await;
    let agents = j["agents"].as_array().unwrap();
    let scraper = agents.iter().find(|a| a["agent"] == "scraper").unwrap();
    assert_eq!(scraper["calls"], 1);
    assert_eq!(scraper["denied"], 1, "the refusal is visible to the owner");
    assert!(agents.iter().any(|a| a["agent"] == "reader"));

    // The audit filters per agent, so "what has this one done" is one read.
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/mcp/audit?agent=scraper")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let j = body_json(resp).await;
    let entries = j["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["tool"], "vault_photo");
    assert_eq!(entries[0]["allowed"], false);

    // The owner grants, then changes their mind wholesale.
    store.set_grant("scraper", "vault_photo", true).unwrap();
    store.set_grant("scraper", "get_overview", false).unwrap();
    let resp = router
        .clone()
        .oneshot(
            Request::get("/api/mcp/grants/scraper")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body_json(resp).await["grants"].as_array().unwrap().len(), 2);

    let resp = router
        .clone()
        .oneshot(
            Request::delete("/api/mcp/grants/scraper")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body_json(resp).await["cleared"], 2);
    assert!(store.list_grants("scraper").unwrap().is_empty());
    // Back to defaults means the write is refused again.
    let (_, refused) = {
        let resp = rpc(
            &router,
            json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "vault_photo", "arguments": { "photo_id": 1 } },
            }),
            None,
            Some("scraper"),
            None,
        )
        .await;
        let j = body_json(resp).await;
        (0, j["result"]["isError"].as_bool().unwrap())
    };
    assert!(refused);
}
