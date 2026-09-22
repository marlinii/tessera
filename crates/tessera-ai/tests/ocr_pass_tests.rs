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

/// A reader that returns one real frame's recognised text, verbatim.
///
/// The lines and their boxes are what `ocrs` actually produced for a pole
/// photograph in Gallatin County, Illinois — including the stray "M" between
/// the town and the county, and the bar from the map inset that sits closer
/// to the county line in reading order than the town does.
struct StampedFrame;

impl tessera_ai::ocr::OcrReader for StampedFrame {
    fn provider(&self) -> &str {
        "stamped-frame"
    }

    fn read_text(
        &self,
        _path: &std::path::Path,
        _image: &image::DynamicImage,
    ) -> tessera_core::Result<Vec<tessera_core::NewOcrRegion>> {
        let rows: &[(&str, [i64; 4])] = &[
            ("MAW", [2684, 2932, 313, 91]),
            ("Index number 147", [1962, 3048, 1037, 104]),
            ("37.71775506 88.18127449", [1452, 3319, 1512, 101]),
            ("? East Logan Avenue", [1642, 3473, 1327, 110]),
            ("Shawneetown", [2209, 3601, 786, 112]),
            ("M", [2984, 3664, 11, 11]),
            ("Belle Beauty Bar", [2, 3745, 334, 41]),
            ("Gallatin County", [2146, 3752, 849, 99]),
            ("lllinois", [2635, 3876, 352, 92]),
        ];
        Ok(rows
            .iter()
            .map(|(text, bbox)| tessera_core::NewOcrRegion {
                text: (*text).to_string(),
                bbox: Some(serde_json::to_string(bbox).unwrap()),
                confidence: 1.0,
            })
            .collect())
    }
}

/// The place comes off the face of the photo, and says so.
///
/// The bundled geocoder knows cities of 15,000 and up and will not name a
/// place more than 50 km away, so for a village like this it names nothing —
/// while the photo has been carrying the address in the corner all along.
#[test]
fn the_pass_takes_the_place_from_the_address_burnt_into_the_frame() {
    use tessera_core::{Location, PlaceSource};

    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let photo = add_photo(&store, dir.path(), 1, "MAW_147.png");

    // What the library knows before the pass: where, but not what it is called.
    store
        .set_location(
            photo,
            &Location {
                lat: Some(37.71775),
                lon: Some(-88.18127),
                ..Location::default()
            },
        )
        .unwrap();

    let reader = StampedFrame;
    let report = OcrIndex::new(&reader, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(report.placed, 1);

    let located = store.get_location(photo).unwrap().unwrap();
    assert_eq!(located.place_name.as_deref(), Some("Shawneetown"));
    assert_eq!(
        located.admin_area.as_deref(),
        Some("Gallatin County, Illinois")
    );
    assert_eq!(located.place_source, Some(PlaceSource::Photo));
    // The coordinates are the EXIF's, untouched: the recogniser drops decimal
    // points and turns 3 into 8, so the stamp names the place and never says
    // where it is.
    assert_eq!(located.lat, Some(37.71775));
    assert_eq!(located.lon, Some(-88.18127));

    // And the name is searchable, like any other thing the library learned.
    assert_eq!(store.search("Shawneetown", 10).unwrap(), vec![photo]);
}
