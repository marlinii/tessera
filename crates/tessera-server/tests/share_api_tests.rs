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
