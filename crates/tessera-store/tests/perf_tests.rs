//! Ignored performance smoke test: query latency at 50k photos (in-memory).
//!
//! Run with:
//!   cargo test -p tessera-store --test perf_tests -- --ignored --nocapture

use std::time::Instant;

use tessera_core::{ContentHash, NewPhoto, Phash, PhotoStore, Timestamp};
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

    let t = Instant::now();
    let timeline = store.list_active_by_time().unwrap();
    let timeline_t = t.elapsed();
    assert_eq!(timeline.len(), n as usize);

    let t = Instant::now();
    let count = store.count().unwrap();
    let count_t = t.elapsed();
    assert_eq!(count, u64::from(n));

    println!(
        "50k rows — insert {ingest:?} | search {search:?} | dedup {dedup:?} | \
         timeline {timeline_t:?} | count {count_t:?}"
    );

    // Loose ceilings to catch pathological regressions (not micro-benchmarks).
    assert!(search.as_millis() < 500, "search too slow: {search:?}");
    assert!(dedup.as_millis() < 50, "dedup too slow: {dedup:?}");
    assert!(count_t.as_millis() < 200, "count too slow: {count_t:?}");
}
