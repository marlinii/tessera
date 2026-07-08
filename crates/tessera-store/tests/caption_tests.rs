//! Caption storage: roundtrip, pass_version re-run semantics, and FTS folding.

use tessera_core::{CaptionStore, ContentHash, NewPhoto, PhotoStore};
use tessera_store::SqliteStore;

fn photo(seed: u8, path: &str) -> NewPhoto {
    NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg")
}

#[test]
fn caption_roundtrip_and_needing_list() {
    let store = SqliteStore::open_in_memory().unwrap();
    let a = store.insert_photo(&photo(1, "/x/a.jpg")).unwrap();
    let b = store.insert_photo(&photo(2, "/x/b.jpg")).unwrap();

    // Both photos start out needing a caption.
    let pending = store.photos_needing_caption("vlm-1", 1, 100).unwrap();
    assert_eq!(pending, vec![a, b]);

    store
        .put_caption(a, "vlm-1", 1, "a dog on a beach")
        .unwrap();
    let got = store.get_caption(a, "vlm-1").unwrap().unwrap();
    assert_eq!(got.text, "a dog on a beach");
    assert_eq!(got.pass_version, 1);
    assert_eq!(store.caption_count("vlm-1").unwrap(), 1);

    // Only the uncaptioned photo remains pending; another model sees both.
    assert_eq!(
        store.photos_needing_caption("vlm-1", 1, 100).unwrap(),
        vec![b]
    );
    assert_eq!(
        store.photos_needing_caption("vlm-2", 1, 100).unwrap(),
        vec![a, b]
    );

    // Bumping pass_version marks existing captions stale (re-runnable pass).
    assert_eq!(
        store.photos_needing_caption("vlm-1", 2, 100).unwrap(),
        vec![a, b]
    );
    store
        .put_caption(a, "vlm-1", 2, "a golden retriever on a beach")
        .unwrap();
    assert_eq!(
        store.photos_needing_caption("vlm-1", 2, 100).unwrap(),
        vec![b]
    );

    // Upsert replaced, not duplicated.
    assert_eq!(store.caption_count("vlm-1").unwrap(), 1);
    assert_eq!(store.captions_for(a).unwrap().len(), 1);
}

#[test]
fn caption_text_is_keyword_searchable() {
    let store = SqliteStore::open_in_memory().unwrap();
    let id = store.insert_photo(&photo(3, "/x/IMG_0042.jpg")).unwrap();

    // Before captioning, a content word finds nothing.
    assert!(store.search("transformer", 10).unwrap().is_empty());

    store
        .put_caption(id, "vlm-1", 1, "a lineman replacing a pole transformer")
        .unwrap();
    assert_eq!(store.search("transformer", 10).unwrap(), vec![id]);

    // Re-captioning replaces the searchable text rather than accumulating it.
    store
        .put_caption(id, "vlm-1", 2, "a red barn in a field")
        .unwrap();
    assert_eq!(store.search("barn", 10).unwrap(), vec![id]);
    assert!(store.search("transformer", 10).unwrap().is_empty());
}
