//! End-to-end semantic-search test using the deterministic colour mock: embed a
//! red and a blue image, then verify that colour-themed text queries rank them.

use std::path::Path;

use image::{Rgb, RgbImage};
use tessera_ai::{MockEmbedder, SemanticIndex};
use tessera_core::{ContentHash, NewPhoto, PhotoStore};
use tessera_store::SqliteStore;

fn write_solid(dir: &Path, name: &str, rgb: [u8; 3], seed: u8) -> NewPhoto {
    let path = dir.join(name);
    RgbImage::from_pixel(16, 16, Rgb(rgb)).save(&path).unwrap();
    NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        path.to_string_lossy(),
        "image/png",
    )
}

#[test]
fn semantic_search_matches_colour() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let embedder = MockEmbedder::new();

    let red_id = store
        .insert_photo(&write_solid(dir.path(), "red.png", [230, 20, 20], 1))
        .unwrap();
    let blue_id = store
        .insert_photo(&write_solid(dir.path(), "blue.png", [20, 20, 230], 2))
        .unwrap();

    let index = SemanticIndex::new(&embedder, &store);

    // The embed pass processes both, and is idempotent.
    assert_eq!(index.index_pending(100).unwrap(), 2);
    assert_eq!(index.index_pending(100).unwrap(), 0);

    // Colour-themed queries surface the matching photo first.
    assert_eq!(
        index.search("a red truck", 2).unwrap().first().copied(),
        Some(red_id)
    );
    assert_eq!(
        index
            .search("blue ocean water", 2)
            .unwrap()
            .first()
            .copied(),
        Some(blue_id),
    );
}
