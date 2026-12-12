//! Ignored performance smoke test: query latency at 50k photos (in-memory).
//!
//! Run with:
//!   cargo test -p tessera-store --test perf_tests -- --ignored --nocapture

use std::time::Instant;

use tessera_core::{AppearanceStore, ContentHash, NewPhoto, Phash, PhotoStore, Timestamp};
use tessera_store::SqliteStore;

fn hash_of(i: u32) -> ContentHash {
    let mut bytes = [0u8; 32];
    bytes[..4].copy_from_slice(&i.to_le_bytes());
    ContentHash::from_bytes(bytes)
}

#[test]
#[ignore = "perf smoke; run with --ignored"]
fn query_latency_at_50k() {
    let store = SqliteStore::open_in_memory().unwrap();
    let n: u32 = 50_000;

    let t0 = Instant::now();
    for i in 0..n {
        let mut p = NewPhoto::new(
            hash_of(i),
            format!("/lib/{}/IMG_{i}.jpg", i % 500),
            "image/jpeg",
        );
        p.taken_at = Some(Timestamp(1_600_000_000_000 + i64::from(i) * 1000));
        p.phash = Some(Phash(u64::from(i).wrapping_mul(2_654_435_761)));
        store.insert_photo(&p).unwrap();
    }
    let ingest = t0.elapsed();

    let t = Instant::now();
    let hits = store.search("IMG", 200).unwrap();
    let search = t.elapsed();
    assert_eq!(hits.len(), 200);

    let t = Instant::now();
    let found = store.find_by_content_hash(&hash_of(n / 2)).unwrap();
    let dedup = t.elapsed();
    assert!(found.is_some());

    // The whole-library read the timeline used to do, for comparison.
    let t = Instant::now();
    let timeline = store.list_active_by_time().unwrap();
    let timeline_t = t.elapsed();
    assert_eq!(timeline.len(), n as usize);

    // What opening the app actually costs now: one page, newest first.
    let t = Instant::now();
    let first_page = store.timeline_page(None, 200).unwrap();
    let page_t = t.elapsed();
    assert_eq!(first_page.len(), 200);

    // And paging deep into the past costs the same: a keyset cursor does not
    // care how far in it is, which is the whole reason not to use OFFSET.
    let mut cursor = first_page.last().map(|p| (p.sort_key(), p.id));
    for _ in 0..50 {
        let page = store.timeline_page(cursor, 200).unwrap();
        cursor = page.last().map(|p| (p.sort_key(), p.id));
    }
    let t = Instant::now();
    let deep_page = store.timeline_page(cursor, 200).unwrap();
    let deep_t = t.elapsed();
    assert_eq!(deep_page.len(), 200);
    assert!(
        deep_t < timeline_t,
        "deep page {deep_t:?} should beat the full read {timeline_t:?}"
    );

    let t = Instant::now();
    let count = store.count().unwrap();
    let count_t = t.elapsed();
    assert_eq!(count, u64::from(n));

    // "On this day" matches every row's date: one day with nothing on it,
    // and the worst case, in which every photo was taken on 13 Sep 2020.
    let t = Instant::now();
    assert!(store.on_this_day(1, 1, 2030, 12).unwrap().is_empty());
    let otd_t = t.elapsed();
    let t = Instant::now();
    assert_eq!(store.on_this_day(9, 13, 2030, 12).unwrap().len(), 12);
    let otd_full_t = t.elapsed();

    println!("on this day: empty {otd_t:?}, all 50k on the day {otd_full_t:?}");
    println!(
        "50k rows — insert {ingest:?} | search {search:?} | dedup {dedup:?} | \
         whole-library read {timeline_t:?} | first page {page_t:?} | \
         page 51 {deep_t:?} | count {count_t:?}"
    );

    // Loose ceilings to catch pathological regressions (not micro-benchmarks).
    assert!(search.as_millis() < 500, "search too slow: {search:?}");
    assert!(dedup.as_millis() < 50, "dedup too slow: {dedup:?}");
    assert!(count_t.as_millis() < 200, "count too slow: {count_t:?}");
    assert!(
        otd_full_t.as_millis() < 1000,
        "on this day too slow: {otd_full_t:?}"
    );
}

