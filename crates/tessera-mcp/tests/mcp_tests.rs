//! End-to-end MCP protocol tests: JSON-RPC lines in, JSON-RPC lines out,
//! against a seeded store — the same path an agent harness exercises.

use serde_json::{json, Value};
use tessera_core::{
    BrainStore, CaptionStore, ContentHash, EntityKind, EventKind, Location, NewOcrRegion, NewPhoto,
    OcrStore, PhotoId, PhotoStore, PolicyStore, RollupScope, Timestamp, VaultStore, VectorStore,
};
use tessera_mcp::McpServer;
use tessera_store::SqliteStore;

/// 2025-03-01 00:00 UTC in ms.
const MARCH: i64 = 1_740_787_200_000;

fn request(server: &McpServer<SqliteStore>, msg: Value) -> Value {
    let line = server
        .handle_line(&msg.to_string())
        .expect("request with id gets a response");
    serde_json::from_str(&line).unwrap()
}

fn call_tool(server: &McpServer<SqliteStore>, name: &str, args: Value) -> (bool, Value) {
    let resp = request(
        server,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": args },
        }),
    );
    let result = &resp["result"];
    let is_error = result["isError"].as_bool().unwrap();
    let text = result["content"][0]["text"].as_str().unwrap();
    let payload = serde_json::from_str(text).unwrap_or(Value::String(text.to_string()));
    (is_error, payload)
}

fn add_photo(
    store: &SqliteStore,
    seed: u8,
    taken: i64,
    place: &str,
    caption: &str,
    vaulted: bool,
) -> PhotoId {
    // A vault to put things in, made once and reused: "vaulted" in these
    // tests means "in a vault the owner has not opened".
    let away = store
        .list_vaults()
        .unwrap()
        .first()
        .map(|v| v.id)
        .unwrap_or_else(|| store.create_vault("Private").unwrap());
    let mut p = NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        format!("/lib/{seed}.jpg"),
        "image/jpeg",
    );
    p.taken_at = Some(Timestamp(taken));
    p.vault = vaulted.then_some(away);
    let id = store.insert_photo(&p).unwrap();
    store
        .set_location(
            id,
            &Location {
                place_name: Some(place.to_string()),
                ..Location::default()
            },
        )
        .unwrap();
    store.put_caption(id, "mock", 1, caption).unwrap();
    id
}

/// A small seeded library: three photos in Fenton (one vaulted), embeddings
/// for similarity, and a brain layer with one event and rollups.
fn seeded() -> (McpServer<SqliteStore>, PhotoId, PhotoId, PhotoId, i64) {
    let store = SqliteStore::open_in_memory().unwrap();
    let day = 86_400_000;
    let a = add_photo(&store, 1, MARCH, "Fenton", "a dog in the yard", false);
    let b = add_photo(&store, 2, MARCH + day, "Fenton", "a dog by a truck", false);
    let v = add_photo(&store, 3, MARCH + 2 * day, "Fenton", "secret", true);

    // Embeddings: a ≈ v ≈ (1,0), b = (0,1); the vaulted twin must never rank.
    store.put_embedding(a, "mock", &[1.0, 0.0]).unwrap();
    store.put_embedding(b, "mock", &[0.0, 1.0]).unwrap();
    store.put_embedding(v, "mock", &[0.99, 0.01]).unwrap();

    // OCR: photo `b` has a visible equipment tag.
    store
        .put_ocr(b, 1, &[NewOcrRegion::text("TX-4471")])
        .unwrap();

    // A hand-written brain layer (the engine has its own tests).
    let place = store.put_entity(EntityKind::Place, "Fenton").unwrap();
    store.add_appearance(place, a, 1.0).unwrap();
    store.add_appearance(place, b, 1.0).unwrap();
    let event = store
        .put_event(
            EventKind::Gathering,
            "Mar 1, 2025 — Fenton",
            Timestamp(MARCH),
            Timestamp(MARCH + day),
            Some("Fenton"),
            &[place],
        )
        .unwrap();
    store
        .put_rollup(
            RollupScope::Month,
            "2025-03",
            "Mar 2025 — 2 photos across 2 days.",
            r#"{"photos":2,"days":2}"#,
        )
        .unwrap();

    (McpServer::new(store), a, b, v, event.0)
}

#[test]
fn handshake_and_tool_listing() {
    let (server, ..) = seeded();

    let resp = request(
        &server,
        json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {} }),
    );
    assert_eq!(resp["id"], 0);
    assert_eq!(resp["result"]["serverInfo"]["name"], "tessera-mcp");
    assert!(resp["result"]["protocolVersion"].is_string());

    // Notifications get no response.
    assert!(server
        .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .is_none());

    let resp = request(
        &server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    );
    let tools: Vec<&str> = resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        vec![
            "get_overview",
            "get_summary",
            "search_photos",
            "get_photo_details",
            "get_events",
            "get_timeline",
            "find_entity",
            "get_entity",
            "get_highlights",
            "get_on_this_day",
            "get_forgotten_gems",
            "get_suggestions",
            "find_similar",
            // Presentation tools (spec §8.3) ship granted: they show the
            // owner their own library, on the owner's own screen.
            "display_photo",
            "display_results",
            "show_comparison",
            "open_album",
            "show_timeline",
            "navigate_to",
            "show_graph",
            // Drafting an edit changes nothing the owner keeps, so it ships
            // granted; `commit_edit` is a write and stays denied (spec §8.2).
            "preview_edit",
            "discard_edit",
        ]
    );

    // Unknown methods are JSON-RPC errors.
    let resp = request(
        &server,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "nope" }),
    );
    assert_eq!(resp["error"]["code"], -32601);
}

#[test]
fn overview_summary_and_events() {
    let (server, _, _, _, event_id) = seeded();

    let (err, overview) = call_tool(&server, "get_overview", json!({}));
    assert!(!err);
    assert_eq!(overview["photos"], 3);
    assert_eq!(overview["top_entities"][0]["label"], "Fenton");
    assert_eq!(overview["top_entities"][0]["photos"], 2);
    assert_eq!(overview["recent_events"][0]["kind"], "gathering");

    let (err, summary) = call_tool(
        &server,
        "get_summary",
        json!({ "scope": "month", "id": "2025-03" }),
    );
    assert!(!err);
    assert_eq!(summary["summary"], "Mar 2025 — 2 photos across 2 days.");
    assert_eq!(summary["stats"]["photos"], 2);

    let (err, msg) = call_tool(
        &server,
        "get_summary",
        json!({ "scope": "month", "id": "1999-01" }),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("no rollup"));

    let (err, events) = call_tool(&server, "get_events", json!({}));
    assert!(!err);
    assert_eq!(events["events"][0]["id"], event_id);
    let (_, trips) = call_tool(&server, "get_events", json!({ "kind": "trip" }));
    assert!(trips["events"].as_array().unwrap().is_empty());
}

