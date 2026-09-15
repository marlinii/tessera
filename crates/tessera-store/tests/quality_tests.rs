//! Quality at ingest, and the question it exists to answer: of a dozen
//! near-identical frames, which one is worth keeping?

use tessera_core::{ContentHash, NewPhoto, PhotoStore, Quality};
use tessera_store::SqliteStore;

fn frame(seed: u8, group: &str, quality: Option<Quality>) -> NewPhoto {
    let mut p = NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        format!("/burst/{seed}.jpg"),
        "image/jpeg",
    );
    p.live_photo_pair_id = Some(group.to_string());
    p.quality = quality;
    p
}

#[test]
fn quality_survives_the_round_trip() {
    let store = SqliteStore::open_in_memory().unwrap();
    let measured = Quality::new(0.8, 0.6, 1.0);
    let id = store.insert_photo(&frame(1, "b", Some(measured))).unwrap();

    let photo = store.get_photo(id).unwrap().unwrap();
    let stored = photo.quality.expect("quality was stored");
    assert!((stored.sharpness - 0.8).abs() < 1e-6);
    assert!((stored.score - measured.score).abs() < 1e-6);

    // A photo that could not be decoded simply has no quality — not a zero,
    // which would rank it below every real frame as if it were terrible.
    let undecodable = store.insert_photo(&frame(2, "b", None)).unwrap();
    assert!(store
        .get_photo(undecodable)
        .unwrap()
        .unwrap()
        .quality
        .is_none());
}

#[test]
fn the_best_frame_of_a_burst_is_the_one_worth_keeping() {
    let store = SqliteStore::open_in_memory().unwrap();
    // A burst: one crisp frame among blurred ones.
    let blurred_a = store
        .insert_photo(&frame(1, "burst-1", Some(Quality::new(0.2, 0.7, 1.0))))
        .unwrap();
    let crisp = store
        .insert_photo(&frame(2, "burst-1", Some(Quality::new(0.9, 0.7, 1.0))))
        .unwrap();
    let blurred_b = store
        .insert_photo(&frame(3, "burst-1", Some(Quality::new(0.3, 0.8, 1.0))))
        .unwrap();
    // …and an unrelated photo that happens to be excellent.
    store
        .insert_photo(&frame(4, "burst-2", Some(Quality::new(1.0, 1.0, 1.0))))
        .unwrap();

    assert_eq!(store.best_in_group("burst-1").unwrap(), Some(crisp));
    assert_ne!(store.best_in_group("burst-1").unwrap(), Some(blurred_a));
    assert_ne!(store.best_in_group("burst-1").unwrap(), Some(blurred_b));
    assert_eq!(store.best_in_group("nothing").unwrap(), None);

    // A group where nothing could be measured has no best frame, rather than
    // an arbitrary one presented as the pick.
    store.insert_photo(&frame(5, "unmeasured", None)).unwrap();
    assert_eq!(store.best_in_group("unmeasured").unwrap(), None);
}
