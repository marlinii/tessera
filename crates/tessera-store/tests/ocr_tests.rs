//! OCR storage: scan roundtrips, staleness by pass_version, FTS folding,
//! and sensitivity updates.

use tessera_core::{ContentHash, NewOcrRegion, NewPhoto, OcrStore, PhotoStore, SensitivityTier};
use tessera_store::SqliteStore;

fn photo(seed: u8, path: &str) -> NewPhoto {
    NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg")
}

#[test]
fn ocr_roundtrip_and_fts() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p = store.insert_photo(&photo(1, "/x/IMG_0001.jpg")).unwrap();

    // Both photos start pending.
    assert_eq!(store.photos_needing_ocr(1, 10).unwrap(), vec![p]);

    let regions = vec![
        NewOcrRegion {
            text: "TX-4471".into(),
            bbox: Some("[10,20,80,14]".into()),
            confidence: 0.93,
        },
        NewOcrRegion::text("POLE 12"),
    ];
    store.put_ocr(p, 1, &regions).unwrap();

    // Regions come back in reading order.
    let stored = store.ocr_for(p).unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].text, "TX-4471");
    assert_eq!(stored[0].bbox.as_deref(), Some("[10,20,80,14]"));
    assert!((stored[0].confidence - 0.93).abs() < 1e-6);
    assert_eq!(stored[1].text, "POLE 12");

    // The tag number is now keyword-searchable (zero AI in the query path).
    assert_eq!(store.search("TX-4471", 10).unwrap(), vec![p]);
    assert_eq!(store.photos_with_text().unwrap(), 1);

    // Scanned at v1: no longer pending at v1, stale again at v2.
    assert!(store.photos_needing_ocr(1, 10).unwrap().is_empty());
    assert_eq!(store.photos_needing_ocr(2, 10).unwrap(), vec![p]);

    // A rescan replaces regions and re-folds FTS.
    store
        .put_ocr(p, 2, &[NewOcrRegion::text("SPAN 220")])
        .unwrap();
    assert_eq!(store.ocr_for(p).unwrap().len(), 1);
    assert!(store.search("TX-4471", 10).unwrap().is_empty());
    assert_eq!(store.search("SPAN", 10).unwrap(), vec![p]);
}

#[test]
fn empty_scan_still_completes() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p = store.insert_photo(&photo(2, "/x/plain.jpg")).unwrap();

    store.put_ocr(p, 1, &[]).unwrap();
    // "Looked, nothing there" is recorded — the photo is not re-scanned.
    assert!(store.photos_needing_ocr(1, 10).unwrap().is_empty());
    assert!(store.ocr_for(p).unwrap().is_empty());
    assert_eq!(store.photos_with_text().unwrap(), 0);
}

#[test]
fn sensitivity_updates() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p = store.insert_photo(&photo(3, "/x/id-card.jpg")).unwrap();
    assert_eq!(
        store.get_photo(p).unwrap().unwrap().sensitivity_tier,
        SensitivityTier::Personal
    );

    store
        .set_sensitivity(p, SensitivityTier::Sensitive)
        .unwrap();
    assert_eq!(
        store.get_photo(p).unwrap().unwrap().sensitivity_tier,
        SensitivityTier::Sensitive
    );

    // Unknown photos are an error, not a silent no-op.
    assert!(store
        .set_sensitivity(tessera_core::PhotoId(999), SensitivityTier::Sensitive)
        .is_err());
}