#[test]
fn photo_tools_hide_vaulted_everywhere() {
    let (server, a, b, vaulted, _) = seeded();

    // Search: caption FTS finds the dog photos; the vaulted one never shows.
    let (err, found) = call_tool(&server, "search_photos", json!({ "query": "dog" }));
    assert!(!err);
    let ids: Vec<i64> = found["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert!(ids.contains(&a.0) && ids.contains(&b.0));
    assert!(!ids.contains(&vaulted.0));

    // Timeline: newest first, vaulted dropped.
    let (err, timeline) = call_tool(&server, "get_timeline", json!({ "limit": 10 }));
    assert!(!err);
    let ids: Vec<i64> = timeline["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![b.0, a.0]);

    // OCR text is searchable and exposed in details.
    let (err, by_tag) = call_tool(&server, "search_photos", json!({ "query": "TX-4471" }));
    assert!(!err);
    assert_eq!(by_tag["photos"][0]["id"], b.0);
    let (err, details) = call_tool(&server, "get_photo_details", json!({ "id": b.0 }));
    assert!(!err);
    assert_eq!(details["ocr"][0]["text"], "TX-4471");

    // Details: real photo has place + caption; vaulted photo does not exist.
    let (err, details) = call_tool(&server, "get_photo_details", json!({ "id": a.0 }));
    assert!(!err);
    assert_eq!(details["photo"]["place"], "Fenton");
    assert_eq!(details["captions"][0]["text"], "a dog in the yard");
    assert!(details["ocr"].as_array().unwrap().is_empty());
    let (err, msg) = call_tool(&server, "get_photo_details", json!({ "id": vaulted.0 }));
    assert!(err);
    assert!(msg.as_str().unwrap().contains("not found"));

    // Similarity: the vaulted near-twin of `a` must never rank; `b` does.
    let (err, similar) = call_tool(&server, "find_similar", json!({ "id": a.0 }));
    assert!(!err);
    assert_eq!(similar["model"], "mock");
    let ids: Vec<i64> = similar["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![b.0]);
}

#[test]
fn tool_errors_are_agent_readable() {
    let (server, ..) = seeded();

    // Unknown tool → protocol error.
    let resp = request(
        &server,
        json!({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": { "name": "launch_missiles", "arguments": {} },
        }),
    );
    assert_eq!(resp["error"]["code"], -32602);

    // Missing argument → isError result, not a protocol failure.
    let (err, msg) = call_tool(&server, "search_photos", json!({}));
    assert!(err);
    assert!(msg.as_str().unwrap().contains("query"));

    // Malformed JSON → parse error with null id.
    let resp: Value =
        serde_json::from_str(&server.handle_line("this is not json").unwrap()).unwrap();
    assert_eq!(resp["error"]["code"], -32700);
    assert!(resp["id"].is_null());
}

#[test]
fn grants_gate_tools_and_every_call_is_audited() {
    let store = SqliteStore::open_in_memory().unwrap();
    add_photo(&store, 9, MARCH, "Fenton", "a dog", false);
    // The owner denies one otherwise-default-granted tool to this agent.
    store.set_grant("watcher", "find_similar", false).unwrap();
    let server = McpServer::with_agent(store, "watcher");

    // tools/list shows only what this agent may call.
    let resp = request(
        &server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    );
    let names: Vec<&str> = resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"get_overview"));
    assert!(!names.contains(&"find_similar"));

    // Granted tool runs; denied tool returns an agent-readable refusal.
    let (err, _) = call_tool(&server, "get_overview", json!({}));
    assert!(!err);
    let (err, msg) = call_tool(&server, "find_similar", json!({ "id": 1 }));
    assert!(err);
    assert!(
        msg.as_str().unwrap().contains("permission denied"),
        "got: {msg}"
    );

    // Unknown tools are protocol errors and never reach the audit log.
    let resp = request(
        &server,
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "launch_missiles", "arguments": {} },
        }),
    );
    assert_eq!(resp["error"]["code"], -32602);

    // Audit: newest first — the denied call, then the allowed one.
    let audit = server.store().recent_audit(10).unwrap();
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].agent, "watcher");
    assert_eq!(audit[0].tool, "find_similar");
    assert!(!audit[0].allowed);
    assert!(!audit[0].ok);
    assert_eq!(audit[0].args_json, r#"{"id":1}"#);
    assert_eq!(audit[1].tool, "get_overview");
    assert!(audit[1].allowed);
    assert!(audit[1].ok);

    // Re-granting restores the tool; a domain failure audits allowed+not-ok.
    server
        .store()
        .set_grant("watcher", "find_similar", true)
        .unwrap();
    let (err, msg) = call_tool(&server, "find_similar", json!({ "id": 999 }));
    assert!(err);
    assert!(msg.as_str().unwrap().contains("not found"));
    let audit = server.store().recent_audit(1).unwrap();
    assert!(audit[0].allowed);
    assert!(!audit[0].ok);
}

#[test]
fn face_tools_are_off_until_granted() {
    use tessera_core::FaceStore;

    let store = SqliteStore::open_in_memory().unwrap();
    let p = add_photo(&store, 21, MARCH, "Fenton", "family", false);
    store
        .put_faces(
            p,
            1,
            &[tessera_core::NewFace {
                bbox: "[0,0,10,10]".into(),
                embedding: vec![1.0, 0.0],
            }],
        )
        .unwrap();
    let faces = store.all_face_embeddings().unwrap();
    store.assign_cluster(faces[0].id, 1).unwrap();
    store.name_person(1, "Al").unwrap();
    let server = McpServer::with_agent(store, "claude");

    // Off by default: not listed, and calls are denied (spec §8.1).
    let resp = request(
        &server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    );
    let names: Vec<&str> = resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"get_person_clusters"));
    assert!(!names.contains(&"get_person"));
    let (err, msg) = call_tool(&server, "get_person_clusters", json!({}));
    assert!(err);
    assert!(msg.as_str().unwrap().contains("permission denied"));

    // The owner grants the face tools to this agent; now they answer.
    server
        .store()
        .set_grant("claude", "get_person_clusters", true)
        .unwrap();
    server
        .store()
        .set_grant("claude", "get_person", true)
        .unwrap();
    // A grant alone tells nothing: what an agent is told leaves this
    // computer, so it waits for the owner's agreement to share people.
    let (err, msg) = call_tool(&server, "get_person_clusters", json!({}));
    assert!(err);
    assert!(msg.as_str().unwrap().contains("not agreed"), "{msg}");
    let (err, msg) = call_tool(&server, "get_person", json!({ "cluster_id": 1 }));
    assert!(err);
    assert!(!msg.to_string().contains("Al"));
    // Agreed once — to words since changed: it still stands.
    server
        .store()
        .record_face_consent("an older wording")
        .unwrap();
    let (err, people) = call_tool(&server, "get_person_clusters", json!({}));
    assert!(!err);
    assert_eq!(people["people"][0]["display_name"], "Al");
    let (err, person) = call_tool(&server, "get_person", json!({ "cluster_id": 1 }));
    assert!(!err);
    assert_eq!(person["photos"][0]["id"], p.0);

    // Faces turned off: nothing about people, agreement or not.
    server.store().forget_faces().unwrap();
    let (err, msg) = call_tool(&server, "get_person_clusters", json!({}));
    assert!(err);
    assert!(msg.as_str().unwrap().contains("faces are off"), "{msg}");
}

