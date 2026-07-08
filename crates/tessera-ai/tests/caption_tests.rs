//! The caption pass, end-to-end with the mock captioner: caption photos on
//! disk, store the text, and find it again through plain keyword search.

use tessera_ai::{CaptionIndex, Captioner, MockCaptioner};
use tessera_core::{CaptionStore, NewPhoto, PhotoStore};
use tessera_store::SqliteStore;

fn save_solid(dir: &std::path::Path, name: &str, rgb: [u8; 3]) -> String {
    let path = dir.join(name);
    image::RgbImage::from_pixel(16, 16, image::Rgb(rgb))
        .save(&path)
        .unwrap();
    path.to_string_lossy().to_string()
}

#[test]
fn mock_captioner_names_the_dominant_colour() {
    let red = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        8,
        8,
        image::Rgb([220, 30, 30]),
    ));
    let caption = MockCaptioner::new().caption(&red).unwrap();
    assert!(caption.contains("red"), "got: {caption}");
}

#[test]
fn caption_pass_writes_searchable_text() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let captioner = MockCaptioner::new();

    let red_path = save_solid(dir.path(), "one.png", [230, 20, 20]);
    let blue_path = save_solid(dir.path(), "two.png", [20, 20, 230]);
    let red_id = store
        .insert_photo(&NewPhoto::new(
            tessera_core::ContentHash::from_bytes([1; 32]),
            &red_path,
            "image/png",
        ))
        .unwrap();
    store
        .insert_photo(&NewPhoto::new(
            tessera_core::ContentHash::from_bytes([2; 32]),
            &blue_path,
            "image/png",
        ))
        .unwrap();

    let index = CaptionIndex::new(&captioner, &store);
    assert_eq!(index.pending().unwrap().len(), 2);

    let mut seen = Vec::new();
    let n = index
        .index_pending_with(usize::MAX, |id, text| seen.push((id, text.to_string())))
        .unwrap();
    assert_eq!(n, 2);
    assert_eq!(seen.len(), 2);
    assert!(index.pending().unwrap().is_empty());

    // The caption is stored under the mock's model id…
    let stored = store
        .get_caption(red_id, captioner.model_id())
        .unwrap()
        .unwrap();
    assert_eq!(stored.text, "a solid red image");

    // …and its words are now plain keyword-searchable (filenames carry no colour).
    assert_eq!(store.search("red", 10).unwrap(), vec![red_id]);

    // A second run is a no-op.
    assert_eq!(index.index_pending(usize::MAX).unwrap(), 0);
}
