//! Integration tests for the ingest pipeline: walk, dedup, resumability, and EXIF.

use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};
use tessera_core::{JobStore, PhotoStore, Timestamp};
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
