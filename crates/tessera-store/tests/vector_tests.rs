//! Integration tests for the vector store (embedding storage + cosine search).

use tessera_core::{ContentHash, NewPhoto, PhotoStore, VectorStore};
use tessera_store::SqliteStore;

fn photo(seed: u8) -> NewPhoto {
    NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        format!("/p/{seed}.jpg"),
        "image/jpeg",
    )
}

#[test]
fn stores_and_searches_embeddings() {
    let store = SqliteStore::open_in_memory().unwrap();
    let a = store.insert_photo(&photo(1)).unwrap();
    let b = store.insert_photo(&photo(2)).unwrap();

    store.put_embedding(a, "m", &[1.0, 0.0, 0.0]).unwrap();
    store.put_embedding(b, "m", &[0.0, 1.0, 0.0]).unwrap();

    assert!(store.has_embedding(a, "m").unwrap());
    assert_eq!(store.embedding_count("m").unwrap(), 2);

    // Nearest to a mostly-x vector is `a`.
    let hits = store.nearest("m", &[0.9, 0.1, 0.0], 2).unwrap();
    assert_eq!(hits[0].photo_id, a);
    assert!(hits[0].score > hits[1].score);

    // Work-list: both photos lack a different model; none lack "m".
    assert_eq!(
        store.photos_without_embedding("other", 10).unwrap().len(),
        2
    );
    assert!(store.photos_without_embedding("m", 10).unwrap().is_empty());

    // Upsert replaces rather than duplicating.
    store.put_embedding(a, "m", &[0.0, 0.0, 1.0]).unwrap();
    assert_eq!(store.embedding_count("m").unwrap(), 2);
}