#[test]
#[ignore = "perf smoke; run with --ignored"]
fn you_dashboard_at_50k() {
    use tessera_core::{ExifEntry, InsightStore, Location};
    let store = SqliteStore::open_in_memory().unwrap();
    let n: u32 = 50_000;
    let towns = ["Peoria", "Pekin", "Morton", "Lisbon", "Chicago", "Tokyo"];
    let phones = ["iPhone 8", "iPhone 11", "iPhone 13", "Pixel 7"];
    for i in 0..n {
        let mut p = NewPhoto::new(hash_of(i), format!("/lib/IMG_{i}.jpg"), "image/jpeg");
        // Ten years, about one photo every 1.75 hours.
        p.taken_at = Some(Timestamp(1_420_000_000_000 + i64::from(i) * 6_300_000));
        let id = store.insert_photo(&p).unwrap();
        let t = (i % 6) as usize;
        store
            .set_location(
                id,
                &Location {
                    lat: Some(40.0 + t as f64 + f64::from(i % 7) * 0.1),
                    lon: Some(-89.0 + t as f64 * 3.0),
                    place_name: Some(towns[t].into()),
                    country: Some("US".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .add_exif(
                id,
                &[
                    ExifEntry::new("Make", "\"Apple\""),
                    ExifEntry::new("Model", format!("\"{}\"", phones[(i / 12_500) as usize])),
                ],
            )
            .unwrap();
    }
    let t = Instant::now();
    let you = store.you_stats(10).unwrap();
    let took = t.elapsed();
    assert_eq!(you.photos, u64::from(n));
    assert_eq!(you.devices.len(), 4);
    assert!(you.months.len() >= 120);
    println!("you dashboard at 50k: {took:?}");
    assert!(took.as_millis() < 1500, "you dashboard too slow: {took:?}");
}

#[test]
#[ignore = "perf smoke; run with --ignored"]
fn person_scopes_at_50k() {
    use tessera_core::{FaceStore, NewFace, Scope, Selection, ShareStore};
    let store = SqliteStore::open_in_memory().unwrap();
    let n: u32 = 50_000;
    for i in 0..n {
        let p = NewPhoto::new(hash_of(i), format!("/lib/IMG_{i}.jpg"), "image/jpeg");
        let id = store.insert_photo(&p).unwrap();
        // Nine in ten scanned, one face each among twenty people.
        if i % 10 != 0 {
            store
                .put_faces(
                    id,
                    1,
                    &[NewFace {
                        bbox: "[0,0,40,40]".into(),
                        embedding: vec![1.0],
                    }],
                )
                .unwrap();
        }
    }
    for f in store.all_face_embeddings().unwrap() {
        store.assign_cluster(f.id, f.id.0 % 20 + 1).unwrap();
    }
    store.name_person(1, "Mom").unwrap();
    store.confirm_faces(1, None).unwrap();
    let key = store.named_people().unwrap()[0].key.clone();
    let mom = Selection {
        person: Some(key.clone()),
        ..Selection::default()
    };
    let all = Selection {
        folder: Some("/lib".into()),
        ..Selection::default()
    };

    let t = Instant::now();
    let taken = store
        .scope_photos(&Scope {
            include: vec![mom.clone()],
            exclude: vec![],
            ..Default::default()
        })
        .unwrap();
    let take_t = t.elapsed();
    let t = Instant::now();
    let left = store
        .scope_photos(&Scope {
            include: vec![all],
            exclude: vec![mom],
            ..Default::default()
        })
        .unwrap();
    let leave_t = t.elapsed();
    // A twentieth of the scanned photos are Mom's; the unscanned tenth is
    // held back by the exclusion.
    assert_eq!(taken.len(), 2_250);
    assert_eq!(left.len(), 50_000 - 5_000 - 2_250);
    println!("person scopes at 50k: taking Mom in {take_t:?}, the library less Mom {leave_t:?}");
    // Was 23 s each, written as a per-photo EXISTS.
    assert!(take_t.as_millis() < 200, "taking a person in: {take_t:?}");
    assert!(
        leave_t.as_millis() < 1000,
        "leaving a person out: {leave_t:?}"
    );
}

#[test]
#[ignore = "perf smoke; run with --ignored"]
fn redetection_at_50k() {
    use tessera_core::{FaceStore, NewFace, Pass, ProviderStore};
    let store = SqliteStore::open_in_memory().unwrap();
    store.adopt_provider(Pass::Faces, "detector-a").unwrap();
    let n: u32 = 50_000;
    let mut ids = Vec::new();
    for i in 0..n {
        let p = NewPhoto::new(hash_of(i), format!("/lib/IMG_{i}.jpg"), "image/jpeg");
        let id = store.insert_photo(&p).unwrap();
        // Two faces in every other photo, among forty people; ten named.
        let faces: Vec<NewFace> = if i % 2 == 0 {
            vec![
                NewFace {
                    bbox: "[100,100,40,40]".into(),
                    embedding: vec![1.0; 128],
                },
                NewFace {
                    bbox: "[300,100,40,40]".into(),
                    embedding: vec![1.0; 128],
                },
            ]
        } else {
            Vec::new()
        };
        store
            .put_faces_in(id, 1, Some((1000, 800)), &faces)
            .unwrap();
        ids.push(id);
    }
    for f in store.all_face_embeddings().unwrap() {
        store.assign_cluster(f.id, f.id.0 % 40 + 1).unwrap();
    }
    for c in 1..=10 {
        store.name_person(c, &format!("Person {c}")).unwrap();
    }

    let t = Instant::now();
    store.adopt_provider(Pass::Faces, "detector-b").unwrap();
    let reset_t = t.elapsed();
    let t = Instant::now();
    let batch = store.photos_needing_faces(1, 16).unwrap();
    let next_t = t.elapsed();
    assert_eq!(batch.len(), 16);
    let t = Instant::now();
    for id in &batch {
        store
            .put_faces_in(
                *id,
                1,
                Some((500, 400)),
                &[NewFace {
                    bbox: "[50,50,20,20]".into(),
                    embedding: vec![1.0; 128],
                }],
            )
            .unwrap();
    }
    let put_t = t.elapsed() / 16;
    let t = Instant::now();
    let earlier = store.earlier_faces(1).unwrap();
    let count_t = t.elapsed();
    eprintln!(
        "re-detection at {n}: reset {reset_t:?}, next batch {next_t:?}, \
         a photo {put_t:?}, counting earlier faces {count_t:?} ({earlier:?})"
    );
    assert!(reset_t.as_millis() < 2_000, "reset took {reset_t:?}");
    assert!(next_t.as_millis() < 200, "the next batch took {next_t:?}");
    assert!(put_t.as_millis() < 20, "a photo took {put_t:?}");
}

#[test]
#[ignore = "perf smoke; run with --ignored"]
fn suggestions_at_50k() {
    use tessera_core::{BrainStore, EventKind, FaceStore, NewFace, Timestamp};
    let store = SqliteStore::open_in_memory().unwrap();
    let n: u32 = 50_000;
    let start = Timestamp::from_civil(2010, 1, 1).unwrap().0;
    let step = (Timestamp::from_civil(2026, 1, 1).unwrap().0 - start) / i64::from(n);
    for i in 0..n {
        let mut p = NewPhoto::new(hash_of(i), format!("/lib/IMG_{i}.jpg"), "image/jpeg");
        p.taken_at = Some(Timestamp(start + i64::from(i) * step));
        let id = store.insert_photo(&p).unwrap();
        // Two faces in every third photo, among forty people.
        let faces: Vec<NewFace> = if i % 3 == 0 {
            vec![
                NewFace {
                    bbox: "[0,0,40,40]".into(),
                    embedding: vec![1.0],
                },
                NewFace {
                    bbox: "[60,0,40,40]".into(),
                    embedding: vec![1.0],
                },
            ]
        } else {
            Vec::new()
        };
        store.put_faces(id, 1, &faces).unwrap();
    }
    for f in store.all_face_embeddings().unwrap() {
        store
            .assign_cluster(f.id, (f.id.0 * 7919) % 40 + 1)
            .unwrap();
    }
    for c in 1..=20 {
        store.name_person(c, &format!("Person {c}")).unwrap();
    }
    for e in 0..200i64 {
        let t = start + e * 40 * step;
        store
            .put_event(
                EventKind::Trip,
                &format!("Trip {e}"),
                Timestamp(t),
                Timestamp(t + 30 * step),
                None,
                &[],
            )
            .unwrap();
    }
    let now = Timestamp::from_civil(2026, 11, 3).unwrap();
    let t = Instant::now();
    let found = tessera_core::suggest::suggestions(&store, now, true, 3).unwrap();
    let took = t.elapsed();
    let t = Instant::now();
    tessera_core::suggest::suggestions(&store, now, false, 3).unwrap();
    let occasions = t.elapsed();
    eprintln!(
        "suggestions at {n}: {took:?} ({} offered); occasions alone {occasions:?}",
        found.len()
    );
    assert_eq!(found.len(), 3);
    assert!(took.as_millis() < 500, "suggestions took {took:?}");
}
