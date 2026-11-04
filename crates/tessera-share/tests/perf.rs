//! Ignored performance smoke test: what a share of a whole large library
//! costs to count — the Sharing screen does it for every live share, and
//! the preview each time the owner pauses typing.
//!
//!   cargo test --release -p tessera-share --test perf -- --ignored --nocapture

use std::time::Instant;

use tessera_core::{ContentHash, Location, NewPhoto, PhotoStore, Scope, Selection, Timestamp};
use tessera_share::policy::{holds, holds_and_sealed, Reach};
use tessera_store::SqliteStore;

#[test]
#[ignore = "perf smoke; run with --ignored"]
fn counting_a_50k_scope() {
    let store = SqliteStore::open_in_memory().unwrap();
    for i in 0..50_000u32 {
        let mut bytes = [0u8; 32];
        bytes[..4].copy_from_slice(&i.to_le_bytes());
        let mut p = NewPhoto::new(
            ContentHash::from_bytes(bytes),
            format!("/lib/{}/IMG_{i}.jpg", i % 500),
            "image/jpeg",
        );
        p.taken_at = Some(Timestamp(1_600_000_000_000 + i64::from(i) * 1000));
        let id = store.insert_photo(&p).unwrap();
        store
            .set_location(
                id,
                &Location {
                    place_name: Some("Belleville".into()),
                    admin_area: Some("Illinois".into()),
                    ..Location::default()
                },
            )
            .unwrap();
    }
    let scope = Scope {
        include: vec![Selection {
            place: Some("Illinois".into()),
            ..Selection::default()
        }],
        exclude: vec![],
        ..Default::default()
    };
    let t = Instant::now();
    let held = holds(&store, &scope, Reach::Live).unwrap();
    let once = t.elapsed();
    let t = Instant::now();
    let (_, sealed) = holds_and_sealed(&store, &scope).unwrap();
    let with_sealed = t.elapsed();
    assert_eq!((held.len(), sealed), (50_000, 0));
    eprintln!("holds: {once:?}; holds_and_sealed: {with_sealed:?}");
}