#[test]
fn write_tools_are_denied_until_granted_and_attribute_the_agent() {
    let store = SqliteStore::open_in_memory().unwrap();
    let server = McpServer::with_agent(store, "claude");

    // Writes ask/deny by default (spec §8.2).
    let (err, msg) = call_tool(
        &server,
        "record_correction",
        json!({ "target": "place:Fenton", "after": { "label": "Home" } }),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("permission denied"));

    server
        .store()
        .set_grant("claude", "record_correction", true)
        .unwrap();
    let (err, out) = call_tool(
        &server,
        "record_correction",
        json!({ "target": "place:Fenton", "after": { "label": "Home" } }),
    );
    assert!(!err);
    assert!(out["recorded"].as_i64().unwrap() > 0);

    // The correction is stored and attributed to the calling agent.
    let stored = server.store().list_corrections(10).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].target, "place:Fenton");
    assert_eq!(stored[0].user.as_deref(), Some("claude"));
    assert_eq!(stored[0].after_json.as_deref(), Some(r#"{"label":"Home"}"#));

    // Malformed writes are agent-readable failures.
    let (err, msg) = call_tool(
        &server,
        "record_correction",
        json!({ "target": "place:X", "after": "not-an-object" }),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("after"));
}

fn read_resource(server: &McpServer<SqliteStore>, uri: &str) -> Value {
    let resp = request(
        server,
        json!({
            "jsonrpc": "2.0", "id": 5, "method": "resources/read",
            "params": { "uri": uri },
        }),
    );
    if let Some(err) = resp.get("error").filter(|e| !e.is_null()) {
        return json!({ "error": err["message"] });
    }
    let text = resp["result"]["contents"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

#[test]
fn resources_serve_context_dumps_under_policy() {
    let (server, a, ..) = seeded();
    // Build real rollups so timeline/overview resources have year digests.
    server
        .store()
        .put_rollup(
            tessera_core::RollupScope::Year,
            "2025",
            "2025 — 2 photos across 2 days.",
            "{}",
        )
        .unwrap();

    // Catalog: overview/places/events + the 2025 timeline; people hidden
    // (default-denied), even though clusters could exist.
    let resp = request(
        &server,
        json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list" }),
    );
    let uris: Vec<&str> = resp["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["uri"].as_str().unwrap())
        .collect();
    assert!(uris.contains(&"memory://overview"));
    assert!(uris.contains(&"memory://places"));
    assert!(uris.contains(&"memory://events/recent"));
    assert!(uris.contains(&"memory://timeline/2025"));
    assert!(!uris.contains(&"memory://people"));

    // Reads: a dumb agent gets a well-formed picture in one call each.
    let overview = read_resource(&server, "memory://overview");
    assert_eq!(overview["photos"], 3);
    assert_eq!(overview["years"][0]["year"], "2025");
    let places = read_resource(&server, "memory://places");
    assert_eq!(places["places"][0]["label"], "Fenton");
    let events = read_resource(&server, "memory://events/recent");
    assert_eq!(events["events"][0]["kind"], "gathering");
    let timeline = read_resource(&server, "memory://timeline/2025");
    // The vaulted photo stays out of the dump.
    assert_eq!(timeline["photos"].as_array().unwrap().len(), 2);
    assert_eq!(timeline["photos"][0]["id"], a.0);

    // Denied resources refuse with a protocol error and land in the audit.
    let denied = read_resource(&server, "memory://people");
    assert!(denied["error"]
        .as_str()
        .unwrap()
        .contains("permission denied"));
    let audit = server.store().recent_audit(1).unwrap();
    assert_eq!(audit[0].tool, "memory://people");
    assert!(!audit[0].allowed);

    // Owner grants the URI; the read works and joins the audit trail.
    server
        .store()
        .set_grant("default", "memory://people", true)
        .unwrap();
    // Granted, but the owner has not agreed to share people: nothing
    // about people.
    use tessera_core::FaceStore;
    let off = read_resource(&server, "memory://people");
    assert!(
        off["error"].as_str().unwrap().contains("not agreed"),
        "{off}"
    );
    server
        .store()
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();
    let people = read_resource(&server, "memory://people");
    assert!(people["people"].as_array().is_some());
    assert!(server.store().recent_audit(1).unwrap()[0].allowed);

    // Unknown years and unknown URIs are errors, not empty dumps.
    let missing = read_resource(&server, "memory://timeline/1999");
    assert!(missing["error"].as_str().unwrap().contains("1999"));
    let unknown = read_resource(&server, "memory://nope");
    assert!(
        unknown["error"].as_str().unwrap().contains("denied")
            || unknown["error"].as_str().unwrap().contains("unknown")
    );
}

#[test]
fn librarian_write_tools_curate_under_grants() {
    let (server, a, b, ..) = seeded();
    for tool in ["create_album", "set_sensitivity", "vault_photo"] {
        let (err, msg) = call_tool(&server, tool, json!({}));
        assert!(err, "{tool} should be denied by default");
        assert!(msg.as_str().unwrap().contains("permission denied"));
        server.store().set_grant("default", tool, true).unwrap();
    }

    // Album with members.
    let (err, album) = call_tool(
        &server,
        "create_album",
        json!({ "title": "Dog days", "photo_ids": [a.0, b.0] }),
    );
    assert!(!err);
    assert_eq!(album["photos"], 2);
    let album_id = album["album_id"].as_i64().unwrap();
    assert!(album_id > 0);

    // Tier change works; vaulting via set_sensitivity is refused.
    let (err, out) = call_tool(
        &server,
        "set_sensitivity",
        json!({ "photo_id": a.0, "tier": "sensitive" }),
    );
    assert!(!err);
    assert_eq!(out["tier"], "sensitive");
    let (err, msg) = call_tool(
        &server,
        "set_sensitivity",
        json!({ "photo_id": a.0, "tier": "vaulted" }),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("vault_photo"));

    // Vaulting makes the photo vanish from every read tool.
    let (err, _) = call_tool(&server, "vault_photo", json!({ "photo_id": b.0 }));
    assert!(!err);
    let (err, msg) = call_tool(&server, "get_photo_details", json!({ "id": b.0 }));
    assert!(err);
    assert!(msg.as_str().unwrap().contains("not found"));
    let (_, found) = call_tool(&server, "search_photos", json!({ "query": "dog" }));
    let ids: Vec<i64> = found["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert!(!ids.contains(&b.0));
    // …and re-vaulting a vaulted photo reads as gone, not toggled back.
    let (err, _) = call_tool(&server, "vault_photo", json!({ "photo_id": b.0 }));
    assert!(err);
}

#[test]
fn tag_photos_writes_searchable_user_tags() {
    let (server, a, b, vaulted, _) = seeded();
    let (err, _) = call_tool(
        &server,
        "tag_photos",
        json!({ "photo_ids": [a.0], "tag": "Job-Site" }),
    );
    assert!(err, "denied by default");
    server
        .store()
        .set_grant("default", "tag_photos", true)
        .unwrap();

    let (err, out) = call_tool(
        &server,
        "tag_photos",
        json!({ "photo_ids": [a.0, b.0], "tag": "Job-Site" }),
    );
    assert!(!err);
    assert_eq!(out["tag"], "job-site");
    assert_eq!(out["photos"], 2);

    // Searchable at once; visible in details; vaulted targets refused whole.
    let (_, found) = call_tool(&server, "search_photos", json!({ "query": "job-site" }));
    assert_eq!(found["photos"].as_array().unwrap().len(), 2);
    let (_, details) = call_tool(&server, "get_photo_details", json!({ "id": a.0 }));
    assert_eq!(details["tags"][0]["tag"], "job-site");
    assert_eq!(details["tags"][0]["source"], "user");
    let (err, msg) = call_tool(
        &server,
        "tag_photos",
        json!({ "photo_ids": [a.0, vaulted.0], "tag": "x" }),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("not found"));
    // The batch was rejected atomically — no partial tag landed.
    let (_, found) = call_tool(&server, "search_photos", json!({ "query": "x" }));
    assert!(found["photos"].as_array().unwrap().is_empty());
}

#[test]
fn highlights_rank_photographs_and_details_carry_appearance() {
    use tessera_core::{AppearanceStore, MediaKind, NewAppearance, Swatch};

    let (server, a, b, v, _) = seeded();
    let facts = |kind: MediaKind, aesthetic: f32, color: &str| NewAppearance {
        kind,
        sharpness: 0.7,
        exposure: 0.8,
        colorfulness: 0.5,
        aesthetic,
        colors: vec![Swatch {
            name: color.to_string(),
            hex: "#dc1e1e".to_string(),
            fraction: 0.6,
        }],
    };
    let store = server.store();
    store
        .put_appearance(a, 1, &facts(MediaKind::Photo, 0.9, "green"))
        .unwrap();
    store
        .put_appearance(b, 1, &facts(MediaKind::Photo, 0.4, "red"))
        .unwrap();
    // The vaulted photo scores highest and must still never surface.
    store
        .put_appearance(v, 1, &facts(MediaKind::Photo, 0.99, "gray"))
        .unwrap();

    let (is_error, payload) = call_tool(&server, "get_highlights", json!({}));
    assert!(!is_error);
    let ids: Vec<i64> = payload["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![a.0, b.0]);

    let (_, payload) = call_tool(&server, "get_highlights", json!({ "limit": 1 }));
    assert_eq!(payload["photos"].as_array().unwrap().len(), 1);

    // Per-photo appearance facts ride along with the other extractions.
    let (_, payload) = call_tool(&server, "get_photo_details", json!({ "id": b.0 }));
    assert_eq!(payload["appearance"]["kind"], "photo");
    assert_eq!(payload["appearance"]["colors"][0]["name"], "red");
}

#[test]
fn batches_and_notifications_share_one_dispatch() {
    let (server, ..) = seeded();

    // A batch comes back as an array, with notifications answered by silence.
    let line = json!([
        { "jsonrpc": "2.0", "id": 1, "method": "ping" },
        { "jsonrpc": "2.0", "method": "notifications/initialized" },
        { "jsonrpc": "2.0", "id": 2, "method": "initialize" },
    ])
    .to_string();
    let resp: Value = serde_json::from_str(&server.handle_line(&line).unwrap()).unwrap();
    let responses = resp.as_array().expect("a batch answers as an array");
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[1]["result"]["protocolVersion"], "2025-03-26");

    // A batch of nothing but notifications says nothing at all.
    assert!(server
        .handle_line(
            &json!([{ "jsonrpc": "2.0", "method": "notifications/initialized" }]).to_string()
        )
        .is_none());

    // An empty batch is a malformed request, not silence.
    let resp: Value = serde_json::from_str(&server.handle_line("[]").unwrap()).unwrap();
    assert_eq!(resp["error"]["code"], -32600);

    // Unparseable input is a parse error on the stdio transport too.
    let resp: Value = serde_json::from_str(&server.handle_line("{nope").unwrap()).unwrap();
    assert_eq!(resp["error"]["code"], -32700);
}

/// A screen that records what it was told to show — the test stand-in for a
/// GUI on the other end of the daemon's event stream.
#[derive(Default)]
struct RecordingScreen {
    views: std::sync::Mutex<Vec<tessera_mcp::View>>,
}

impl tessera_mcp::Presenter for RecordingScreen {
    fn present(&self, view: &tessera_mcp::View) -> bool {
        self.views.lock().unwrap().push(view.clone());
        true
    }
}

impl RecordingScreen {
    fn last(&self) -> Option<tessera_mcp::View> {
        self.views.lock().unwrap().last().cloned()
    }

    fn count(&self) -> usize {
        self.views.lock().unwrap().len()
    }
}

/// Drive a tool through a connection with a screen attached, the way the
/// daemon does. Returns the tool's JSON payload.
fn present_call(
    store: &SqliteStore,
    screen: &RecordingScreen,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    let conn = tessera_mcp::Connection::new(store, "claude").with_screen(screen);
    let message = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args },
    });
    let resp = tessera_mcp::dispatch(&conn, &message).expect("a request gets a response");
    let result = &resp["result"];
    let text = result["content"][0]["text"].as_str().unwrap().to_string();
    if result["isError"].as_bool().unwrap_or(false) {
        return Err(text);
    }
    Ok(serde_json::from_str(&text).unwrap())
}

#[test]
fn presentation_tools_drive_the_screen_and_report_whether_anyone_looked() {
    use tessera_mcp::View;

    let store = SqliteStore::open_in_memory().unwrap();
    let a = add_photo(&store, 1, MARCH, "Fenton", "a dog in the yard", false);
    let b = add_photo(
        &store,
        2,
        MARCH + 86_400_000,
        "Fenton",
        "a red truck",
        false,
    );
    let vaulted = add_photo(&store, 3, MARCH, "Fenton", "secret", true);
    let screen = RecordingScreen::default();

    // display_photo puts one photo up and hands back its URLs.
    let out = present_call(&store, &screen, "display_photo", json!({ "id": a.0 })).unwrap();
    assert_eq!(out["shown"], true);
    assert_eq!(out["file_url"], format!("/api/photos/{}/file", a.0));
    assert_eq!(screen.last(), Some(View::Photo { photo_id: a.0 }));

    // A query becomes a titled grid…
    let out = present_call(
        &store,
        &screen,
        "display_results",
        json!({ "query": "truck" }),
    )
    .unwrap();
    assert_eq!(out["photos"].as_array().unwrap().len(), 1);
    assert_eq!(
        screen.last(),
        Some(View::Results {
            title: "truck".into(),
            photo_ids: vec![b.0],
        })
    );

    // …and an assembled set keeps the agent's order, minus anything vaulted.
    let out = present_call(
        &store,
        &screen,
        "display_results",
        json!({ "photo_ids": [b.0, vaulted.0, a.0], "title": "picks" }),
    )
    .unwrap();
    assert_eq!(out["photos"].as_array().unwrap().len(), 2);
    assert_eq!(
        screen.last(),
        Some(View::Results {
            title: "picks".into(),
            photo_ids: vec![b.0, a.0],
        })
    );

    // Comparison is bounded, and a vaulted photo named outright is "not found".
    // A refused call must also leave the screen exactly as it was.
    let before = screen.count();
    let err = present_call(
        &store,
        &screen,
        "show_comparison",
        json!({ "photo_ids": [a.0] }),
    )
    .unwrap_err();
    assert!(err.contains("2 to 4"), "{err}");
    assert_eq!(screen.count(), before, "a refused call shows nothing");

    let err = present_call(
        &store,
        &screen,
        "show_comparison",
        json!({ "photo_ids": [a.0, vaulted.0] }),
    )
    .unwrap_err();
    assert!(err.contains("not found"), "{err}");
    let out = present_call(
        &store,
        &screen,
        "show_comparison",
        json!({ "photo_ids": [a.0, b.0] }),
    )
    .unwrap();
    assert_eq!(out["shown"], true);
    assert_eq!(
        screen.last(),
        Some(View::Comparison {
            photo_ids: vec![a.0, b.0]
        })
    );

    // navigate_to speaks the GUI's own vocabulary.
    present_call(
        &store,
        &screen,
        "navigate_to",
        json!({ "target": "timeline" }),
    )
    .unwrap();
    assert_eq!(screen.last(), Some(View::Timeline));
    present_call(
        &store,
        &screen,
        "navigate_to",
        json!({ "target": "highlights" }),
    )
    .unwrap();
    assert_eq!(screen.last(), Some(View::Highlights));
    present_call(
        &store,
        &screen,
        "navigate_to",
        json!({ "target": "search:truck" }),
    )
    .unwrap();
    assert!(matches!(screen.last(), Some(View::Results { .. })));
    let err =
        present_call(&store, &screen, "navigate_to", json!({ "target": "moon" })).unwrap_err();
    assert!(err.contains("unknown target"), "{err}");
    let err = present_call(
        &store,
        &screen,
        "navigate_to",
        json!({ "target": "event:999" }),
    )
    .unwrap_err();
    assert!(err.contains("not found"), "{err}");

    // Headless, the same call still answers — and says nobody is looking.
    let views_before = screen.count();
    let conn = tessera_mcp::Connection::new(&store, "claude");
    let message = json!({
        "jsonrpc": "2.0", "id": 9, "method": "tools/call",
        "params": { "name": "display_photo", "arguments": { "id": a.0 } },
    });
    let resp = tessera_mcp::dispatch(&conn, &message).unwrap();
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    let payload: Value = serde_json::from_str(text).unwrap();
    assert_eq!(payload["shown"], false);
    assert_eq!(payload["photo"]["id"], a.0);
    assert_eq!(
        screen.count(),
        views_before,
        "the headless call touched no screen"
    );
}

#[test]
fn show_graph_draws_co_appearance_and_leaves_the_vault_out() {
    use tessera_core::EntityKind;
    use tessera_mcp::View;

    let store = SqliteStore::open_in_memory().unwrap();
    let a = add_photo(&store, 1, MARCH, "Fenton", "truck and dog", false);
    let b = add_photo(&store, 2, MARCH, "Fenton", "truck alone", false);
    let hidden = add_photo(&store, 3, MARCH, "Fenton", "secret", true);

    let truck = store.put_entity(EntityKind::Vehicle, "the truck").unwrap();
    let dog = store.put_entity(EntityKind::Pet, "the dog").unwrap();
    let ghost = store
        .put_entity(EntityKind::Person, "vaulted only")
        .unwrap();
    store.add_appearance(truck, a, 1.0).unwrap();
    store.add_appearance(truck, b, 1.0).unwrap();
    store.add_appearance(dog, a, 1.0).unwrap();
    store.add_appearance(ghost, hidden, 1.0).unwrap();

    let screen = RecordingScreen::default();
    let out = present_call(&store, &screen, "show_graph", json!({})).unwrap();

    // The truck carries two photos, the dog one, and the pair share one.
    let node = |id: i64| {
        out["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .cloned()
    };
    assert_eq!(node(truck.0).unwrap()["photos"], 2);
    assert_eq!(node(dog.0).unwrap()["photos"], 1);
    // An entity seen only in a vaulted photo is a node with nothing behind it
    // and no edges — the vault leaks neither a photo nor a connection.
    assert_eq!(node(ghost.0).unwrap()["photos"], 0);
    let edges = out["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0]["photos"], 1);

    // Focused, the graph keeps the center and whoever actually shares a frame.
    let out = present_call(
        &store,
        &screen,
        "show_graph",
        json!({ "focus_entity": dog.0 }),
    )
    .unwrap();
    let ids: Vec<i64> = out["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![dog.0, truck.0]);
    assert!(matches!(
        screen.last(),
        Some(View::Graph {
            focus_entity: Some(_),
            ..
        })
    ));

    let err = present_call(
        &store,
        &screen,
        "show_graph",
        json!({ "focus_entity": 9999 }),
    )
    .unwrap_err();
    assert!(err.contains("not found"), "{err}");
}

#[test]
fn an_agent_can_name_a_thing_instead_of_guessing_at_text() {
    // "Show me pole 273" through keyword search matches any photo whose text
    // happens to contain 273 — a coordinate, another number, a misread. The
    // thing itself is what the agent should be able to ask for.
    let (server, a, b, vaulted, _) = seeded();
    let store = server.store();
    let pole = store.put_entity(EntityKind::Object, "index 273").unwrap();
    store.add_appearance(pole, a, 1.0).unwrap();
    store.add_appearance(pole, b, 1.0).unwrap();
    let hidden = store.put_entity(EntityKind::Object, "index 999").unwrap();
    store.add_appearance(hidden, vaulted, 1.0).unwrap();

    let (err, found) = call_tool(&server, "find_entity", json!({ "query": "273" }));
    assert!(!err);
    assert_eq!(found["entities"].as_array().unwrap().len(), 1);
    assert_eq!(found["entities"][0]["label"], "index 273");
    assert_eq!(found["entities"][0]["photos"], 2);

    let (err, one) = call_tool(&server, "get_entity", json!({ "id": pole.0 }));
    assert!(!err);
    assert_eq!(one["entity"]["label"], "index 273");
    let ids: Vec<i64> = one["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&a.0) && ids.contains(&b.0));

    // A thing known only from vaulted photos is not a thing this agent knows.
    let (_, none) = call_tool(&server, "find_entity", json!({ "query": "999" }));
    assert!(none["entities"].as_array().unwrap().is_empty());
    let (_, hidden_one) = call_tool(&server, "get_entity", json!({ "id": hidden.0 }));
    assert!(hidden_one["photos"].as_array().unwrap().is_empty());
}

/// The ids a list tool returned.
fn ids_of(result: &Value) -> Vec<i64> {
    result["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect()
}

/// Spec §9.1: vaulted photos are hidden from every agent, unless the owner
/// lets one named agent into one vault — and even then only while it is
/// unlocked. The grant says who may look; the lock says whether anyone can.
#[test]
fn one_agent_can_be_let_into_one_vault_while_it_is_open() {
    let (server, a, _, vaulted, _) = seeded();
    let store = server.store();
    let vault = store.list_vaults().unwrap()[0].id;
    let search =
        |server| ids_of(&call_tool(server, "search_photos", json!({ "query": "secret" })).1);

    // Let in, but locked: nothing. The grant is not a key.
    store
        .set_grant("default", &tessera_core::vault_grant(vault), true)
        .unwrap();
    assert!(search(&server).is_empty());

    // Unlocked: every read tool sees in.
    store.unlock_vault(vault).unwrap();
    assert_eq!(search(&server), vec![vaulted.0]);
    let (err, details) = call_tool(&server, "get_photo_details", json!({ "id": vaulted.0 }));
    assert!(!err);
    assert_eq!(details["captions"][0]["text"], "secret");
    let (_, timeline) = call_tool(&server, "get_timeline", json!({ "limit": 10 }));
    assert!(ids_of(&timeline).contains(&vaulted.0));
    let (_, similar) = call_tool(&server, "find_similar", json!({ "id": a.0 }));
    assert_eq!(ids_of(&similar)[0], vaulted.0, "the near-twin ranks first");

    // To look is not to act: writes still cannot reach it.
    store.set_grant("default", "tag_photos", true).unwrap();
    let (err, msg) = call_tool(
        &server,
        "tag_photos",
        json!({ "photo_ids": [vaulted.0], "tag": "x" }),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("not found"));

    // Locked again: gone again, with the grant still standing.
    store.lock_vault(vault).unwrap();
    assert!(search(&server).is_empty());
    let (err, _) = call_tool(&server, "get_photo_details", json!({ "id": vaulted.0 }));
    assert!(err);

    // Deleting the vault takes the grant with it, so no later vault given
    // the same id inherits a permission the owner never gave it.
    store
        .delete_vault(vault, tessera_core::VaultContents::Release)
        .unwrap();
    assert!(store
        .list_grants("default")
        .unwrap()
        .iter()
        .all(|g| g.tool != tessera_core::vault_grant(vault)));
    // And the id *is* handed out again.
    let next = store.create_vault("Medical").unwrap();
    assert_eq!(next, vault, "SQLite reuses the id of a deleted last row");
    store.put_in_vault(vaulted, Some(next)).unwrap();
    store.unlock_vault(next).unwrap();
    assert!(search(&server).is_empty(), "the new vault inherits nothing");
}

/// A second agent on the same library, with the vault open and let into by
/// someone else, is still refused.
#[test]
fn a_vault_grant_belongs_to_one_agent() {
    let store = SqliteStore::open_in_memory().unwrap();
    let hidden = add_photo(&store, 1, MARCH, "Fenton", "secret", true);
    let vault = store.list_vaults().unwrap()[0].id;
    store.unlock_vault(vault).unwrap();
    store
        .set_grant("trusted", &tessera_core::vault_grant(vault), true)
        .unwrap();
    let server = McpServer::with_agent(store, "stranger");
    let (_, found) = call_tool(&server, "search_photos", json!({ "query": "secret" }));
    assert!(ids_of(&found).is_empty());
    let (err, _) = call_tool(&server, "get_photo_details", json!({ "id": hidden.0 }));
    assert!(err);
}

/// Another hub, as far as the peer tools can tell: it remembers what it
/// was asked and answers with what it was given.
#[derive(Default)]
struct FakeHub {
    asked: std::sync::Mutex<Vec<(i64, i64, Value)>>,
}

impl tessera_mcp::Federation for FakeHub {
    fn shares(&self) -> Result<Value, String> {
        Ok(json!({ "shares": [{ "peer": 1, "share": 7, "name": "Job 42" }] }))
    }

    fn search(&self, peer: i64, share: i64, question: &Value) -> Result<Value, String> {
        self.asked
            .lock()
            .unwrap()
            .push((peer, share, question.clone()));
        if share != 7 {
            return Err("no such share".into());
        }
        Ok(json!({ "total": 0, "photos": [] }))
    }

    fn look(&self, _peer: i64, share: i64, _photo: &str) -> Result<(String, Vec<u8>), String> {
        if share != 7 {
            return Err("the owner has not let agents search this share".into());
        }
        Ok(("image/jpeg".into(), b"fake-jpeg".to_vec()))
    }

    fn summary(&self, peer: i64, share: i64) -> Result<Value, String> {
        self.asked
            .lock()
            .unwrap()
            .push((peer, share, json!("summary")));
        if share != 7 {
            return Err("no such share".into());
        }
        Ok(json!({ "photos": 3, "months": [{ "month": "2024-05", "photos": 3 }] }))
    }

    fn hubs(&self) -> Result<Value, String> {
        Ok(json!({ "hubs": [{ "peer": 1, "name": "Laura's laptop", "shared": [], "spaces": [] }] }))
    }
}

fn peer_call(
    store: &SqliteStore,
    hub: Option<&FakeHub>,
    name: &str,
    args: Value,
) -> (bool, String) {
    let conn = tessera_mcp::Connection::new(store, "claude");
    let conn = match hub {
        Some(h) => conn.with_peers(h),
        None => conn,
    };
    let message = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args },
    });
    let resp = tessera_mcp::dispatch(&conn, &message).expect("a request gets a response");
    let result = &resp["result"];
    (
        result["isError"].as_bool().unwrap_or(false),
        result["content"][0]["text"].as_str().unwrap().to_string(),
    )
}

#[test]
fn peer_tools_are_off_until_granted_and_pass_the_question_on_as_asked() {
    let store = SqliteStore::open_in_memory().unwrap();
    let hub = FakeHub::default();

    // Off: these send an agent's words to someone else's hub.
    let (failed, text) = peer_call(&store, Some(&hub), "list_peer_shares", json!({}));
    assert!(failed, "{text}");
    assert_eq!(tessera_mcp::category("search_peer_share"), "peers");

    store.set_grant("claude", "list_peer_shares", true).unwrap();
    store
        .set_grant("claude", "search_peer_share", true)
        .unwrap();
    let (failed, text) = peer_call(&store, Some(&hub), "list_peer_shares", json!({}));
    assert!(!failed, "{text}");
    assert!(text.contains("Job 42"));

    // Days become the half-open span the other hub reads; the last day is
    // in it.
    let (failed, text) = peer_call(
        &store,
        Some(&hub),
        "search_peer_share",
        json!({ "peer": 1, "share": 7, "text": "red truck",
                "date_from": "2024-05-01", "date_to": "2024-05-01", "limit": 5 }),
    );
    assert!(!failed, "{text}");
    let asked = hub.asked.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        asked,
        (
            1,
            7,
            json!({ "text": "red truck", "place": null, "from": 1_714_521_600_000_i64,
                    "to": 1_714_521_600_000_i64 + 86_400_000, "limit": 5 })
        )
    );

    // The other hub's refusal reaches the agent in its words; a bad date
    // never leaves.
    let (failed, text) = peer_call(
        &store,
        Some(&hub),
        "search_peer_share",
        json!({ "peer": 1, "share": 8 }),
    );
    assert!(failed && text.contains("no such share"), "{text}");
    let before = hub.asked.lock().unwrap().len();
    let (failed, text) = peer_call(
        &store,
        Some(&hub),
        "search_peer_share",
        json!({ "peer": 1, "share": 7, "date_from": "last May" }),
    );
    assert!(failed && text.contains("YYYY-MM-DD"), "{text}");
    assert_eq!(hub.asked.lock().unwrap().len(), before);

    // Without a hub — the stdio binary — they say so.
    let (failed, text) = peer_call(&store, None, "list_peer_shares", json!({}));
    assert!(failed && text.contains("no hub"), "{text}");
}

#[test]
fn an_agent_sees_a_peer_photo_as_an_image_only_when_granted() {
    let store = SqliteStore::open_in_memory().unwrap();
    let hub = FakeHub::default();
    let call = |args: Value| {
        let conn = tessera_mcp::Connection::new(&store, "claude").with_peers(&hub);
        let message = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "view_peer_photo", "arguments": args },
        });
        tessera_mcp::dispatch(&conn, &message).unwrap()["result"].clone()
    };
    let photo = json!({ "peer": 1, "share": 7, "photo": "ab12" });

    // Off here as well as there: an agent looking is a request to another hub.
    assert_eq!(tessera_mcp::category("view_peer_photo"), "peers");
    assert_eq!(call(photo.clone())["isError"], true);

    store.set_grant("claude", "view_peer_photo", true).unwrap();
    let result = call(photo);
    assert_eq!(result["isError"], false);
    let content = result["content"].as_array().unwrap();
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/jpeg");
    assert_eq!(content[1]["data"], "ZmFrZS1qcGVn"); // b"fake-jpeg"
                                                    // The text half says what it is, without the bytes in it.
    let text = content[0]["text"].as_str().unwrap();
    assert!(
        text.contains("\"bytes\": 9") && !text.contains("$image"),
        "{text}"
    );

    // The other hub's refusal, in its words.
    let result = call(json!({ "peer": 1, "share": 8, "photo": "ab12" }));
    assert_eq!(result["isError"], true);
    assert!(result["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("not let agents"));
}

#[test]
fn on_this_day_reaches_back_by_year_and_keeps_the_vault_shut() {
    let store = SqliteStore::open_in_memory().unwrap();
    // 1 March 2025: two photos, one vaulted; and one from the next day.
    let a = add_photo(
        &store,
        1,
        MARCH + 3_600_000,
        "Fenton",
        "a dog in the yard",
        false,
    );
    add_photo(
        &store,
        2,
        MARCH + 7_200_000,
        "Fenton",
        "a dog by a truck",
        true,
    );
    add_photo(
        &store,
        3,
        MARCH + 86_400_000,
        "Fenton",
        "the next day",
        false,
    );
    let server = McpServer::new(store);

    let (failed, got) = call_tool(&server, "get_on_this_day", json!({ "date": "2026-03-01" }));
    assert!(!failed, "{got}");
    assert_eq!(got["date"], "03-01");
    assert_eq!(got["years"][0]["year"], 2025);
    assert_eq!(got["years"][0]["years_ago"], 1);
    let ids: Vec<i64> = got["years"][0]["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![a.0], "the vaulted one is not there");

    // Only years before the one given.
    let (_, got) = call_tool(&server, "get_on_this_day", json!({ "date": "2025-03-01" }));
    assert_eq!(got["years"], json!([]));
    let (failed, said) = call_tool(&server, "get_on_this_day", json!({ "date": "March 1" }));
    assert!(failed && said.as_str().unwrap().contains("MM-DD"), "{said}");
}

#[test]
fn an_agent_is_offered_what_to_gather_and_people_only_when_granted() {
    use tessera_core::{
        AlbumStore, BrainStore, EventKind, FaceStore, NewFace, NewPhoto, Timestamp,
    };

    let store = SqliteStore::open_in_memory().unwrap();
    // Mom (1) and Grandpa (2) in seven photos together, 2015–2018; a
    // trip of nine photos in 2019. None opened.
    let photo = |seed: u8, at: Timestamp, people: &[i64]| {
        let mut p = NewPhoto::new(
            tessera_core::ContentHash::from_bytes([seed; 32]),
            format!("/lib/{seed}.jpg"),
            "image/jpeg",
        );
        p.taken_at = Some(at);
        let id = store.insert_photo(&p).unwrap();
        let faces: Vec<NewFace> = people
            .iter()
            .enumerate()
            .map(|(i, c)| NewFace {
                bbox: format!("[{},0,20,20]", i * 30),
                embedding: vec![*c as f32],
            })
            .collect();
        store.put_faces(id, 1, &faces).unwrap();
        for (f, c) in store.faces_for(id).unwrap().into_iter().zip(people) {
            store.assign_cluster(f.id, *c).unwrap();
        }
    };
    for i in 0..7u8 {
        photo(
            100 + i,
            Timestamp::from_civil(2015 + i64::from(i / 2), 6, 1).unwrap(),
            &[1, 2],
        );
    }
    let trip = Timestamp::from_civil(2019, 8, 10).unwrap();
    for i in 0..9u8 {
        photo(120 + i, Timestamp(trip.0 + i64::from(i) * 3_600_000), &[]);
    }
    store
        .put_event(
            EventKind::Trip,
            "Trip to Fenton",
            trip,
            Timestamp(trip.0 + 8 * 3_600_000),
            Some("Fenton"),
            &[],
        )
        .unwrap();
    store.name_person(1, "Mom").unwrap();
    store.name_person(2, "Grandpa").unwrap();
    let server = McpServer::with_agent(store, "claude");

    // A read, granted: but people are the face layer's, and this agent
    // was not let see them — so only the trip.
    let (err, got) = call_tool(&server, "get_suggestions", json!({}));
    assert!(!err, "{got}");
    let titles: Vec<&str> = got["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["Trip to Fenton, August 2019"]);
    assert!(!got.to_string().contains("Grandpa"));

    // Let it see people — once faces are on by the owner's agreement: Mom
    // and Grandpa come first.
    server
        .store()
        .set_grant("claude", "get_person", true)
        .unwrap();
    let (_, got) = call_tool(&server, "get_suggestions", json!({}));
    assert!(
        !got.to_string().contains("Grandpa"),
        "granted, but faces are off"
    );
    server
        .store()
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();
    let (_, got) = call_tool(&server, "get_suggestions", json!({}));
    let first = &got["suggestions"][0];
    // Named in the order the owner photographs them most, alike here.
    assert_eq!(first["title"], "Grandpa & Mom");
    assert_eq!(first["count"], 7);
    assert_eq!(first["photos"].as_array().unwrap().len(), 6);
    assert!(first["sentence"]
        .as_str()
        .unwrap()
        .starts_with("7 photos of"));
    let key = first["key"].as_str().unwrap().to_string();

    // Answering is a write: denied until the owner grants it.
    let (err, msg) = call_tool(
        &server,
        "answer_suggestion",
        json!({ "key": key, "yes": true }),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("permission denied"));
    server
        .store()
        .set_grant("claude", "answer_suggestion", true)
        .unwrap();
    let (err, made) = call_tool(
        &server,
        "answer_suggestion",
        json!({ "key": key, "yes": true }),
    );
    assert!(!err, "{made}");
    let album = tessera_core::AlbumId(made["album"].as_i64().unwrap());
    assert_eq!(server.store().album_photos(album).unwrap().len(), 7);
    // On the record as the agent's, and not offered again.
    let said = server.store().corrections_for("suggestion:").unwrap();
    assert_eq!(said[0].user.as_deref(), Some("claude"));
    let (_, got) = call_tool(&server, "get_suggestions", json!({}));
    assert!(!got.to_string().contains(&key));

    // The album is named for them and holds the photos faces picked: an
    // agent let see people may open it; to one that is not, it does not
    // exist.
    let open = |agent: &str| {
        let conn = tessera_mcp::Connection::new(server.store(), agent);
        let message = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "open_album", "arguments": { "album_id": album.0 } },
        });
        tessera_mcp::dispatch(&conn, &message).unwrap()
    };
    let theirs = open("claude");
    assert!(
        !theirs["result"]["isError"].as_bool().unwrap_or(false),
        "{theirs}"
    );
    assert!(theirs.to_string().contains("Grandpa"));
    let other = open("other");
    assert!(
        other["result"]["isError"].as_bool().unwrap_or(false),
        "{other}"
    );
    assert!(other.to_string().contains("not found"));
    assert!(!other.to_string().contains("Grandpa"));
}

/// An agent's `record_correction` cannot write what only the owner's own
/// screen records: undoing one of those acts on the face layer, an album
/// or a photo, so a planted one would be carried out by the owner's undo —
/// a face filed into a person, and with it into a share by person.
#[test]
fn an_agent_cannot_plant_corrections_the_owners_undo_would_carry_out() {
    let store = SqliteStore::open_in_memory().unwrap();
    store
        .set_grant("claude", "record_correction", true)
        .unwrap();
    let server = McpServer::with_agent(store, "claude");
    for target in [
        "face:1",
        "faces:2",
        "person:3",
        "Person:3",
        " suggestion:faded:abc",
        "rescue:4",
    ] {
        let (err, msg) = call_tool(
            &server,
            "record_correction",
            json!({ "target": target, "before": { "cluster": 9, "confirmed": true }, "after": { "cluster": 1 } }),
        );
        assert!(err, "{target} should be refused");
        assert!(msg.as_str().unwrap().contains("owner"), "{msg}");
    }
    assert!(server.store().list_corrections(10).unwrap().is_empty());
    // What agents may correct, they still may.
    let (err, _) = call_tool(
        &server,
        "record_correction",
        json!({ "target": "place:Fenton", "after": { "label": "Fenton, MI" } }),
    );
    assert!(!err);
}

/// Opening someone's page on the owner's screen says they exist: only for
/// an agent the owner let see people, while faces are on.
#[test]
fn an_agent_opens_a_person_only_when_granted_people() {
    use tessera_core::FaceStore;
    use tessera_mcp::View;

    let store = SqliteStore::open_in_memory().unwrap();
    let p = add_photo(&store, 31, MARCH, "Fenton", "family", false);
    store
        .put_faces(
            p,
            1,
            &[tessera_core::NewFace {
                bbox: "[0,0,10,10]".into(),
                embedding: vec![1.0, 0.0],
            }],
        )
        .unwrap();
    let face = store.all_face_embeddings().unwrap()[0].id;
    store.assign_cluster(face, 1).unwrap();
    store.name_person(1, "Al").unwrap();
    let screen = RecordingScreen::default();
    let go = |store: &SqliteStore| {
        present_call(
            store,
            &screen,
            "navigate_to",
            json!({ "target": "person:1" }),
        )
    };
    let err = go(&store).unwrap_err();
    assert!(err.contains("not shared with this agent"), "{err}");
    store.set_grant("claude", "get_person", true).unwrap();
    assert!(go(&store).is_err(), "granted, but faces are off");
    store
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();
    go(&store).unwrap();
    assert_eq!(screen.last(), Some(View::Person { cluster_id: 1 }));
}

/// Hubs with more to say: one share open to words, one that carries only
/// times, one hub's shares closed to agents, and one hub offline.
#[derive(Default)]
struct ManyHubs {
    asked: std::sync::Mutex<Vec<(i64, i64, Value)>>,
}

impl tessera_mcp::Federation for ManyHubs {
    fn shares(&self) -> Result<Value, String> {
        Ok(json!({
            "shares": [
                { "peer": 1, "peer_name": "Laura", "share": 7, "name": "Job 42", "memory": "facts" },
                { "peer": 1, "peer_name": "Laura", "share": 9, "name": "Dates only", "memory": "none" },
            ],
            "closed_to_agents": [{ "peer": 2, "peer_name": "Sam", "shares": 1 }],
            "unreachable": ["Truck 7 did not answer (timed out)"],
        }))
    }

    fn search(&self, peer: i64, share: i64, question: &Value) -> Result<Value, String> {
        self.asked
            .lock()
            .unwrap()
            .push((peer, share, question.clone()));
        Ok(json!({ "total": 1, "photos": [{ "photo": "ab12", "place": "Belleville" }] }))
    }

    fn look(&self, _: i64, _: i64, _: &str) -> Result<(String, Vec<u8>), String> {
        Err("not here".into())
    }

    fn summary(&self, _: i64, _: i64) -> Result<Value, String> {
        Err("not here".into())
    }

    fn hubs(&self) -> Result<Value, String> {
        Err("not here".into())
    }
}

fn many_call(store: &SqliteStore, hub: &ManyHubs, name: &str, args: Value) -> (bool, Value) {
    let conn = tessera_mcp::Connection::new(store, "claude").with_peers(hub);
    let message = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args },
    });
    let resp = tessera_mcp::dispatch(&conn, &message).unwrap();
    let result = &resp["result"];
    let text = result["content"][0]["text"].as_str().unwrap();
    (
        result["isError"].as_bool().unwrap_or(false),
        serde_json::from_str(text).unwrap_or(Value::String(text.into())),
    )
}

