//! The owner's phones through the daemon (spec §5.3): the Phones screen
//! makes an invite, a phone scans it and sends a photo over the hub's own
//! endpoint, and the photo is in the library like any other.

use std::io::Cursor;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::Value;
use tower::ServiceExt;

use tessera_core::{PhotoId, PhotoStore};
use tessera_server::{app, AppState, ThumbnailCache};
use tessera_store::SqliteStore;
use tessera_sync::{hash_reader, Have, PhoneLink};

struct Daemon {
    router: Router,
    state: AppState,
    _dir: tempfile::TempDir,
}

async fn daemon() -> Daemon {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let state =
        AppState::without_brains(store, ThumbnailCache::new(dir.path().join("thumbs"), 128));
    state
        .start_hub(dir.path(), "Home".into(), tessera_share::Network::Loopback)
        .await
        .unwrap();
    Daemon {
        router: app(state.clone()),
        state,
        _dir: dir,
    }
}

async fn call(d: &Daemon, method: &str, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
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

fn jpeg() -> Vec<u8> {
    let img = image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([x as u8 * 3, y as u8 * 5, 90]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_pairs_from_the_phones_screen_and_its_photo_arrives() {
    let d = daemon().await;
    let (status, listed) = call(&d, "GET", "/api/phones").await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["phones"].as_array().unwrap().len(), 0);
    assert_eq!(listed["reachable"], true);

    let (status, invite) = call(&d, "POST", "/api/phones/invite").await;
    assert_eq!(status, StatusCode::OK, "{invite}");
    let text = invite["invite"].as_str().unwrap();
    assert!(text.starts_with("TESSERAPHONE1"));
    assert!(invite["qr_svg"].as_str().unwrap().contains("<svg"));
    assert_eq!(invite["minutes"], 10);

    let phone = PhoneLink::start(iroh::SecretKey::generate(), tessera_sync::Network::Loopback)
        .await
        .unwrap();
    let hub = phone.pair(text, "Pixel 9", "Google Pixel 9").await.unwrap();
    assert_eq!(hub.name, "Home");

    let bytes = jpeg();
    let (h, size) = hash_reader(bytes.as_slice()).unwrap();
    assert_eq!(phone.have(&hub, &[h]).await.unwrap(), vec![Have::No]);
    let id = phone
        .put(
            &hub,
            &h,
            size,
            "PXL_1.jpg",
            &mut Cursor::new(bytes.clone()),
            0,
            &mut |_| {},
        )
        .await
        .unwrap()
        .expect("a new photo");

    // In the library: kept under phones/, byte for byte, with a thumbnail.
    let photo = d.state.store.get_photo(PhotoId(id)).unwrap().unwrap();
    assert!(
        photo.file_path.contains("/phones/pixel-9-"),
        "{}",
        photo.file_path
    );
    assert_eq!(std::fs::read(&photo.file_path).unwrap(), bytes);
    let (status, _) = call(&d, "GET", &format!("/api/photos/{id}/thumb")).await;
    assert_eq!(status, StatusCode::OK);

    let (_, listed) = call(&d, "GET", "/api/phones").await;
    let shown = &listed["phones"][0];
    assert_eq!(shown["name"], "Pixel 9");
    assert_eq!(shown["model"], "Google Pixel 9");
    assert_eq!(shown["photos"], 1);
    assert_eq!(shown["bytes"], size);

    // Unpaired from the screen: the phone is told, and its photo stays.
    let phone_id = shown["id"].as_i64().unwrap();
    let (status, _) = call(&d, "DELETE", &format!("/api/phones/{phone_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let err = phone.hello(&hub, "Pixel 9", "").await.unwrap_err();
    assert_eq!(err.to_string(), tessera_sync::NOT_PAIRED);
    assert!(d.state.store.get_photo(PhotoId(id)).unwrap().is_some());
    let (status, _) = call(&d, "DELETE", &format!("/api/phones/{phone_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    phone.close().await;
}

#[tokio::test]
async fn without_sharing_running_there_is_no_invite() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let state =
        AppState::without_brains(store, ThumbnailCache::new(dir.path().join("thumbs"), 128));
    let d = Daemon {
        router: app(state.clone()),
        state,
        _dir: dir,
    };
    let (_, listed) = call(&d, "GET", "/api/phones").await;
    assert_eq!(listed["reachable"], false);
    let (status, _) = call(&d, "POST", "/api/phones/invite").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}
