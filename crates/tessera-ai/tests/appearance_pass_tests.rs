//! The appearance pass end-to-end against the real store: analyze photos on
//! disk, store colors/scores/kind, auto-tier documents, and find photos again
//! by color through plain keyword search.

use std::path::Path;

use tessera_ai::{AppearanceIndex, PixelAnalyzer};
use tessera_core::{
    AppearanceStore, ContentHash, MediaKind, NewOcrRegion, NewPhoto, OcrStore, PhotoId, PhotoStore,
    SensitivityTier,
};
use tessera_store::SqliteStore;

/// A photograph-like fixture: a light-to-shadow ramp across the frame plus
/// per-channel grain, around a base color. Real frames have both — a flat
/// fill would (quite correctly) be classified as a screenshot — while the
/// hue stays put so the photo still reads as one dominant color.
fn photo_like(path: &Path, base: [u8; 3], mut seed: u32) {
    const W: u32 = 400;
    const H: u32 = 300;
    let mut img = image::RgbImage::new(W, H);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let ramp = 0.7 + 0.45 * (x as f32 / W as f32) * (1.0 - 0.4 * y as f32 / H as f32);
        let mut channels = [0u8; 3];
        for (i, out) in channels.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = ((seed >> 16) & 0xff) as i32 - 128;
            *out = (base[i] as f32 * ramp + grain as f32 * 30.0 / 128.0).clamp(0.0, 255.0) as u8;
        }
        *px = image::Rgb(channels);
    }
    img.save(path).unwrap();
}

/// Insert a photograph fixture, with the camera EXIF a real frame carries.
fn add_photo(store: &SqliteStore, dir: &Path, seed: u8, name: &str, rgb: [u8; 3]) -> PhotoId {
    let path = dir.join(name);
    photo_like(&path, rgb, seed as u32 * 7919 + 1);
    let id = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            path.to_string_lossy().to_string(),
            "image/png",
        ))
        .unwrap();
    store
        .add_exif(
            id,
            &[
                tessera_core::ExifEntry::new("Make", "Pixel"),
                tessera_core::ExifEntry::new("ExposureTime", "1/250"),
            ],
        )
        .unwrap();
    id
}

/// A flat scan/paper fixture — deliberately featureless, the way a document is.
fn add_paper(store: &SqliteStore, dir: &Path, seed: u8, name: &str) -> PhotoId {
    let path = dir.join(name);
    image::RgbImage::from_pixel(1200, 1600, image::Rgb([250, 249, 246]))
        .save(&path)
        .unwrap();
    store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            path.to_string_lossy().to_string(),
            "image/png",
        ))
        .unwrap()
}

#[test]
fn pass_stores_colors_and_makes_them_searchable() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let analyzer = PixelAnalyzer::new();

    let red = add_photo(&store, dir.path(), 1, "truck.png", [220, 30, 30]);
    let green = add_photo(&store, dir.path(), 2, "field.png", [30, 170, 60]);

    let pass = AppearanceIndex::new(&analyzer, &store);
    assert_eq!(pass.pending().unwrap().len(), 2);
    let report = pass.index_pending(usize::MAX).unwrap();
    assert_eq!(report.analyzed, 2);
    assert_eq!(report.documents, 0);
    assert!(pass.pending().unwrap().is_empty());

    let a = store.appearance_for(red).unwrap().unwrap();
    assert_eq!(a.colors[0].name, "red");
    assert_eq!(a.kind, MediaKind::Photo);

    // The payoff: color search with zero AI in the query path.
    assert_eq!(store.search("red", 10).unwrap(), vec![red]);
    assert_eq!(store.search("green", 10).unwrap(), vec![green]);
}

#[test]
fn documents_are_auto_tiered_sensitive() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let analyzer = PixelAnalyzer::new();

    let statement = add_paper(&store, dir.path(), 1, "scan.png");
    let scene = add_photo(&store, dir.path(), 2, "pole.png", [90, 140, 70]);

    // The OCR pass ran first: a page of text on one, a tag number on the other.
    // A page's worth of text, which is what makes something a document: a
    // handful of short lines is a sign, or a caption burnt into a photo.
    let lines: Vec<NewOcrRegion> = (0..24)
        .map(|i| NewOcrRegion::text(format!("line {i} of a printed page of text")))
        .collect();
    store.put_ocr(statement, 1, &lines).unwrap();
    store
        .put_ocr(scene, 1, &[NewOcrRegion::text("TX-4471")])
        .unwrap();

    let report = AppearanceIndex::new(&analyzer, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(report.documents, 1);
    assert_eq!(report.tiered_sensitive, 1);

    assert_eq!(
        store.appearance_for(statement).unwrap().unwrap().kind,
        MediaKind::Document
    );
    assert_eq!(
        store
            .get_photo(statement)
            .unwrap()
            .unwrap()
            .sensitivity_tier,
        SensitivityTier::Sensitive
    );
    // The field photo stays where it was.
    assert_eq!(
        store.get_photo(scene).unwrap().unwrap().sensitivity_tier,
        SensitivityTier::Personal
    );
    assert!(store.search("document", 10).unwrap().contains(&statement));
}