#[test]
fn search_everywhere_asks_each_place_and_keeps_the_answers_apart() {
    let store = SqliteStore::open_in_memory().unwrap();
    let mine = add_photo(&store, 1, MARCH, "Fenton", "a red truck", false);
    add_photo(&store, 2, MARCH, "Fenton", "a red truck in the vault", true);
    let hub = ManyHubs::default();

    // Off by default: it sends the words to other hubs.
    assert_eq!(tessera_mcp::category("search_everywhere"), "peers");
    let (failed, _) = many_call(
        &store,
        &hub,
        "search_everywhere",
        json!({ "query": "truck" }),
    );
    assert!(failed);
    assert!(hub.asked.lock().unwrap().is_empty());

    store
        .set_grant("claude", "search_everywhere", true)
        .unwrap();
    let (failed, out) = many_call(
        &store,
        &hub,
        "search_everywhere",
        json!({ "query": " red truck ", "limit": 5 }),
    );
    assert!(!failed, "{out}");
    // This library: what search_photos gives, the vault shut.
    let local: Vec<i64> = out["library"]["photos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_i64().unwrap())
        .collect();
    assert_eq!(local, vec![mine.0], "{out}");
    // Each share apart, saying whose.
    assert_eq!(out["shares"][0]["peer_name"], "Laura");
    assert_eq!(out["shares"][0]["name"], "Job 42");
    assert_eq!(out["shares"][0]["photos"][0]["photo"], "ab12");
    // Times only cannot be searched by words: not asked, and said why.
    assert_eq!(out["skipped"][0]["share"], 9);
    assert_eq!(out["closed_to_agents"][0]["peer_name"], "Sam");
    assert!(out["unreachable"][0].as_str().unwrap().contains("Truck 7"));
    assert_eq!(
        *hub.asked.lock().unwrap(),
        vec![(1, 7, json!({ "text": "red truck", "limit": 5 }))]
    );

    // Kept out of local search, kept out here too; the peers are still asked.
    store.set_grant("claude", "search_photos", false).unwrap();
    let (failed, out) = many_call(
        &store,
        &hub,
        "search_everywhere",
        json!({ "query": "truck" }),
    );
    assert!(!failed);
    assert!(out["library"].get("photos").is_none(), "{out}");
    assert!(out["library"]["not_granted"].is_string());
    assert_eq!(out["shares"][0]["total"], 1);

    // No words, no asking.
    let (failed, _) = many_call(&store, &hub, "search_everywhere", json!({ "query": "  " }));
    assert!(failed);
}

#[test]
fn a_peer_summary_and_the_hub_directory_are_granted_like_the_other_peer_tools() {
    use tessera_core::{FaceStore, NewFace, ShareStore};
    let store = SqliteStore::open_in_memory().unwrap();
    let hub = FakeHub::default();

    for tool in ["get_peer_summary", "list_hubs"] {
        assert_eq!(tessera_mcp::category(tool), "peers");
        let (failed, _) = peer_call(&store, Some(&hub), tool, json!({ "peer": 1, "share": 7 }));
        assert!(failed, "{tool} is off by default");
        store.set_grant("claude", tool, true).unwrap();
    }

    let (failed, text) = peer_call(
        &store,
        Some(&hub),
        "get_peer_summary",
        json!({ "peer": 1, "share": 7 }),
    );
    assert!(!failed, "{text}");
    let sum: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (sum["peer"].as_i64(), sum["photos"].as_i64()),
        (Some(1), Some(3))
    );
    let (failed, text) = peer_call(
        &store,
        Some(&hub),
        "get_peer_summary",
        json!({ "peer": 1, "share": 8 }),
    );
    assert!(failed && text.contains("no such share"), "{text}");

    // Whose a hub is: not told without the face tools and the agreement.
    let photo = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([9; 32]),
            "/lib/9.jpg",
            "image/jpeg",
        ))
        .unwrap();
    store
        .put_faces(
            photo,
            1,
            &[NewFace {
                bbox: "[0,0,10,10]".into(),
                embedding: vec![1.0; 4],
            }],
        )
        .unwrap();
    let face = store.faces_for(photo).unwrap()[0].id;
    store.assign_cluster(face, 10).unwrap();
    store.name_person(10, "Laura").unwrap();
    let key = store.named_people().unwrap()[0].key.clone();
    let peer = store
        .pin_peer(&"01".repeat(32), "Laura's laptop", None)
        .unwrap();
    assert_eq!(peer.0, 1);
    store.anchor_peer(peer, Some(&key)).unwrap();

    let directory = |store: &SqliteStore| {
        let (failed, text) = peer_call(store, Some(&hub), "list_hubs", json!({}));
        assert!(!failed, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let out = directory(&store);
    assert_eq!(out["hubs"][0]["name"], "Laura's laptop");
    assert!(out["hubs"][0].get("person").is_none(), "{out}");

    store.set_grant("claude", "get_person", true).unwrap();
    assert!(
        directory(&store)["hubs"][0].get("person").is_none(),
        "no agreement yet"
    );
    store
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();
    assert_eq!(directory(&store)["hubs"][0]["person"], "Laura");
}
