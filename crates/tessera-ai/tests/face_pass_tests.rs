//! The face pass end-to-end against the real store: detect → embed →
//! cluster → label, using the deterministic mock detector.

use tessera_ai::{FaceIndex, MockFaceDetector};
use tessera_core::{ContentHash, FaceStore, NewPhoto, PhotoId, PhotoStore, Timestamp};
use tessera_store::SqliteStore;

fn add_photo(
    store: &SqliteStore,
    dir: &std::path::Path,
    seed: u8,
    name: &str,
    taken_ms: i64,
) -> PhotoId {
    let path = dir.join(name);
    image::RgbImage::from_pixel(4, 4, image::Rgb([seed, seed, seed]))
        .save(&path)
        .unwrap();
    let mut np = NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        path.to_string_lossy(),
        "image/png",
    );
    np.taken_at = Some(Timestamp(taken_ms));
    store.insert_photo(&np).unwrap()
}

#[test]
fn face_pass_detects_clusters_and_labels() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();

    // Al appears in three photos, Bo in two (one shared), one photo is empty.
    let p1 = add_photo(&store, dir.path(), 1, "a (face-al).png", 1_000);
    let p2 = add_photo(&store, dir.path(), 2, "b (face-al) (face-bo).png", 2_000);
    let p3 = add_photo(&store, dir.path(), 3, "c (face-al).png", 3_000);
    let p4 = add_photo(&store, dir.path(), 4, "d (face-bo).png", 4_000);
    add_photo(&store, dir.path(), 5, "e-empty.png", 5_000);

    let detector = MockFaceDetector::new();
    let pass = FaceIndex::new(&detector, &store);
    assert_eq!(pass.pending().unwrap().len(), 5);

    let report = pass.index_pending(usize::MAX).unwrap();
    assert_eq!(report.scanned, 5);
    assert_eq!(report.faces, 5);
    assert_eq!(report.clusters, 2);

    // Two anonymous people, largest first: al (3 faces), bo (2 faces).
    let people = store.list_people().unwrap();
    assert_eq!(people.len(), 2);
    assert_eq!(people[0].faces, 3);
    assert_eq!(people[0].photos, 3);
    assert_eq!(people[0].display_name, None);
    assert_eq!(people[1].faces, 2);

    let al = people[0].cluster_id;
    let bo = people[1].cluster_id;
    assert_eq!(store.person_photos(al).unwrap(), vec![p3, p2, p1]);
    assert_eq!(store.person_photos(bo).unwrap(), vec![p4, p2]);

    // One-tap label.
    store.name_person(al, "Al").unwrap();
    assert_eq!(
        store.list_people().unwrap()[0].display_name.as_deref(),
        Some("Al")
    );

    // Incremental: a new photo of Al joins the existing (labeled) cluster.
    let p6 = add_photo(&store, dir.path(), 6, "f (face-al).png", 6_000);
    let report = pass.index_pending(usize::MAX).unwrap();
    assert_eq!(report.scanned, 1);
    assert_eq!(report.clusters, 2, "no new cluster for a known face");
    assert_eq!(store.person_photos(al).unwrap(), vec![p6, p3, p2, p1]);
    assert_eq!(
        store.list_people().unwrap()[0].display_name.as_deref(),
        Some("Al"),
        "label survives re-clustering"
    );

    // A brand-new person starts a fresh anonymous cluster.
    add_photo(&store, dir.path(), 7, "g (face-cy).png", 7_000);
    let report = pass.index_pending(usize::MAX).unwrap();
    assert_eq!(report.clusters, 3);

    // Nothing pending afterwards; re-run is a no-op.
    assert!(pass.pending().unwrap().is_empty());
    assert_eq!(pass.index_pending(usize::MAX).unwrap().scanned, 0);
}
