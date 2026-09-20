//! What happens to a library when the thing doing the work changes.
//!
//! The case this exists for, verbatim: a plain build has no OCR model, so its
//! stand-in reads every photo, finds nothing, and marks them read. The owner
//! rebuilds with `--features ocr` and restarts. Without a record of who did
//! the work, every photo still counts as read, and the library stays
//! permanently, silently textless — the markers say the work is done and
//! nothing anywhere says by whom.

use std::path::Path;
use std::sync::Arc;

use tessera_ai::{
    EmbeddingTagger, MockEmbedder, MockOcrReader, ObjectDetector, OcrIndex, OcrReader,
};
use tessera_core::{
    ContentHash, NewOcrRegion, NewPhoto, NewTag, OcrStore, Pass, PhotoId, PhotoStore,
    ProviderStore, Result, TagStore,
};
use tessera_store::SqliteStore;

/// A real reader, as far as this test is concerned: it finds text, and — like
/// the actual ocrs reader did — it does not override `pass_version`.
struct RealReader;

impl OcrReader for RealReader {
    fn provider(&self) -> &str {
        "ocrs"
    }

    fn read_text(&self, _path: &Path, _image: &image::DynamicImage) -> Result<Vec<NewOcrRegion>> {
        Ok(vec![NewOcrRegion::text("Index number 4471")])
    }
}

fn library(dir: &Path, store: &SqliteStore, n: u8) {
    for i in 0..n {
        let path = dir.join(format!("pole{i}.png"));
        image::RgbImage::from_pixel(64, 64, image::Rgb([20, 90, 160]))
            .save(&path)
            .unwrap();
        store
            .insert_photo(&NewPhoto::new(
                ContentHash::from_bytes([i + 1; 32]),
                path.to_string_lossy().to_string(),
                "image/png",
            ))
            .unwrap();
    }
}

#[test]
fn installing_a_real_reader_re_reads_what_the_stand_in_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    library(dir.path(), &store, 3);

    // A plain build: the stand-in reads everything and finds nothing.
    let mock = MockOcrReader::new();
    store.adopt_provider(Pass::Text, mock.provider()).unwrap();
    let report = OcrIndex::new(&mock, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(report.scanned, 3);
    assert_eq!(report.with_text, 0);
    assert!(store
        .photos_needing_ocr(mock.pass_version(), 10)
        .unwrap()
        .is_empty());

    // The owner rebuilds with --features ocr. The two readers report the same
    // pass version — that is exactly the trap — so what re-opens the work is
    // the library noticing that somebody else did it.
    let real = RealReader;
    assert_eq!(real.pass_version(), mock.pass_version());
    let reopened = store.adopt_provider(Pass::Text, real.provider()).unwrap();
    assert_eq!(reopened, 3, "the stand-in's scans were left standing");

    let report = OcrIndex::new(&real, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(report.scanned, 3);
    assert_eq!(
        report.with_text, 3,
        "the real reader was never offered the photos"
    );
    assert_eq!(store.ocr_for(PhotoId(1)).unwrap().len(), 1);

    // Restarting the same build changes nothing: adoption is not a re-run.
    assert_eq!(
        store.adopt_provider(Pass::Text, real.provider()).unwrap(),
        0
    );
    assert!(store
        .photos_needing_ocr(real.pass_version(), 10)
        .unwrap()
        .is_empty());
}

#[test]
fn a_provider_change_never_touches_what_a_person_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    library(dir.path(), &store, 2);
    let photo = PhotoId(1);

    let tagger =
        EmbeddingTagger::with_vocabulary(Arc::new(MockEmbedder::new()), &["red", "blue"]).unwrap();
    store
        .adopt_provider(Pass::Objects, tagger.provider())
        .unwrap();
    store
        .replace_ai_tags(
            photo,
            tagger.pass_version(),
            &[NewTag {
                tag: "blue".into(),
                confidence: 0.9,
            }],
        )
        .unwrap();
    // The owner's own word about their own photo.
    store.add_user_tag(photo, "grandma's house").unwrap();

    // A better tagger arrives.
    let reopened = store
        .adopt_provider(Pass::Objects, "tagger/openai/clip-vit-base-patch32")
        .unwrap();
    // One photo had been scanned, so one photo is re-opened — the count is
    // what the pass had actually finished, not the size of the library.
    assert_eq!(reopened, 1);

    let tags: Vec<String> = store
        .tags_for(photo)
        .unwrap()
        .into_iter()
        .map(|t| t.tag)
        .collect();
    assert_eq!(
        tags,
        vec!["grandma's house".to_string()],
        "a machine's guesses are redone; a person's words are not"
    );
}

#[test]
fn a_library_that_never_said_who_read_it_is_read_again() {
    // An existing library, upgraded to a build that records this. Nothing
    // claims its facts, and facts of unknown origin are the whole reason this
    // exists — so they are redone once rather than trusted forever.
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    library(dir.path(), &store, 4);

    let mock = MockOcrReader::new();
    OcrIndex::new(&mock, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(store.pass_provider(Pass::Text).unwrap(), None);

    assert_eq!(store.adopt_provider(Pass::Text, "ocrs").unwrap(), 4);
    assert_eq!(
        store.pass_provider(Pass::Text).unwrap().as_deref(),
        Some("ocrs")
    );
    assert_eq!(store.photos_needing_ocr(2, 10).unwrap().len(), 4);
}

#[test]
fn a_new_library_pays_nothing_to_record_who_is_doing_the_work() {
    let store = SqliteStore::open_in_memory().unwrap();
    for pass in Pass::ALL {
        assert_eq!(store.adopt_provider(pass, "whoever").unwrap(), 0);
    }
}

#[test]
fn every_pass_keeps_its_own_record() {
    // Swapping the text reader must not discard the object tags, and the
    // other way round: one pass changing is not the library changing.
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    library(dir.path(), &store, 1);
    let photo = PhotoId(1);

    store.adopt_provider(Pass::Text, "mock-ocr").unwrap();
    store.adopt_provider(Pass::Objects, "mock-objects").unwrap();
    store
        .put_ocr(photo, 2, &[NewOcrRegion::text("POLE 12")])
        .unwrap();
    store
        .replace_ai_tags(
            photo,
            1,
            &[NewTag {
                tag: "utility pole".into(),
                confidence: 0.8,
            }],
        )
        .unwrap();

    store.adopt_provider(Pass::Text, "ocrs").unwrap();
    assert!(store.ocr_for(photo).unwrap().is_empty());
    assert_eq!(
        store.tags_for(photo).unwrap().len(),
        1,
        "objects were collateral"
    );
}
