//! What importing a real library costs, measured rather than guessed.
//!
//! Ignored by default: it needs a folder of real photos and takes minutes.
//!
//! ```sh
//! TESSERA_BENCH_DIR=/path/to/photos TESSERA_BENCH_LIMIT=2000 \
//!   cargo test --release -p tessera-index --test ingest_bench -- --ignored --nocapture
//! ```
use std::time::Instant;

use tessera_core::JobStore;
use tessera_index::{Indexer, ThumbnailCache};
use tessera_store::SqliteStore;

#[test]
#[ignore = "needs a real photo folder; run it by hand"]
fn ingest_throughput() {
    let dir = std::env::var("TESSERA_BENCH_DIR").expect("set TESSERA_BENCH_DIR");
    let limit: usize = std::env::var("TESSERA_BENCH_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000);

    let work = tempfile::tempdir().unwrap();
    let store = SqliteStore::open(work.path().join("bench.db")).unwrap();
    let thumbs = ThumbnailCache::new(work.path().join("thumbs"), 384);

    // Walk first and time it separately: finding the files is not importing
    // them, and on a big tree it is not free either.
    let t0 = Instant::now();
    let mut paths: Vec<String> = Vec::new();
    for entry in walkdir::WalkDir::new(&dir).into_iter().flatten() {
        if entry.file_type().is_file() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png"))
                .unwrap_or(false)
            {
                paths.push(p.to_string_lossy().into_owned());
                if paths.len() >= limit {
                    break;
                }
            }
        }
    }
    let walked = t0.elapsed();

    let bytes: u64 = paths
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();

    let indexer = Indexer::new(&store).with_thumbnails(thumbs);
    store.enqueue_batch("ingest", &paths).unwrap();

    let t1 = Instant::now();
    let stats = indexer.drain().unwrap();
    let took = t1.elapsed();

    let rate = stats.imported as f64 / took.as_secs_f64();
    println!(
        "\nwalked {} files in {:.1}s\n\
         imported {} ({} unreadable, {} duplicates) in {:.1}s\n\
         {:.1} photos/s · {:.0} ms/photo · {:.1} MB/s\n\
         extrapolated to 50,000 photos: {:.0} min",
        paths.len(),
        walked.as_secs_f64(),
        stats.imported,
        stats.unreadable,
        stats.skipped,
        took.as_secs_f64(),
        rate,
        took.as_secs_f64() * 1000.0 / stats.imported.max(1) as f64,
        bytes as f64 / 1e6 / took.as_secs_f64(),
        50_000.0 / rate / 60.0,
    );
}
