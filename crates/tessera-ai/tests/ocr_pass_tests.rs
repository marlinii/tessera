//! The OCR pass end-to-end against the real store: scan → regions → FTS →
//! sensitivity auto-tiering, using the deterministic mock reader.

use tessera_ai::{MockOcrReader, OcrIndex};
use tessera_core::{ContentHash, NewPhoto, OcrStore, PhotoId, PhotoStore, SensitivityTier};
use tessera_store::SqliteStore;

/// Save a tiny PNG under `name` and register it as a photo.
fn add_photo(store: &SqliteStore, dir: &std::path::Path, seed: u8, name: &str) -> PhotoId {
    let path = dir.join(name);
    image::RgbImage::from_pixel(4, 4, image::Rgb([120, 120, 120]))
        .save(&path)
        .unwrap();
    let np = NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        path.to_string_lossy(),
        "image/png",
    );
    store.insert_photo(&np).unwrap()
}

#[test]
fn ocr_pass_reads_tiers_and_indexes() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();

    let tagged = add_photo(&store, dir.path(), 1, "pole [TX-4471] [SPAN 220].png");
    let plain = add_photo(&store, dir.path(), 2, "IMG_0002.png");
    let document = add_photo(&store, dir.path(), 3, "scan [PASSPORT] [No 12345].png");

    let reader = MockOcrReader::new();
    let pass = OcrIndex::new(&reader, &store);
    assert_eq!(pass.pending().unwrap().len(), 3);

    let mut narrated: Vec<PhotoId> = Vec::new();
    let report = pass
        .index_pending_with(usize::MAX, |id, regions| {
            assert!(!regions.is_empty());
            narrated.push(id);
        })
        .unwrap();
    assert_eq!(report.scanned, 3);
    assert_eq!(report.with_text, 2);
    assert_eq!(report.tiered_sensitive, 1);
    assert_eq!(narrated, vec![tagged, document]);

    // The field tag is searchable; regions are stored in order.
    assert_eq!(store.search("TX-4471", 10).unwrap(), vec![tagged]);
    let regions = store.ocr_for(tagged).unwrap();
    assert_eq!(regions[0].text, "TX-4471");
    assert_eq!(regions[1].text, "SPAN 220");
    assert!(store.ocr_for(plain).unwrap().is_empty());

    // The document photo was auto-promoted; ordinary photos were not.
    assert_eq!(
        store.get_photo(document).unwrap().unwrap().sensitivity_tier,
        SensitivityTier::Sensitive
    );
    assert_eq!(
        store.get_photo(tagged).unwrap().unwrap().sensitivity_tier,
        SensitivityTier::Personal
    );

    // The pass is incremental: nothing pending, a re-run does nothing.
    assert!(pass.pending().unwrap().is_empty());
    assert_eq!(pass.index_pending(usize::MAX).unwrap().scanned, 0);
}

#[test]
fn user_chosen_tiers_are_never_overridden() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();

    // The user already marked this shareable; a "statement" keyword must not
    // yank it back to sensitive.
    let chosen = add_photo(&store, dir.path(), 4, "sign [BANK STATEMENT DAY].png");
    store
        .set_sensitivity(chosen, SensitivityTier::PublicIsh)
        .unwrap();

    let reader = MockOcrReader::new();
    let report = OcrIndex::new(&reader, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(report.tiered_sensitive, 0);
    assert_eq!(
        store.get_photo(chosen).unwrap().unwrap().sensitivity_tier,
        SensitivityTier::PublicIsh
    );
    // The text itself is still indexed — tiering and indexing are separate.
    assert_eq!(store.search("BANK", 10).unwrap(), vec![chosen]);
}
