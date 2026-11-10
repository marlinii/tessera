//! Sharing through the owner's HTTP API: two daemons, each with its own hub
//! on this machine, doing the Phase 4 milestone the way the interface will.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;

use tessera_core::{AlbumStore, NewAlbum, PhotoId};
use tessera_index::{Indexer, Outcome};
use tessera_server::{
    app, AppState, MockCaptioner, MockEmbedder, MockObjectDetector, MockOcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

struct Daemon {
    router: Router,
    state: AppState,
    dir: tempfile::TempDir,
}

async fn daemon(name: &str) -> Daemon {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let state = AppState::new(
        store,
        ThumbnailCache::new(dir.path().join("thumbs"), 128),
        Arc::new(MockEmbedder::new()),
        Arc::new(MockCaptioner::new()),
        Arc::new(MockOcrReader::new()),
        Arc::new(MockObjectDetector::new()),
    );
    state
        .start_hub(dir.path(), name.into(), tessera_share::Network::Loopback)
        .await
        .unwrap();
    Daemon {
        router: app(state.clone()),
        state,
        dir,
    }
}

fn photo(d: &Daemon, shade: u8, name: &str) -> PhotoId {
    let path = d.dir.path().join(name);
    image::RgbImage::from_fn(32, 24, |x, y| image::Rgb([shade, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    match Indexer::new(d.state.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    {
        Outcome::Imported(id) => id,
        other => panic!("{name}: {other:?}"),
    }
}

async fn call(d: &Daemon, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(uri);
    let request = match body {
        Some(b) => request
            .header("content-type", "application/json")
            .body(Body::from(b.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    let resp = d.router.clone().oneshot(request).await.unwrap();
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
async fn two_daemons_share_contribute_and_revoke_through_the_api() {
    let owner = daemon("Office").await;
    let crew = daemon("Truck 7").await;

    let pole = photo(&owner, 10, "pole.png");
    let album = owner
        .state
        .store
        .create_album(&NewAlbum::manual("Job 42"))
        .unwrap();
    owner
        .state
        .store
        .add_photo_to_album(album, pole, None)
        .unwrap();

    // Invite on one, pair on the other.
    let (status, invite) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, paired) = call(
        &crew,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": invite["invite"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{paired}");
    let office = paired["peer"]["id"].as_i64().unwrap();
    assert_eq!(paired["peer"]["name"], "Office");

    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["hub"]["name"], "Office");
    let truck = overview["peers"][0]["id"].as_i64().unwrap();
    assert_eq!(overview["peers"][0]["name"], "Truck 7");

    // Share the album with contribute rights.
    let (status, created) = call(
        &owner,
        "POST",
        "/api/share/shares",
        Some(json!({
            "album": album.0, "peer": truck,
            "role": "contribute", "content": "full", "memory": "facts",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let share = created["share"].as_i64().unwrap();

    // Before granting, the owner is told what a scope would share, and
    // what it would be called; a grant that cannot work is refused in words.
    let place_scope = json!({ "include": [{ "place": "nowhere at all" }] });
    let (status, preview) = call(
        &owner,
        "POST",
        "/api/share/preview",
        Some(json!({ "scope": { "include": [{ "album": album.0 }] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["photos"], 1);
    assert_eq!(preview["name"], "Job 42");
    let (status, refused) = call(
        &owner,
        "POST",
        "/api/share/shares",
        Some(json!({
            "scope": place_scope, "peer": truck,
            "role": "contribute", "content": "full", "memory": "facts",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused["error"].as_str().unwrap().contains("land in"));
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["shares"][0]["name"], "Job 42");
    assert_eq!(overview["shares"][0]["photos"], 1);

    // The crew browses it, through its own daemon.
    let (_, remote) = call(
        &crew,
        "GET",
        &format!("/api/share/peers/{office}/remote"),
        None,
    )
    .await;
    assert_eq!(remote["shares"][0]["name"], "Job 42");
    let (_, listed) = call(
        &crew,
        "GET",
        &format!("/api/share/peers/{office}/remote/{share}"),
        None,
    )
    .await;
    let hash = listed["photos"][0]["photo"].as_str().unwrap().to_string();
    let resp = crew
        .router
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/share/peers/{office}/remote/{share}/photos/{hash}?size=thumb"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(image::load_from_memory(&bytes).is_ok());

    // …and adds one of its own photos.
    let mine = photo(&crew, 90, "IMG_0001.png");
    let (status, sent) = call(
        &crew,
        "POST",
        &format!("/api/share/peers/{office}/remote/{share}/contribute"),
        Some(json!({ "photo": mine.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(owner.state.store.album_photos(album).unwrap().len(), 2);

    // Revoked: the crew's daemon gets the owner's refusal, as a 403.
    let (status, _) = call(
        &owner,
        "DELETE",
        &format!("/api/share/shares/{share}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, refused) = call(
        &crew,
        "GET",
        &format!("/api/share/peers/{office}/remote/{share}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(refused["error"], "no such share");
    let (status, _) = call(
        &owner,
        "DELETE",
        &format!("/api/share/shares/{share}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "already revoked");

    // The owner reads what the crew did.
    let (_, audit) = call(
        &owner,
        "GET",
        &format!("/api/share/peers/{truck}/audit"),
        None,
    )
    .await;
    let requests: Vec<&str> = audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["request"].as_str().unwrap())
        .collect();
    assert!(requests.contains(&"contribute") && requests.contains(&"fetch"));

    // A damaged invite is a 400, not a crash.
    let (status, _) = call(
        &crew,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": "TESSERA1NOPE" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn without_a_hub_sharing_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::new(
        Arc::new(SqliteStore::open_in_memory().unwrap()),
        ThumbnailCache::new(dir.path().join("thumbs"), 128),
        Arc::new(MockEmbedder::new()),
        Arc::new(MockCaptioner::new()),
        Arc::new(MockOcrReader::new()),
        Arc::new(MockObjectDetector::new()),
    );
    let d = Daemon {
        router: app(state.clone()),
        state,
        dir,
    };
    let (status, body) = call(&d, "POST", "/api/share/invites", Some(json!({}))).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "sharing is not running on this library");
    // Local questions still answer.
    let (status, overview) = call(&d, "GET", "/api/share", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overview["hub"], Value::Null);
}

#[tokio::test]
async fn an_offline_owner_is_read_from_its_relay_through_the_api() {
    let relay_dir = tempfile::tempdir().unwrap();
    let relay = tessera_share::Relay::start(
        relay_dir.path(),
        iroh::SecretKey::generate(),
        tessera_share::RelayConfig {
            network: tessera_share::Network::Loopback,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let owner = daemon("Marlin's hub").await;
    let crew = daemon("Crew truck").await;

    // The owner names a relay; nonsense is refused.
    let (status, _) = call(
        &owner,
        "PUT",
        "/api/share/relay",
        Some(json!({ "addr": "not a relay" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let addr = serde_json::to_string(&relay.addr()).unwrap();
    let (status, _) = call(
        &owner,
        "PUT",
        "/api/share/relay",
        Some(json!({ "addr": addr })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["relay"]["addr"], json!(addr));

    let p = photo(&owner, 10, "pole.png");
    let album = owner
        .state
        .store
        .create_album(&NewAlbum::manual("Job 42"))
        .unwrap();
    owner
        .state
        .store
        .add_photo_to_album(album, p, None)
        .unwrap();
    let (_, invite) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    let (_, paired) = call(
        &crew,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": invite["invite"] })),
    )
    .await;
    let owner_on_crew = paired["peer"]["id"].as_i64().unwrap();
    assert_eq!(
        paired["peer"]["relay_hint"],
        json!(addr),
        "learnt at pairing"
    );
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    let crew_on_owner = overview["peers"][0]["id"].as_i64().unwrap();
    let (_, share) = call(
        &owner,
        "POST",
        "/api/share/shares",
        Some(
            json!({ "album": album.0, "peer": crew_on_owner, "role": "contribute",
                     "content": "thumbnails", "memory": "facts" }),
        ),
    )
    .await;
    let share = share["share"].as_i64().unwrap();

    // Publish, and collect.
    let (status, turn) = call(&owner, "POST", "/api/share/relay/sync", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(turn["publish"]["report"]["uploaded"], 1, "{turn}");
    let (_, turn) = call(&crew, "POST", "/api/share/relay/sync", None).await;
    assert_eq!(turn["collected"][0]["report"]["previews"], 1, "{turn}");

    // The owner goes offline; the crew reads what it left.
    owner.state.hub.get().unwrap().shutdown().await;
    let base = format!("/api/share/peers/{owner_on_crew}/remote");
    let (status, shares) = call(&crew, "GET", &base, None).await;
    assert_eq!(status, StatusCode::OK, "{shares}");
    assert_eq!(shares["offline"], true);
    assert!(shares["synced_at"].is_i64());
    assert_eq!(shares["shares"][0]["name"], "Job 42");
    let (_, listed) = call(&crew, "GET", &format!("{base}/{share}"), None).await;
    assert_eq!(listed["offline"], true);
    let hash = listed["photos"][0]["photo"].as_str().unwrap().to_string();
    let thumb = crew
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("{base}/{share}/photos/{hash}?size=thumb"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(thumb.status(), StatusCode::OK);
    // A previews share still says so from the relay.
    let (status, body) = call(
        &crew,
        "GET",
        &format!("{base}/{share}/photos/{hash}?size=full"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "this share carries previews only");

    // A contribution is left in the inbox, and says so.
    let mine = photo(&crew, 50, "IMG_0001.png");
    let (status, sent) = call(
        &crew,
        "POST",
        &format!("{base}/{share}/contribute"),
        Some(json!({ "photo": mine.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["queued"], true);

    // Unpairing forgets what was collected.
    let mirrored = crew
        .dir
        .path()
        .join("mirror")
        .join(overview["hub"]["id"].as_str().unwrap());
    assert!(mirrored.exists());
    let (status, _) = call(
        &crew,
        "DELETE",
        &format!("/api/share/peers/{owner_on_crew}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!mirrored.exists());
    relay.shutdown().await;
}

/// One MCP tool call, as an HTTP harness makes it: initialize, then call.
async fn agent_call(d: &Daemon, agent: &str, tool: &str, args: Value) -> (bool, Value) {
    let send = |message: Value, session: Option<String>| {
        let mut req = Request::post("/mcp")
            .header("content-type", "application/json")
            .header("x-tessera-agent", agent);
        if let Some(s) = session {
            req = req.header("mcp-session-id", s);
        }
        d.router
            .clone()
            .oneshot(req.body(Body::from(message.to_string())).unwrap())
    };
    let hello = send(
        json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {} }),
        None,
    )
    .await
    .unwrap();
    let session = hello.headers()["mcp-session-id"]
        .to_str()
        .unwrap()
        .to_string();
    let resp = send(
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": tool, "arguments": args } }),
        Some(session),
    )
    .await
    .unwrap();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let result = &body["result"];
    let text = result["content"][0]["text"].as_str().unwrap();
    (
        result["isError"].as_bool().unwrap_or(false),
        serde_json::from_str(text).unwrap_or(Value::String(text.into())),
    )
}

#[tokio::test]
async fn a_peers_agent_searches_a_share_through_its_own_hub_when_the_owner_allows() {
    let owner = daemon("Office").await;
    let crew = daemon("Truck 7").await;
    let pole = photo(&owner, 10, "pole.png");
    let album = owner
        .state
        .store
        .create_album(&NewAlbum::manual("Job 42"))
        .unwrap();
    owner
        .state
        .store
        .add_photo_to_album(album, pole, None)
        .unwrap();
    let (_, invite) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    call(
        &crew,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": invite["invite"] })),
    )
    .await;
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    let truck = overview["peers"][0]["id"].as_i64().unwrap();
    let (_, created) = call(
        &owner,
        "POST",
        "/api/share/shares",
        Some(json!({
            "album": album.0, "peer": truck,
            "role": "view", "content": "thumbnails", "memory": "facts",
        })),
    )
    .await;
    let share = created["share"].as_i64().unwrap();
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["shares"][0]["agents"], false, "closed unless said");

    // The crew's owner lets their own agent use the peer tools.
    let (failed, _) = agent_call(&crew, "claude", "list_peer_shares", json!({})).await;
    assert!(failed, "off on this side too, until granted");
    for tool in [
        "list_peer_shares",
        "search_peer_share",
        "view_peer_photo",
        "get_peer_summary",
        "search_everywhere",
    ] {
        let (status, _) = call(
            &crew,
            "POST",
            "/api/mcp/grants",
            Some(json!({ "agent": "claude", "tool": tool, "allowed": true })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    // Shared with the crew's people, not their agents.
    let (failed, listed) = agent_call(&crew, "claude", "list_peer_shares", json!({})).await;
    assert!(!failed, "{listed}");
    assert_eq!(listed["shares"], json!([]));
    assert_eq!(listed["closed_to_agents"][0]["peer_name"], "Office");
    let office = listed["closed_to_agents"][0]["peer"].as_i64().unwrap();
    let (failed, said) = agent_call(
        &crew,
        "claude",
        "search_peer_share",
        json!({ "peer": office, "share": share }),
    )
    .await;
    assert!(failed);
    assert_eq!(
        said,
        "Office said: the owner has not let agents search this share"
    );

    // The owner opens it.
    let (status, _) = call(
        &owner,
        "PUT",
        &format!("/api/share/shares/{share}/agents"),
        Some(json!({ "allowed": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = agent_call(&crew, "claude", "list_peer_shares", json!({})).await;
    assert_eq!(listed["shares"][0]["name"], "Job 42");
    assert_eq!(listed["shares"][0]["photos"], 1);
    let (failed, found) = agent_call(
        &crew,
        "claude",
        "search_peer_share",
        json!({ "peer": office, "share": share, "limit": 5 }),
    )
    .await;
    assert!(!failed, "{found}");
    assert_eq!(found["total"], 1);
    assert_eq!(found["peer_name"], "Office");

    // A thumbnails share with agents let in: the agent may look, and gets
    // the preview.
    let hash = found["photos"][0]["photo"].as_str().unwrap().to_string();
    let (failed, looked) = agent_call(
        &crew,
        "claude",
        "view_peer_photo",
        json!({ "peer": office, "share": share, "photo": hash }),
    )
    .await;
    assert!(!failed, "{looked}");
    assert!(looked["bytes"].as_u64().unwrap() > 0, "{looked}");

    // The share in sum, from the hub that owns it.
    let (failed, sum) = agent_call(
        &crew,
        "claude",
        "get_peer_summary",
        json!({ "peer": office, "share": share }),
    )
    .await;
    assert!(!failed, "{sum}");
    assert_eq!(sum["photos"], 1, "{sum}");
    assert_eq!(sum["peer_name"], "Office");

    // One search across the crew's library and the Office's share.
    let (failed, everywhere) = agent_call(
        &crew,
        "claude",
        "search_everywhere",
        json!({ "query": "anything" }),
    )
    .await;
    assert!(!failed, "{everywhere}");
    assert!(everywhere["library"]["photos"].is_array(), "{everywhere}");
    assert!(everywhere["unreachable"].as_array().unwrap().is_empty());

    // The directory: read here, nothing asked of the Office.
    let (status, _) = call(
        &owner,
        "POST",
        "/api/mcp/grants",
        Some(json!({ "agent": "claude", "tool": "list_hubs", "allowed": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (failed, hubs) = agent_call(&owner, "claude", "list_hubs", json!({})).await;
    assert!(!failed, "{hubs}");
    assert_eq!(hubs["hubs"][0]["name"], "Truck 7");
    assert_eq!(hubs["hubs"][0]["shared"][0]["name"], "Job 42");
    assert_eq!(hubs["hubs"][0]["shared"][0]["agents"], true);
    assert!(hubs["hubs"][0].get("person").is_none());

    // And the owner reads it in the crew's audit trail.
    let (_, audit) = call(
        &owner,
        "GET",
        &format!("/api/share/peers/{truck}/audit"),
        None,
    )
    .await;
    let asks: Vec<&Value> = audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["request"] == "ask")
        .collect();
    // Two searches of the share, and the one search_everywhere made.
    assert_eq!(asks.len(), 3, "{audit}");
    assert!(asks
        .iter()
        .any(|e| e["detail"] == "\"anything\": 0 of 0 photos"));
    assert!(asks
        .iter()
        .any(|e| e["detail"] == "anything: 1 of 1 photos"));
    assert!(audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["request"] == "summary" && e["allowed"] == true));
    assert!(
        audit["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["request"] == "look" && e["allowed"] == true),
        "{audit}"
    );

    let (status, _) = call(
        &owner,
        "PUT",
        "/api/share/shares/999/agents",
        Some(json!({ "allowed": true })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_space_is_made_joined_added_to_and_taken_from_through_the_api() {
    let owner = daemon("Mom").await;
    let sister = daemon("Sister").await;
    let (_, invite) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    call(
        &sister,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": invite["invite"] })),
    )
    .await;
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    let peer = overview["peers"][0]["id"].as_i64().unwrap();

    // A new space, with a new album to hold it.
    let (status, made) = call(
        &owner,
        "POST",
        "/api/share/spaces",
        Some(json!({ "name": "Beach week", "content": "full", "memory": "facts" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let space = made["space"].as_i64().unwrap();
    let album = made["album"].as_i64().unwrap();
    let towel = photo(&owner, 10, "towel.png");
    call(
        &owner,
        "POST",
        &format!("/api/albums/{album}/photos"),
        Some(json!({ "photo_id": towel.0 })),
    )
    .await;

    let (status, joined) = call(
        &owner,
        "POST",
        &format!("/api/share/spaces/{space}/members"),
        Some(json!({ "peer": peer, "role": "view" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    let member = joined["share"].as_i64().unwrap();
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["spaces"][0]["name"], "Beach week");
    assert_eq!(overview["spaces"][0]["photos"], 1);
    assert_eq!(
        overview["spaces"][0]["members"],
        json!([{ "share": member, "peer": peer, "role": "view" }])
    );
    assert_eq!(overview["shares"][0]["space"], space);
    // The circles join the space's members' hubs.
    let (_, circles) = call(&owner, "GET", "/api/circles", None).await;
    assert_eq!(
        circles["spaces"],
        json!([{ "id": space, "name": "Beach week", "members": [peer] }])
    );
    assert_eq!(circles["hubs"][0]["shares"], 1);
    assert_eq!(
        overview["spaces"][0]["added_by"],
        json!({}),
        "all the owner's"
    );

    // The sister sees it; looking is all a share allows.
    let (_, theirs) = call(&sister, "GET", "/api/share", None).await;
    let mom = theirs["peers"][0]["id"].as_i64().unwrap();
    let (_, remote) = call(
        &sister,
        "GET",
        &format!("/api/share/peers/{mom}/remote"),
        None,
    )
    .await;
    assert_eq!(remote["shares"][0]["space"], true);
    assert_eq!(remote["shares"][0]["role"], "view");
    let (_, listed) = call(
        &sister,
        "GET",
        &format!("/api/share/peers/{mom}/remote/{member}"),
        None,
    )
    .await;
    let towel_hash = listed["photos"][0]["photo"].as_str().unwrap().to_string();
    let take_out = || async {
        call(
            &sister,
            "POST",
            &format!("/api/share/peers/{mom}/remote/{member}/remove"),
            Some(json!({ "photo": towel_hash })),
        )
        .await
    };
    let (status, said) = take_out().await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(said["error"], "this share does not let you take photos out");

    // Made a collaborator who may take photos out, she does.
    let (status, _) = call(
        &owner,
        "PUT",
        &format!("/api/share/shares/{member}/role"),
        Some(json!({ "role": "curate" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, said) = take_out().await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(said["queued"], false, "the owner was there to say yes");
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["spaces"][0]["photos"], 0);

    // The owner's own way out of an album, which is the space.
    call(
        &owner,
        "POST",
        &format!("/api/albums/{album}/photos"),
        Some(json!({ "photo_id": towel.0 })),
    )
    .await;
    let (status, _) = call(
        &owner,
        "DELETE",
        &format!("/api/albums/{album}/photos/{}", towel.0),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &owner,
        "DELETE",
        &format!("/api/albums/{album}/photos/{}", towel.0),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Closed, it is gone for her; the album is still the owner's.
    let (status, _) = call(
        &owner,
        "DELETE",
        &format!("/api/share/spaces/{space}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["spaces"], json!([]));
    let (_, remote) = call(
        &sister,
        "GET",
        &format!("/api/share/peers/{mom}/remote"),
        None,
    )
    .await;
    assert_eq!(remote["shares"], json!([]));
    let (status, _) = call(&owner, "GET", &format!("/api/albums/{album}"), None).await;
    assert_eq!(status, StatusCode::OK);
}

/// A raw answer: status, content type, disposition, body.
async fn fetch_raw(d: &Daemon, uri: &str) -> (StatusCode, String, String, String) {
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let resp = d.router.clone().oneshot(request).await.unwrap();
    let status = resp.status();
    let head = |k: &str| {
        resp.headers()
            .get(k)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default()
    };
    let (kind, disposition) = (head("content-type"), head("content-disposition"));
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        kind,
        disposition,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

#[tokio::test]
async fn a_space_is_told_as_one_story_by_its_owner_and_by_its_members() {
    use tessera_core::{PhotoStore, Timestamp};
    const PARTY: i64 = 1_783_173_600_000; // Sat, Jul 4 2026, 2:00 PM

    let owner = daemon("Mom").await;
    let sister = daemon("Sister").await;
    let (_, invite) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    call(
        &sister,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": invite["invite"] })),
    )
    .await;
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    let peer = overview["peers"][0]["id"].as_i64().unwrap();
    let (_, made) = call(
        &owner,
        "POST",
        "/api/share/spaces",
        Some(json!({ "name": "Fourth", "content": "thumbnails", "memory": "facts" })),
    )
    .await;
    let (space, album) = (
        made["space"].as_i64().unwrap(),
        made["album"].as_i64().unwrap(),
    );
    let cake = photo(&owner, 10, "cake.png");
    owner
        .state
        .store
        .set_taken_at(cake, Some(Timestamp(PARTY)))
        .unwrap();
    call(
        &owner,
        "POST",
        &format!("/api/albums/{album}/photos"),
        Some(json!({ "photo_id": cake.0 })),
    )
    .await;
    let (_, joined) = call(
        &owner,
        "POST",
        &format!("/api/share/spaces/{space}/members"),
        Some(json!({ "peer": peer, "role": "contribute" })),
    )
    .await;
    let member = joined["share"].as_i64().unwrap();

    // The sister adds one of hers; it has no time, so it is told last.
    let (_, theirs) = call(&sister, "GET", "/api/share", None).await;
    let mom = theirs["peers"][0]["id"].as_i64().unwrap();
    let swing = photo(&sister, 20, "swing.png");
    let (status, sent) = call(
        &sister,
        "POST",
        &format!("/api/share/peers/{mom}/remote/{member}/contribute"),
        Some(json!({ "photo": swing.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");

    // The owner's story: both photos, both people, by their names.
    let (status, told) = call(
        &owner,
        "GET",
        &format!("/api/share/spaces/{space}/story?kind=event"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{told}");
    let story = &told["story"];
    assert_eq!(story["title"], "Fourth");
    assert_eq!(story["summary"], "2 photos from 2 people, 2:00 PM.");
    let headings: Vec<&str> = story["chapters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["heading"].as_str().unwrap())
        .collect();
    assert_eq!(headings, ["2:00 PM", "Undated"]);
    assert_eq!(story["chapters"][0]["moments"][0]["photos"][0]["by"], "Mom");
    assert_eq!(
        story["chapters"][0]["moments"][0]["photos"][0]["id"],
        cake.0
    );
    assert_eq!(
        story["chapters"][1]["moments"][0]["photos"][0]["by"],
        "Sister"
    );

    // The sister's: the same story, told from what her share shows her —
    // her own photos under her own name, the owner's under the owner's.
    let (status, told) = call(
        &sister,
        "GET",
        &format!("/api/share/peers/{mom}/remote/{member}/story?kind=progress"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{told}");
    assert_eq!(
        told["story"]["chapters"][0]["heading"],
        "Day 1 · Sat, Jul 4, 2026"
    );
    let people: Vec<&str> = told["story"]["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(people, ["Mom", "Sister"]);

    // Either can take it away as one page, pictures inside.
    for (side, uri) in [
        (&owner, format!("/api/share/spaces/{space}/story.html")),
        (
            &sister,
            format!("/api/share/peers/{mom}/remote/{member}/story.html?kind=year"),
        ),
    ] {
        let (status, kind, disposition, html) = fetch_raw(side, &uri).await;
        assert_eq!(status, StatusCode::OK, "{html}");
        assert!(kind.starts_with("text/html"));
        assert_eq!(disposition, "attachment; filename=\"Fourth story.html\"");
        assert_eq!(html.matches("data:image/jpeg;base64,").count(), 2);
    }

    // A plain share is not a space, and has no story.
    let (status, _) = call(&owner, "GET", "/api/share/spaces/999/story", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_space_of_someone_through_the_api() {
    use tessera_core::{FaceStore, NewFace, PhotoStore};
    let owner = daemon("Office").await;
    let cousin = daemon("Cousin").await;
    let (_, invite) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    call(
        &cousin,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": invite["invite"] })),
    )
    .await;
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    let peer = overview["peers"][0]["id"].as_i64().unwrap();

    // Grandpa (cluster 1) in two photos, one confirmed.
    let store = owner.state.store.as_ref();
    let (sure, maybe) = (
        photo(&owner, 10, "sure.png"),
        photo(&owner, 11, "maybe.png"),
    );
    for p in [sure, maybe] {
        store
            .put_faces(
                p,
                1,
                &[NewFace {
                    bbox: "[2,2,10,10]".into(),
                    embedding: vec![1.0, 0.0],
                }],
            )
            .unwrap();
        let f = store.faces_for(p).unwrap()[0].id;
        store.assign_cluster(f, 1).unwrap();
    }
    call(
        &owner,
        "POST",
        "/api/people/1/name",
        Some(json!({ "name": "Grandpa" })),
    )
    .await;
    let sure_face = store.faces_for(sure).unwrap()[0].id.0;
    call(
        &owner,
        "POST",
        "/api/people/1/confirm",
        Some(json!({ "faces": [sure_face] })),
    )
    .await;
    let (_, people) = call(&owner, "GET", "/api/share/people", None).await;
    let key = people["people"][0]["key"].as_str().unwrap().to_string();

    // A space of him, in a new album named for him — it tells its members
    // who is in what, so only once the owner has agreed to share people.
    let make = || {
        call(
            &owner,
            "POST",
            "/api/share/spaces",
            Some(
                json!({ "name": "Grandpa", "person": key, "content": "thumbnails", "memory": "none" }),
            ),
        )
    };
    let (status, refused) = make().await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused.to_string().contains("agreement"), "{refused}");
    assert!(
        !store
            .list_albums()
            .unwrap()
            .iter()
            .any(|a| a.name == "Grandpa"),
        "a refused space leaves no album behind"
    );
    store
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();
    let (status, made) = make().await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let space = made["space"].as_i64().unwrap();
    let (status, joined) = call(
        &owner,
        "POST",
        &format!("/api/share/spaces/{space}/members"),
        Some(json!({ "peer": peer, "role": "view" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{joined}");

    // The owner's card: whom it is of, the photo he is confirmed in, and
    // the one waiting for the owner.
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    let card = &overview["spaces"][0];
    assert_eq!(card["person"], json!(key));
    assert_eq!(card["photos"], 1);
    assert_eq!(card["people"]["waiting"], 1);
    let (_, photos) = call(
        &owner,
        "GET",
        &format!("/api/share/spaces/{space}/photos"),
        None,
    )
    .await;
    assert_eq!(photos["photo_ids"], json!([sure.0]));

    // The owner takes it out: out of the space, though it was in no album.
    let (status, _) = call(
        &owner,
        "DELETE",
        &format!("/api/share/spaces/{space}/photos/{}", sure.0),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, photos) = call(
        &owner,
        "GET",
        &format!("/api/share/spaces/{space}/photos"),
        None,
    )
    .await;
    assert_eq!(photos["photo_ids"], json!([]));
    assert!(
        store.get_photo(sure).unwrap().is_some(),
        "still in the library"
    );

    // A plain share cannot borrow what a space took out.
    let (status, refused) = call(
        &owner,
        "POST",
        "/api/share/shares",
        Some(json!({
            "peer": peer,
            "scope": { "include": [{ "person": key }], "exclude": [{ "taken_out_of": space }] },
            "role": "view", "content": "thumbnails", "memory": "none"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
}

/// A QR code's modules as a picture, the way a camera would see a screen.
fn qr_png(text: &str) -> Vec<u8> {
    let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
    let width = code.width();
    let colors = code.to_colors();
    let (scale, quiet) = (8u32, 4u32);
    let side = (width as u32 + 2 * quiet) * scale;
    let img = image::GrayImage::from_fn(side, side, |x, y| {
        let (mx, my) = (x / scale, y / scale);
        if mx < quiet || my < quiet || mx >= quiet + width as u32 || my >= quiet + width as u32 {
            return image::Luma([255]);
        }
        let i = ((my - quiet) as usize) * width + (mx - quiet) as usize;
        match colors[i] {
            qrcode::Color::Dark => image::Luma([0]),
            qrcode::Color::Light => image::Luma([255]),
        }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[tokio::test]
async fn an_invite_goes_by_qr_code_or_by_four_words_through_the_api() {
    let dht = n0_mainline::Testnet::new(8).await.unwrap();
    let owner = daemon("Office").await;
    let aunt = daemon("Laura").await;
    let cousin = daemon("Sam").await;
    for d in [&owner, &aunt, &cousin] {
        d.state.hub.get().unwrap().use_dht(dht.bootstrap.clone());
    }

    // --- A QR code: drawn by the hub, read back from a picture of it.
    let (status, made) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let invite = made["invite"].as_str().unwrap().to_string();
    let resp = owner
        .router
        .clone()
        .oneshot(
            Request::post("/api/share/qr")
                .header("content-type", "application/json")
                .body(Body::from(json!({ "text": invite }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "image/svg+xml");
    let svg = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&svg).contains("<svg"));
    let resp = aunt
        .router
        .clone()
        .oneshot(
            Request::post("/api/share/qr/read")
                .body(Body::from(qr_png(&invite)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let read: Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read["text"], invite.as_str(), "read off the picture");
    let (status, paired) = call(
        &aunt,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": read["text"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{paired}");
    assert_eq!(paired["peer"]["name"], "Office");

    // A picture with no code in it says so.
    let blank = {
        let mut out = std::io::Cursor::new(Vec::new());
        image::GrayImage::from_pixel(64, 64, image::Luma([255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    };
    let resp = aunt
        .router
        .clone()
        .oneshot(
            Request::post("/api/share/qr/read")
                .body(Body::from(blank))
                .unwrap(),
        )
        .await
        .unwrap();
    let read: Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(read["text"].is_null());

    // --- Four words: the same invite, read aloud.
    let (_, made) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    let invite = made["invite"].as_str().unwrap();
    let (status, offered) = call(
        &owner,
        "POST",
        "/api/share/invites/code",
        Some(json!({ "invite": invite })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{offered}");
    let words = offered["code"].as_str().unwrap().replace('-', " ");
    let (status, paired) = call(
        &cousin,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": words })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{paired}");
    assert_eq!(paired["peer"]["name"], "Office");
    // Whichever way it went, it went once: the long form is spent too.
    let stranger = daemon("Stranger").await;
    let (status, _) = call(
        &stranger,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": invite })),
    )
    .await;
    assert_ne!(status, StatusCode::OK);

    // Someone else's invite cannot be dressed as this hub's words.
    let (_, theirs) = call(&aunt, "POST", "/api/share/invites", Some(json!({}))).await;
    let (status, _) = call(
        &owner,
        "POST",
        "/api/share/invites/code",
        Some(json!({ "invite": theirs["invite"] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_pairing_is_anchored_to_a_person_only_while_faces_are_on() {
    use tessera_core::FaceStore;
    let owner = daemon("Office").await;
    let laura = daemon("Laura").await;
    let store = owner.state.store.clone();
    // No agreement to share people: whose a hub is never leaves this
    // computer, so faces being on is enough.
    // Laura, named in the owner's photos.
    let p = photo(&owner, 90, "laura.png");
    store
        .put_faces(
            p,
            1,
            &[tessera_core::NewFace {
                bbox: "[0,0,8,8]".into(),
                embedding: vec![0.5; 4],
            }],
        )
        .unwrap();
    let face = store.faces_for(p).unwrap()[0].id;
    store.assign_cluster(face, 7).unwrap();
    store.name_person(7, "Laura").unwrap();

    let (_, made) = call(&owner, "POST", "/api/share/invites", Some(json!({}))).await;
    let (status, _) = call(
        &laura,
        "POST",
        "/api/share/pair",
        Some(json!({ "invite": made["invite"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Her hub's name says who she is: asked, not assumed.
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    let hub = &overview["peers"][0];
    assert_eq!(hub["anchored"], false);
    assert_eq!(hub["suggested_person"]["name"], "Laura");
    let key = hub["suggested_person"]["key"].as_str().unwrap().to_string();
    let id = hub["id"].as_i64().unwrap();

    // Nobody named that: refused.
    let (status, _) = call(
        &owner,
        "PUT",
        &format!("/api/share/peers/{id}/person"),
        Some(json!({ "person": "nobody" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        &owner,
        "PUT",
        &format!("/api/share/peers/{id}/person"),
        Some(json!({ "person": key })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert_eq!(overview["peers"][0]["person"]["name"], "Laura");
    assert!(overview["peers"][0]["suggested_person"].is_null());
    let (_, person) = call(&owner, "GET", "/api/people/7", None).await;
    assert_eq!(person["hubs"][0]["name"], "Laura");
    // In the circles, her hub hangs on her circle.
    let (_, circles) = call(&owner, "GET", "/api/circles", None).await;
    assert_eq!(circles["hubs"][0]["name"], "Laura");
    assert_eq!(circles["hubs"][0]["person"], 7, "{circles}");
    assert_eq!(circles["spaces"], json!([]));

    // Nothing of it reaches her hub: what it is told of the owner's side is
    // only what was always said.
    let (_, hers) = call(&laura, "GET", "/api/share", None).await;
    assert!(!hers.to_string().contains(&key));

    // Faces turned off: gone with the rest, not shown, not settable.
    store.forget_faces().unwrap();
    assert!(store.peer_anchors().unwrap().is_empty());
    let (_, overview) = call(&owner, "GET", "/api/share", None).await;
    assert!(overview["peers"][0].get("anchored").is_none(), "{overview}");
    assert!(overview["peers"][0].get("person").is_none());
    let (_, person) = call(&owner, "GET", "/api/people/7", None).await;
    assert!(!person.to_string().contains("Laura"), "{person}");
    // Still paired, still in the circles' hubs — but no longer anyone's.
    let (_, circles) = call(&owner, "GET", "/api/circles", None).await;
    assert_eq!(circles["hubs"][0]["name"], "Laura");
    assert!(circles["hubs"][0].get("person").is_none(), "{circles}");
    let (status, _) = call(
        &owner,
        "DELETE",
        &format!("/api/share/peers/{id}/person"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
