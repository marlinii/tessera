//! Integration tests for the ingest pipeline: walk, dedup, resumability, and EXIF.

use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};
use tessera_core::{ContentHash, JobStore, NewPhoto, Phash, PhotoStore, Timestamp};
use tessera_index::exif::read_exif;
use tessera_index::Indexer;
use tessera_store::SqliteStore;

fn write_png(dir: &Path, name: &str, seed: u8) -> PathBuf {
    let mut img = RgbImage::new(32, 32);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = Rgb([(x * 8) as u8 ^ seed, (y * 8) as u8, seed]);
    }
    let path = dir.join(name);
    img.save(&path).unwrap();
    path
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exif_sample.jpg")
}

#[test]
fn scan_imports_dedups_and_is_resumable() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    write_png(root, "a.png", 10);
    write_png(root, "b.png", 200);
    // A byte-for-byte duplicate of a.png (different name) must be skipped.
    std::fs::copy(root.join("a.png"), root.join("a_copy.png")).unwrap();
    // And an image nested in a subdirectory must be found by the recursive walk.
    let sub = root.join("nested");
    std::fs::create_dir(&sub).unwrap();
    write_png(&sub, "c.png", 77);

    let store = SqliteStore::open_in_memory().unwrap();
    let stats = Indexer::new(&store).scan(root).unwrap();

    assert_eq!(stats.imported, 3);
    assert_eq!(stats.skipped, 1);
    assert_eq!(stats.failed, 0);
    assert_eq!(store.count().unwrap(), 3);
    assert_eq!(store.pending_count("ingest").unwrap(), 0);

    // Imported photos carry decoded dimensions, a perceptual hash, and a MIME type.
    let hits = store.search("b", 10).unwrap(); // "b.png" filename token
    let photo = store.get_photo(hits[0]).unwrap().unwrap();
    assert_eq!((photo.width, photo.height), (Some(32), Some(32)));
    assert!(photo.phash.is_some());
    assert_eq!(photo.mime, "image/png");

    // Re-scanning imports nothing new — every file is now a known duplicate.
    let again = Indexer::new(&store).scan(root).unwrap();
    assert_eq!(again.imported, 0);
    assert_eq!(again.skipped, 4);
    assert_eq!(store.count().unwrap(), 3);
}

#[test]
fn extracts_exif_datetime_and_gps_from_fixture() {
    let bytes = std::fs::read(fixture()).expect("fixture present");
    let exif = read_exif(&bytes);

    // DateTimeOriginal 2024:07:04 12:30:00, treated as UTC.
    assert_eq!(exif.taken_at, Some(Timestamp(1_720_096_200_000)));

    let loc = exif.location.expect("gps present");
    assert!(
        (loc.lat.unwrap() - 34.0195).abs() < 1e-3,
        "lat = {:?}",
        loc.lat
    );
    assert!(
        (loc.lon.unwrap() + 118.4912).abs() < 1e-3,
        "lon = {:?}",
        loc.lon
    );
    assert!(!exif.entries.is_empty());
}

#[test]
fn ingesting_the_fixture_records_time_and_indexes_exif() {
    let store = SqliteStore::open_in_memory().unwrap();
    let stats = Indexer::new(&store)
        .scan(fixture().parent().unwrap())
        .unwrap();
    assert!(stats.imported >= 1);

    // The EXIF capture year is searchable, and the photo's taken_at is set.
    let ids = store.search("2024", 10).unwrap();
    assert!(!ids.is_empty(), "EXIF date should be searchable via FTS");
    let photo = store.get_photo(ids[0]).unwrap().unwrap();
    assert_eq!(photo.taken_at, Some(Timestamp(1_720_096_200_000)));
}

#[test]
fn reverse_geocode_makes_place_searchable() {
    let store = SqliteStore::open_in_memory().unwrap();
    Indexer::new(&store)
        .scan(fixture().parent().unwrap())
        .unwrap();

    // The fixture's GPS (Santa Monica) is reverse-geocoded to a searchable place name.
    let ids = store.search("Monica", 10).unwrap();
    assert!(
        !ids.is_empty(),
        "GPS should resolve to a searchable place name"
    );
}

#[test]
fn groups_time_adjacent_bursts() {
    let store = SqliteStore::open_in_memory().unwrap();
    let base = 1_720_096_200_000i64;
    let mk = |seed: u8, offset_ms: i64| {
        let mut p = NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            format!("/p/{seed}.jpg"),
            "image/jpeg",
        );
        p.taken_at = Some(Timestamp(base + offset_ms));
        p.phash = Some(Phash(0x0F0F_0F0F_0F0F_0F0F));
        store.insert_photo(&p).unwrap()
    };

    // Three frames within two seconds (a burst), then one ten minutes later.
    let a = mk(1, 0);
    let b = mk(2, 1_000);
    let c = mk(3, 1_800);
    let lone = mk(4, 600_000);

    let groups = tessera_index::grouping::group_bursts(&store, 2_000, 16).unwrap();
    assert_eq!(groups, 1);

    let group = store.get_photo(a).unwrap().unwrap().live_photo_pair_id;
    assert!(group.is_some());
    assert_eq!(
        store.get_photo(b).unwrap().unwrap().live_photo_pair_id,
        group
    );
    assert_eq!(
        store.get_photo(c).unwrap().unwrap().live_photo_pair_id,
        group
    );
    assert_eq!(
        store.get_photo(lone).unwrap().unwrap().live_photo_pair_id,
        None
    );
    assert_eq!(
        store.photos_in_group(&group.unwrap()).unwrap(),
        vec![a, b, c]
    );
}

#[test]
fn importing_on_many_threads_still_imports_each_photo_exactly_once() {
    // Importing is decode-bound, so it runs on every core the machine can
    // spare. Two things have to hold when it does: a photo's bytes decide its
    // identity no matter which thread got there first, and the same bytes
    // arriving twice at the same moment are one photo, not a failure.
    use tessera_core::{DecodeStore, PhotoStore};

    let dir = tempfile::tempdir().unwrap();
    let mut expected = 0;
    for i in 0..60u32 {
        let path = dir.path().join(format!("photo_{i:03}.png"));
        // Every third photo is a byte-identical copy of the one before it.
        let shade = (i / 3 * 7 % 200) as u8;
        image::RgbImage::from_pixel(80, 60, image::Rgb([shade, 90, 160]))
            .save(&path)
            .unwrap();
        if i % 3 == 0 {
            expected += 1;
        }
    }

    let store = SqliteStore::open(dir.path().join("lib.db")).unwrap();
    let thumbs = tessera_index::ThumbnailCache::new(dir.path().join("thumbs"), 64);
    let stats = Indexer::new(&store)
        .with_thumbnails(thumbs)
        .scan(dir.path())
        .unwrap();

    // 60 files, 20 distinct images: one photo each, and no errors anywhere.
    assert_eq!(stats.failed, 0, "a race turned into a failure");
    assert_eq!(store.count().unwrap(), expected);
    assert_eq!(stats.imported, expected);
    assert_eq!(stats.skipped, 60 - expected);
    assert_eq!(store.unreadable_count().unwrap(), 0);

    // And every thumbnail is a whole file, not half of one: they are written
    // beside their final name and renamed into place.
    for photo in store.list_active().unwrap() {
        let thumb = dir
            .path()
            .join("thumbs")
            .join(&photo.content_hash.to_hex()[..2])
            .join(format!("{}.jpg", photo.content_hash.to_hex()));
        assert!(thumb.is_file(), "no thumbnail for {}", photo.file_path);
        assert!(image::open(&thumb).is_ok(), "torn thumbnail: {thumb:?}");
    }
}
