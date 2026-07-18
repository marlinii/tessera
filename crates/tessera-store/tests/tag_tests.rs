//! Tag storage: AI replace semantics, user tags, FTS folding, counts.

use tessera_core::{ContentHash, NewPhoto, NewTag, PhotoStore, TagSource, TagStore};
use tessera_store::SqliteStore;

fn photo(seed: u8, path: &str) -> NewPhoto {
    NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg")
}

fn ai(tag: &str, confidence: f32) -> NewTag {
    NewTag {
        tag: tag.to_string(),
        confidence,
    }
}

#[test]
fn ai_tags_replace_user_tags_persist() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p = store.insert_photo(&photo(1, "/x/site.jpg")).unwrap();

    assert_eq!(store.photos_needing_objects(1, 10).unwrap(), vec![p]);
    store
        .replace_ai_tags(p, 1, &[ai("Ladder", 0.9), ai("truck", 0.7)])
        .unwrap();
    store.add_user_tag(p, " Job-Site ").unwrap();

    // User first, then AI by confidence; labels normalized lowercase.
    let tags = store.tags_for(p).unwrap();
    let view: Vec<(&str, TagSource)> = tags.iter().map(|t| (t.tag.as_str(), t.source)).collect();
    assert_eq!(
        view,
        vec![
            ("job-site", TagSource::User),
            ("ladder", TagSource::Ai),
            ("truck", TagSource::Ai),
        ]
    );

    // Everything is searchable, zero AI in the query path.
    assert_eq!(store.search("ladder", 10).unwrap(), vec![p]);
    assert_eq!(store.search("job-site", 10).unwrap(), vec![p]);

    // Scan bookkeeping: done at v1, stale at v2.
    assert!(store.photos_needing_objects(1, 10).unwrap().is_empty());
    assert_eq!(store.photos_needing_objects(2, 10).unwrap(), vec![p]);

    // A re-run replaces AI tags but never touches the user's.
    store
        .replace_ai_tags(p, 2, &[ai("excavator", 0.8)])
        .unwrap();
    let tags = store.tags_for(p).unwrap();
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[0].tag, "job-site");
    assert_eq!(tags[1].tag, "excavator");
    assert!(store.search("ladder", 10).unwrap().is_empty());

    // User tags are user-removable.
    store.remove_user_tag(p, "job-site").unwrap();
    assert_eq!(store.tags_for(p).unwrap().len(), 1);
    assert!(store.search("job-site", 10).unwrap().is_empty());
    assert!(store.add_user_tag(p, "  ").is_err());
}

#[test]
fn tag_counts_rank_by_reach() {
    let store = SqliteStore::open_in_memory().unwrap();
    let a = store.insert_photo(&photo(2, "/x/a.jpg")).unwrap();
    let b = store.insert_photo(&photo(3, "/x/b.jpg")).unwrap();
    store.replace_ai_tags(a, 1, &[ai("dog", 0.9)]).unwrap();
    store.replace_ai_tags(b, 1, &[ai("dog", 0.8)]).unwrap();
    store.add_user_tag(b, "dog").unwrap(); // same tag, both sources: one photo
    store.add_user_tag(a, "vacation").unwrap();

    let counts = store.tag_counts(10).unwrap();
    assert_eq!(counts[0].tag, "dog");
    assert_eq!(counts[0].photos, 2);
    assert_eq!(counts[1].tag, "vacation");
    assert_eq!(counts[1].photos, 1);
}
