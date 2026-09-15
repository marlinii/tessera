//! What the library does with formats it can and cannot read.
//!
//! The RAW fixtures here are synthetic: a TIFF-style header, an embedded
//! thumbnail and preview, and a block of sensor-shaped noise. That is the
//! structure the extractor actually navigates, but it is **not** a camera
//! file — this proves the logic, not compatibility with any given camera.

use std::path::Path;

use tessera_core::{DecodeStore, PhotoStore};
use tessera_index::{Indexer, Outcome};
use tessera_store::SqliteStore;

fn jpeg(width: u32, height: u32, shade: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        width,
        height,
        image::Rgb([shade, 60, 120]),
    ))
    .write_to(&mut out, image::ImageFormat::Jpeg)
    .unwrap();
    out.into_inner()
}

/// A camera-RAW-shaped file: header, thumbnail, preview, sensor data.
fn write_fake_raw(path: &Path) {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x49, 0x49, 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00]);
    out.extend_from_slice(&jpeg(160, 120, 40));
    out.extend_from_slice(&[0x11; 256]);
    out.extend_from_slice(&jpeg(600, 400, 210));
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xC3]);
    out.extend_from_slice(&[0x77; 8192]);
    out.extend_from_slice(&[0xFF, 0xD9]);
    std::fs::write(path, out).unwrap();
}

#[test]
fn a_raw_file_becomes_a_real_photo() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("IMG_0042.CR2");
    write_fake_raw(&raw);

    let store = SqliteStore::open_in_memory().unwrap();
    let Outcome::Imported(id) = Indexer::new(&store).ingest_file(&raw).unwrap() else {
        panic!("a RAW with a preview should import as a readable photo");
    };

    let photo = store.get_photo(id).unwrap().unwrap();
    // Read through the camera's own preview, not the thumbnail beside it.
    assert_eq!((photo.width, photo.height), (Some(600), Some(400)));
    // Everything that depends on pixels is therefore available: a RAW is a
    // first-class photo, not a filename in a list.
    assert!(photo.phash.is_some(), "no perceptual hash");
    assert!(photo.quality.is_some(), "no quality measurement");
    assert_eq!(photo.mime, "image/x-canon-cr2");
    // And it is not recorded as unreadable.
    assert_eq!(store.unreadable_count().unwrap(), 0);
    // The original is untouched — Tessera read it, nothing more.
    assert!(raw.exists());
}

#[test]
fn a_file_that_cannot_be_read_is_kept_and_recorded_rather_than_retried() {
    let dir = tempfile::tempdir().unwrap();
    let heic = dir.path().join("iphone.heic");
    std::fs::write(&heic, b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic").unwrap();

    let store = SqliteStore::open_in_memory().unwrap();
    let outcome = Indexer::new(&store).ingest_file(&heic).unwrap();
    let Outcome::Unreadable(id) = outcome else {
        panic!("expected an unreadable import, got {outcome:?}");
    };

    // It is in the library: the owner has this file, and saying otherwise
    // would be a lie about what they have.
    let photo = store.get_photo(id).unwrap().unwrap();
    assert_eq!(photo.mime, "image/heic");
    assert!(photo.width.is_none());

    // It is recorded, with a reason worth reading and the decoder build that
    // gave up — so it stops being work.
    assert_eq!(store.unreadable_count().unwrap(), 1);
    let failure = &store.unreadable(10).unwrap()[0];
    assert_eq!(failure.photo_id, id);
    assert!(failure.reason.contains("iphone.heic"), "{}", failure.reason);
    assert_eq!(failure.decoder_version, tessera_index::DECODER_VERSION);

    // And no pass will ask for it again.
    use tessera_core::{AppearanceStore, CaptionStore, OcrStore, TagStore, VectorStore};
    assert!(store.photos_needing_ocr(1, 10).unwrap().is_empty());
    assert!(store.photos_needing_appearance(1, 10).unwrap().is_empty());
    assert!(store.photos_needing_objects(1, 10).unwrap().is_empty());
    assert!(store.photos_needing_caption("m", 1, 10).unwrap().is_empty());
    assert!(store.photos_without_embedding("m", 10).unwrap().is_empty());
}

#[test]
fn a_better_decoder_picks_up_everything_the_old_one_could_not() {
    let dir = tempfile::tempdir().unwrap();
    let heic = dir.path().join("iphone.heic");
    std::fs::write(&heic, b"not a format this build knows").unwrap();

    let store = SqliteStore::open_in_memory().unwrap();
    Indexer::new(&store).ingest_file(&heic).unwrap();
    use tessera_core::OcrStore;
    assert!(store.photos_needing_ocr(1, 10).unwrap().is_empty());

    // A later build that reads more formats announces itself by version, and
    // every file the old one gave up on becomes eligible again — no re-import,
    // no rescan, nothing for the owner to do.
    let cleared = store
        .clear_stale_decode_failures(tessera_index::DECODER_VERSION + 1)
        .unwrap();
    assert_eq!(cleared, 1);
    assert_eq!(store.unreadable_count().unwrap(), 0);
    assert_eq!(store.photos_needing_ocr(1, 10).unwrap().len(), 1);

    // The same version clears nothing: only an actual improvement re-tries.
    Indexer::new(&store).ingest_file(&heic).unwrap();
    assert_eq!(
        store
            .clear_stale_decode_failures(tessera_index::DECODER_VERSION)
            .unwrap(),
        0
    );
}

#[test]
fn a_decoder_change_makes_the_library_redo_what_it_derived_from_pixels() {
    use tessera_core::{AppearanceStore, ContentHash as CH, MediaKind, NewAppearance, NewPhoto};

    let store = SqliteStore::open_in_memory().unwrap();
    let id = store
        .insert_photo(&NewPhoto::new(
            CH::from_bytes([5; 32]),
            "/x/a.jpg",
            "image/jpeg",
        ))
        .unwrap();
    // A fact derived from the pixels, computed by the old decoder.
    store
        .put_appearance(
            id,
            1,
            &NewAppearance {
                kind: MediaKind::Photo,
                ..NewAppearance::default()
            },
        )
        .unwrap();
    assert!(store.appearance_for(id).unwrap().is_some());
    assert_eq!(store.processed_decoder_version().unwrap(), 0);

    // The decoder learns something — a new format, or which way is up.
    store.reprocess_for_decoder(7).unwrap();

    // What was derived from the wrong pixels is gone, and will be redone.
    assert!(store.appearance_for(id).unwrap().is_none());
    assert_eq!(store.processed_decoder_version().unwrap(), 7);
    // The photo itself is untouched — nothing is re-imported.
    assert_eq!(store.count().unwrap(), 1);
    assert!(store.get_photo(id).unwrap().is_some());
}
