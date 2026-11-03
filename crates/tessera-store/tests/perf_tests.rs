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

    // And paging deep into the past costs the same — a keyset cursor does not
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
    // and the worst case — every photo here was taken on 13 Sep 2020.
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
