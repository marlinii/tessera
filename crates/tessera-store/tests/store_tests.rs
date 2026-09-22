//! Integration tests for the SQLite store — the Sprint 1 acceptance criteria:
//! photo insert, hash-based dedup lookup, and full-text search (plus albums).

use tessera_core::{
    AlbumId, AlbumStore, ContentHash, ExifEntry, Location, NewAlbum, NewPhoto, Phash, PhotoStore,
    SensitivityTier,
};
use tessera_store::SqliteStore;

fn hash(seed: u8) -> ContentHash {
    ContentHash::from_bytes([seed; 32])
}

fn photo_at(path: &str, seed: u8) -> NewPhoto {
    NewPhoto::new(hash(seed), path, "image/jpeg")
}

#[test]
fn insert_and_get_roundtrip() {
    let store = SqliteStore::open_in_memory().unwrap();
    let id = store.insert_photo(&photo_at("/photos/a.jpg", 1)).unwrap();

    let got = store.get_photo(id).unwrap().expect("photo exists");
    assert_eq!(got.id, id);
    assert_eq!(got.file_path, "/photos/a.jpg");
    assert_eq!(got.content_hash, hash(1));
    assert_eq!(got.mime, "image/jpeg");
    assert_eq!(got.sensitivity_tier, SensitivityTier::Personal);
    assert!(got.vault.is_none());
    assert_eq!(store.count().unwrap(), 1);

    assert!(store
        .get_photo(tessera_core::PhotoId(4242))
        .unwrap()
        .is_none());
}

#[test]
fn exact_dedup_by_content_hash() {
    let store = SqliteStore::open_in_memory().unwrap();
    let id = store.insert_photo(&photo_at("/photos/a.jpg", 7)).unwrap();

    assert_eq!(
        store.find_by_content_hash(&hash(7)).unwrap().map(|p| p.id),
        Some(id)
    );
    assert!(store.find_by_content_hash(&hash(8)).unwrap().is_none());

    // Re-inserting the same content hash violates the UNIQUE constraint.
    assert!(store
        .insert_photo(&photo_at("/photos/copy.jpg", 7))
        .is_err());
    assert_eq!(store.count().unwrap(), 1);
}

#[test]
fn near_duplicate_by_phash_hamming() {
    let store = SqliteStore::open_in_memory().unwrap();

    let mut a = photo_at("/photos/a.jpg", 10);
    a.phash = Some(Phash(0x0000_0000_0000_0000));
    let id_a = store.insert_photo(&a).unwrap();

    let mut b = photo_at("/photos/b.jpg", 11);
    b.phash = Some(Phash(0x0000_0000_0000_000F)); // 4 bits differ from zero
    let id_b = store.insert_photo(&b).unwrap();

    // Within 2 bits of zero: only A.
    let near = store.find_near_duplicates(Phash(0), 2).unwrap();
    assert_eq!(
        near.iter().map(|n| n.photo.id).collect::<Vec<_>>(),
        vec![id_a]
    );
    assert_eq!(near[0].distance, 0);

    // Within 4 bits: A (0) then B (4), closest first.
    let near = store.find_near_duplicates(Phash(0), 4).unwrap();
    let pairs: Vec<_> = near.iter().map(|n| (n.photo.id, n.distance)).collect();
    assert_eq!(pairs, vec![(id_a, 0), (id_b, 4)]);
}

#[test]
fn full_text_search_over_filename_location_and_exif() {
    let store = SqliteStore::open_in_memory().unwrap();
    let id = store
        .insert_photo(&photo_at("/home/marlin/Photos/2024/beach_sunset.jpg", 20))
        .unwrap();

    // Filename tokens are searchable immediately after insert.
    assert_eq!(store.search("beach", 10).unwrap(), vec![id]);
    assert_eq!(store.search("sunset", 10).unwrap(), vec![id]);

    // Location text becomes searchable after geocoding.
    store
        .set_location(
            id,
            &Location {
                place_name: Some("Santa Monica".into()),
                country: Some("USA".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(store.search("Monica", 10).unwrap(), vec![id]);

    // EXIF values too (e.g. camera make — think Pure-Link equipment tags).
    store
        .add_exif(
            id,
            &[
                ExifEntry::new("Make", "Canon"),
                ExifEntry::new("Model", "EOS-R5"),
            ],
        )
        .unwrap();
    assert_eq!(store.search("Canon", 10).unwrap(), vec![id]);

    // The filename is still searchable after the re-index.
    assert_eq!(store.search("beach", 10).unwrap(), vec![id]);

    // A term that appears nowhere returns nothing.
    assert!(store.search("helicopter", 10).unwrap().is_empty());
}

#[test]
fn albums_group_photos_and_enforce_foreign_keys() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p1 = store.insert_photo(&photo_at("/photos/a.jpg", 30)).unwrap();
    let p2 = store.insert_photo(&photo_at("/photos/b.jpg", 31)).unwrap();

    let album = store
        .create_album(&NewAlbum::manual("Summer 2024"))
        .unwrap();
    store.add_photo_to_album(album, p1, Some("marlin")).unwrap();
    store.add_photo_to_album(album, p2, Some("marlin")).unwrap();
    // Re-adding the same photo is idempotent.
    store.add_photo_to_album(album, p1, Some("marlin")).unwrap();

    let got = store.get_album(album).unwrap().expect("album exists");
    assert_eq!(got.name, "Summer 2024");
    assert_eq!(store.album_photos(album).unwrap(), vec![p1, p2]);

    // Adding to a non-existent album is a foreign-key error.
    assert!(store.add_photo_to_album(AlbumId(9999), p1, None).is_err());
}

#[test]
fn persists_to_disk_and_reopens() {
    let mut path = std::env::temp_dir();
    path.push(format!("tessera-test-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);

    let id = {
        let store = SqliteStore::open(&path).unwrap();
        store
            .insert_photo(&photo_at("/photos/persist.jpg", 42))
            .unwrap()
    };

    // Reopen the same file: the schema migration is idempotent and data survives.
    {
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(store.count().unwrap(), 1);
        assert_eq!(
            store.get_photo(id).unwrap().unwrap().file_path,
            "/photos/persist.jpg"
        );
    }

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}
