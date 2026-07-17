//! BRAIN layer storage: entities + appearances, events, rollups, and rebuild.

use tessera_core::{
    BrainStore, ContentHash, EntityKind, EventKind, NewPhoto, PhotoStore, RollupScope, Timestamp,
};
use tessera_store::SqliteStore;

fn photo_at(seed: u8, path: &str, taken_ms: i64) -> NewPhoto {
    let mut p = NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg");
    p.taken_at = Some(Timestamp(taken_ms));
    p
}

#[test]
fn entities_events_and_rollups_roundtrip() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p1 = store.insert_photo(&photo_at(1, "/x/a.jpg", 2_000)).unwrap();
    let p2 = store.insert_photo(&photo_at(2, "/x/b.jpg", 1_000)).unwrap();

    // Entity + appearances, read back newest-capture-first.
    let place = store.put_entity(EntityKind::Place, "Fenton").unwrap();
    store.add_appearance(place, p1, 1.0).unwrap();
    store.add_appearance(place, p2, 1.0).unwrap();
    let entities = store.list_entities(Some(EntityKind::Place)).unwrap();
    assert_eq!(entities.len(), 1);
    assert_eq!(entities[0].label, "Fenton");
    assert!(store
        .list_entities(Some(EntityKind::Person))
        .unwrap()
        .is_empty());
    assert_eq!(store.entity_photos(place).unwrap(), vec![p1, p2]);

    // Event with members survives the JSON roundtrip; list is newest-first.
    let e1 = store
        .put_event(
            EventKind::Trip,
            "Trip to Nashville",
            Timestamp(1_000),
            Timestamp(5_000),
            Some("Nashville"),
            &[place],
        )
        .unwrap();
    store
        .put_event(
            EventKind::Gathering,
            "An afternoon in Fenton",
            Timestamp(9_000),
            Timestamp(9_500),
            Some("Fenton"),
            &[],
        )
        .unwrap();
    let events = store.list_events().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].title, "An afternoon in Fenton");
    let trip = store.get_event(e1).unwrap().unwrap();
    assert_eq!(trip.kind, EventKind::Trip);
    assert_eq!(trip.place.as_deref(), Some("Nashville"));
    assert_eq!(trip.member_entities, vec![place]);

    // Rollups upsert per (scope, key).
    store
        .put_rollup(RollupScope::Year, "2024", "first", "{}")
        .unwrap();
    store
        .put_rollup(RollupScope::Year, "2024", "second", r#"{"photos":2}"#)
        .unwrap();
    let r = store
        .get_rollup(RollupScope::Year, "2024")
        .unwrap()
        .unwrap();
    assert_eq!(r.summary_text, "second");
    assert_eq!(store.list_rollups(RollupScope::Year).unwrap().len(), 1);
    assert!(store
        .get_rollup(RollupScope::Month, "2024-01")
        .unwrap()
        .is_none());
}

#[test]
fn clear_brain_wipes_derived_rows() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p = store.insert_photo(&photo_at(3, "/x/c.jpg", 1_000)).unwrap();
    let ent = store.put_entity(EntityKind::Place, "Fenton").unwrap();
    store.add_appearance(ent, p, 1.0).unwrap();
    store
        .put_event(
            EventKind::Gathering,
            "t",
            Timestamp(1),
            Timestamp(2),
            None,
            &[],
        )
        .unwrap();
    store
        .put_rollup(RollupScope::Month, "2024-01", "s", "{}")
        .unwrap();

    store.clear_brain().unwrap();
    assert!(store.list_entities(None).unwrap().is_empty());
    assert!(store.list_events().unwrap().is_empty());
    assert!(store.list_rollups(RollupScope::Month).unwrap().is_empty());
    // The photo itself is untouched.
    assert!(store.get_photo(p).unwrap().is_some());
}

#[test]
fn corrections_survive_clear_brain() {
    let store = SqliteStore::open_in_memory().unwrap();
    store
        .record_correction(
            "place:Fenton",
            Some(r#"{"label":"Fenton"}"#),
            Some(r#"{"label":"Home"}"#),
            Some("owner"),
        )
        .unwrap();
    store
        .record_correction("event:123", None, Some(r#"{"title":"T"}"#), None)
        .unwrap();

    store.clear_brain().unwrap();

    // Prefix reads are oldest-first; the trail is intact after the wipe.
    let placed = store.corrections_for("place:").unwrap();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].target, "place:Fenton");
    assert_eq!(placed[0].user.as_deref(), Some("owner"));
    assert_eq!(store.list_corrections(10).unwrap().len(), 2);
    // list is newest-first.
    assert_eq!(store.list_corrections(10).unwrap()[0].target, "event:123");
}
