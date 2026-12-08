//! Photos the library keeps itself are sealed like the rest of it
//! (`tessera_server::held`): drafts and committed edits as they are made,
//! and whatever was kept from before at the next start — while the owner's
//! own photos are never touched.

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use tessera_core::sealed::is_sealed;
use tessera_core::{ContentHash, NewPhoto, PhotoId, PhotoStore};
use tessera_server::{app, AppState, ThumbnailCache};
use tessera_store::{LibrarySecret, SqliteStore};

fn picture(path: &Path) {
    let mut img = image::RgbImage::new(320, 240);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8]);
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    img.save(path).unwrap();
}

fn encrypted(dir: &Path) -> Arc<SqliteStore> {
    let secret = LibrarySecret::generate().unwrap();
    Arc::new(
        SqliteStore::open_encrypted(dir.join("library.db"), secret)
            .unwrap()
            .unwrap(),
    )
}

fn import(store: &SqliteStore, path: &Path) -> PhotoId {
    let bytes = std::fs::read(path).unwrap();
    let new = NewPhoto::new(
        ContentHash::from_bytes(*blake3::hash(&bytes).as_bytes()),
        path.to_string_lossy().to_string(),
        "image/png",
    );
    store.insert_photo(&new).unwrap()
}

async fn get(router: &axum::Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let resp = router
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, body.to_vec())
}

#[tokio::test]
async fn drafts_and_edits_are_sealed_and_the_owners_photo_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let store = encrypted(dir.path());
    let own = dir.path().join("photos").join("mom at the lake.png");
    picture(&own);
    let before = std::fs::read(&own).unwrap();
    let photo = import(&store, &own);

    let thumbs = ThumbnailCache::new(dir.path().join("thumbs"), 128).with_key(store.file_key());
    let edits = dir.path().join("tessera-edits");
    let state = AppState::without_brains(store.clone(), thumbs).with_workshop(&edits);
    let router = app(state.clone());

    let draft = state
        .workshop
        .draft(
            photo,
            &json!([{ "op": "caption", "text": "the lake", "position": "bottom", "size": "large" }]),
        )
        .unwrap();
    let draft_file = state.workshop.draft_path(&draft.token).unwrap();
    assert!(
        is_sealed(&std::fs::read(&draft_file).unwrap()),
        "the draft is sealed"
    );
    let note = edits.join("drafts").join(format!("{}.json", draft.token));
    assert!(
        is_sealed(&std::fs::read(&note).unwrap()),
        "its note is sealed"
    );

    // The owner still sees it.
    let (status, shown) = get(&router, &format!("/api/edits/{}", draft.token)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(image::load_from_memory(&shown).is_ok());

    let kept = state.workshop.keep(&draft.token, "owner").unwrap();
    let landed = Path::new(&kept.file_path);
    assert!(landed.starts_with(edits.join("committed")));
    let name = landed.file_name().unwrap().to_string_lossy();
    assert!(!name.contains("mom") && !name.contains("lake"), "{name}");
    assert!(
        is_sealed(&std::fs::read(landed).unwrap()),
        "the edit is sealed"
    );

    // It is a photo like any other: served whole, and thumbnailed.
    let (status, original) = get(&router, &format!("/api/photos/{}/file", kept.photo_id)).await;
    assert_eq!(status, StatusCode::OK);
    let img = image::load_from_memory(&original).unwrap();
    assert_eq!((img.width(), img.height()), (320, 240));
    let (status, thumb) = get(&router, &format!("/api/photos/{}/thumb", kept.photo_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(image::load_from_memory(&thumb).is_ok());
    let held = store.get_photo(PhotoId(kept.photo_id)).unwrap().unwrap();
    assert_eq!(
        tessera_index::hash::content_hash_file(landed).unwrap(),
        held.content_hash,
        "hashed as what it holds"
    );

    // The owner's own photo is exactly what it was.
    assert_eq!(std::fs::read(&own).unwrap(), before);
}

#[tokio::test]
async fn what_was_kept_before_is_sealed_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let store = encrypted(dir.path());

    // A photo a peer sent, written plain under a telling name.
    let received = dir
        .path()
        .join("received")
        .join("peer-3")
        .join("0a1b2c3d4e5f-grandma.png");
    picture(&received);
    let plain = std::fs::read(&received).unwrap();
    let photo = import(&store, &received);
    let hash = store.get_photo(photo).unwrap().unwrap().content_hash;

    // What was collected of a peer's share, and its markers.
    let peer = dir.path().join("mirror").join("peer-endpoint");
    std::fs::create_dir_all(peer.join("blobs")).unwrap();
    std::fs::write(peer.join("share-1.json"), br#"{"names":"Grandma"}"#).unwrap();
    std::fs::write(peer.join("blobs").join("b1"), b"collected pixels").unwrap();
    std::fs::write(peer.join("synced-at"), b"1700000000000").unwrap();
    std::fs::write(peer.join("offline-1"), b"").unwrap();

    // An owner's photo elsewhere is not the library's to seal.
    let own = dir.path().join("photos").join("mine.png");
    picture(&own);
    let own_before = std::fs::read(&own).unwrap();

    let sealed = tessera_server::held::seal_earlier(&store, dir.path()).unwrap();
    assert_eq!(sealed, 3, "the photo, the share and what was collected");

    let moved = store.get_photo(photo).unwrap().unwrap();
    let at = Path::new(&moved.file_path);
    assert_ne!(at, received.as_path());
    assert!(!received.exists(), "the plain file is gone");
    assert!(!at.to_string_lossy().contains("grandma"));
    assert_eq!(at.extension().unwrap(), "png");
    assert!(is_sealed(&std::fs::read(at).unwrap()));
    assert_eq!(tessera_core::sealed::read(at).unwrap(), plain);
    assert_eq!(moved.content_hash, hash);
    assert!(tessera_index::decode::open(at).is_ok());

    assert!(is_sealed(
        &std::fs::read(peer.join("share-1.json")).unwrap()
    ));
    assert_eq!(
        tessera_core::sealed::read(&peer.join("blobs").join("b1")).unwrap(),
        b"collected pixels"
    );
    assert_eq!(
        std::fs::read(peer.join("synced-at")).unwrap(),
        b"1700000000000"
    );
    assert_eq!(std::fs::read(&own).unwrap(), own_before);

    // Nothing left to do the next time.
    assert_eq!(
        tessera_server::held::seal_earlier(&store, dir.path()).unwrap(),
        0
    );
}

#[tokio::test]
async fn a_library_that_is_not_encrypted_keeps_its_files_plain() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("library.db")).unwrap());
    let received = dir.path().join("received").join("peer-1").join("x.png");
    picture(&received);
    let before = std::fs::read(&received).unwrap();
    import(&store, &received);
    assert_eq!(
        tessera_server::held::seal_earlier(&store, dir.path()).unwrap(),
        0
    );
    assert_eq!(std::fs::read(&received).unwrap(), before);
}