#[test]
fn a_tier_the_owner_chose_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let analyzer = PixelAnalyzer::new();

    let doc = add_paper(&store, dir.path(), 1, "form.png");
    // A page's worth of text, which is what makes something a document: a
    // handful of short lines is a sign, or a caption burnt into a photo.
    let lines: Vec<NewOcrRegion> = (0..24)
        .map(|i| NewOcrRegion::text(format!("line {i} of a printed page of text")))
        .collect();
    store.put_ocr(doc, 1, &lines).unwrap();
    // The owner already decided this one is shareable.
    store
        .set_sensitivity(doc, SensitivityTier::PublicIsh)
        .unwrap();

    let report = AppearanceIndex::new(&analyzer, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(report.documents, 1);
    assert_eq!(report.tiered_sensitive, 0);
    assert_eq!(
        store.get_photo(doc).unwrap().unwrap().sensitivity_tier,
        SensitivityTier::PublicIsh
    );
}

#[test]
fn highlights_rank_the_better_photograph_first() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let analyzer = PixelAnalyzer::new();

    // A well-exposed frame against an underexposed one, both photographs.
    let good = add_photo(&store, dir.path(), 1, "good.png", [130, 120, 110]);
    let dull = add_photo(&store, dir.path(), 2, "dull.png", [18, 18, 22]);

    AppearanceIndex::new(&analyzer, &store)
        .index_pending(usize::MAX)
        .unwrap();

    assert_eq!(
        store.appearance_for(dull).unwrap().unwrap().kind,
        MediaKind::Photo
    );
    assert_eq!(store.best_photos(10).unwrap().first(), Some(&good));
    let good_score = store.appearance_for(good).unwrap().unwrap().aesthetic;
    let dull_score = store.appearance_for(dull).unwrap().unwrap().aesthetic;
    assert!(good_score > dull_score, "{good_score} vs {dull_score}");
}

/// The object pass with the real tagger (over the mock embedder, so the test
/// needs no weights): tags are written from the vocabulary, not from filenames.
#[test]
fn the_embedding_tagger_drives_the_object_pass_end_to_end() {
    use std::sync::Arc;
    use tessera_ai::{EmbeddingTagger, MockEmbedder, ObjectIndex};
    use tessera_core::TagStore;

    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    // Filenames carry no `{braces}`: anything tagged here came from pixels.
    let red = add_photo(&store, dir.path(), 1, "one.png", [220, 30, 30]);
    let blue = add_photo(&store, dir.path(), 2, "two.png", [30, 30, 220]);

    let tagger =
        EmbeddingTagger::with_vocabulary(Arc::new(MockEmbedder::new()), &["red", "green", "blue"])
            .unwrap();
    let report = ObjectIndex::new(&tagger, &store)
        .index_pending(usize::MAX)
        .unwrap();
    assert_eq!(report.scanned, 2);
    assert_eq!(report.tagged, 2);

    let tags_of = |id| {
        store
            .tags_for(id)
            .unwrap()
            .into_iter()
            .map(|t| t.tag)
            .collect::<Vec<_>>()
    };
    assert!(tags_of(red).contains(&"red".to_string()));
    assert!(tags_of(blue).contains(&"blue".to_string()));
    // And the tags are searchable, which is the whole point.
    assert_eq!(store.search("red", 10).unwrap(), vec![red]);
}

#[test]
fn the_pass_reads_colour_from_a_thumbnail_and_focus_from_the_original() {
    // A twelve-megapixel photograph is decoded once, at ingest, to measure
    // focus and make a thumbnail. Decoding it again to sample colour on a
    // 128-pixel square is work nobody asked for — but the answer has to be
    // the same answer, and two of the numbers cannot come from a thumbnail.
    use tessera_core::Quality;
    use tessera_index::ThumbnailCache;

    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let path = dir.path().join("big.png");
    photo_like(&path, [90, 150, 90], 4242);
    let original = image::open(&path).unwrap();

    let hash = ContentHash::from_bytes([77; 32]);
    let mut new = NewPhoto::new(hash, path.to_string_lossy().to_string(), "image/png");
    // What ingest recorded from the original: its true size and its focus.
    new.width = Some(4000);
    new.height = Some(3000);
    new.quality = Some(Quality::new(0.83, 0.71, 1.0));
    let id = store.insert_photo(&new).unwrap();
    store
        .add_exif(id, &[tessera_core::ExifEntry::new("Make", "Pixel")])
        .unwrap();

    let cache = ThumbnailCache::new(dir.path().join("thumbs"), 384);
    cache.ensure_from_image(&hash, &original).unwrap();

    let analyzer = PixelAnalyzer::new();
    let report = AppearanceIndex::new(&analyzer, &store)
        .with_thumbnails(&cache)
        .index_pending(10)
        .unwrap();
    assert_eq!(report.analyzed, 1);

    let appearance = store.appearance_for(id).unwrap().unwrap();
    // Focus is the original's measurement, not the thumbnail's — a downscale
    // reads sharper than the frame it came from, measured at +0.05 to +0.32.
    assert!(
        (appearance.sharpness - 0.83).abs() < 0.001,
        "sharpness came from the wrong pixels: {}",
        appearance.sharpness
    );
    assert!((appearance.exposure - 0.71).abs() < 0.001);
    // And the photo is still scored as the twelve-megapixel frame it is: the
    // resolution factor must not see a 384-pixel thumbnail and mark a real
    // photograph down as a saved web image.
    assert!(
        appearance.aesthetic > 0.5,
        "a 12MP photo was scored as a thumbnail: {}",
        appearance.aesthetic
    );
    assert_eq!(appearance.kind, MediaKind::Photo);
    assert!(!appearance.colors.is_empty());
}
