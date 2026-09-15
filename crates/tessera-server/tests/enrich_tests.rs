//! The enrichment scheduler's promise: a photo that just arrived becomes
//! findable while the slow pass is still working through the backlog.
//!
//! This is the property that a naive chain gets wrong, and it is invisible at
//! demo scale — a local VLM takes minutes per photo, so a thousand-photo
//! library is days of captioning. If that work blocks everything else, the
//! library is unusable for those days.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use image::DynamicImage;
use tessera_ai::{Captioner, Embedder, MockCaptioner, MockEmbedder, MockObjectDetector, OcrReader};
use tessera_core::{AppearanceStore, ContentHash, NewPhoto, PhotoId, PhotoStore};
use tessera_server::{AppState, MockOcrReader, ObjectDetector, ThumbnailCache};
use tessera_store::SqliteStore;

/// A captioner as slow as a real one, and loud about what it is doing.
struct SlowCaptioner {
    delay: Duration,
    captioned: Arc<AtomicU64>,
    inner: MockCaptioner,
}

impl Captioner for SlowCaptioner {
    fn model_id(&self) -> &str {
        self.inner.model_id()
    }

    fn pass_version(&self) -> i64 {
        self.inner.pass_version()
    }

    fn caption(&self, image: &DynamicImage) -> tessera_core::Result<String> {
        std::thread::sleep(self.delay);
        self.captioned.fetch_add(1, Ordering::Relaxed);
        self.inner.caption(image)
    }
}

fn photo_file(dir: &std::path::Path, name: &str, shade: u8) -> String {
    let path = dir.join(name);
    let mut img = image::RgbImage::new(64, 48);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([shade, (x * 3 % 255) as u8, (y * 5 % 255) as u8]);
    }
    img.save(&path).unwrap();
    path.to_string_lossy().to_string()
}

fn add(store: &SqliteStore, dir: &std::path::Path, seed: u8) -> PhotoId {
    let path = photo_file(dir, &format!("p{seed}.png"), seed.wrapping_mul(7));
    store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            path,
            "image/png",
        ))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_photo_overtakes_a_backlog_of_slow_captions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    // A backlog: twelve photos waiting on a captioner that takes a while.
    for seed in 1..=12u8 {
        add(&store, dir.path(), seed);
    }

    let captioned = Arc::new(AtomicU64::new(0));
    let state = AppState::new(
        store.clone(),
        ThumbnailCache::new(dir.path().join("thumbs"), 128),
        Arc::new(MockEmbedder::new()) as Arc<dyn Embedder + Send + Sync>,
        Arc::new(SlowCaptioner {
            delay: Duration::from_millis(400),
            captioned: captioned.clone(),
            inner: MockCaptioner::new(),
        }) as Arc<dyn Captioner + Send + Sync>,
        Arc::new(MockOcrReader::new()) as Arc<dyn OcrReader + Send + Sync>,
        Arc::new(MockObjectDetector::new()) as Arc<dyn ObjectDetector + Send + Sync>,
    );
    state.start_enrichment();

    // Let the worker clear the cheap passes and settle into captioning.
    let mut waited = 0;
    while captioned.load(Ordering::Relaxed) < 2 && waited < 100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        waited += 1;
    }
    assert!(
        captioned.load(Ordering::Relaxed) >= 2,
        "the slow pass should have started"
    );
    assert!(
        captioned.load(Ordering::Relaxed) < 12,
        "the backlog should not be finished yet"
    );

    // Now a photo arrives, the way one does when a folder is being watched.
    let newcomer = add(&store, dir.path(), 200);
    state.nudge_enrichment();

    // It becomes findable without waiting for the backlog: the cheap passes
    // are re-checked between captions, so it overtakes ten slow photos.
    let mut analyzed = false;
    for _ in 0..40 {
        if store.appearance_for(newcomer).unwrap().is_some() {
            analyzed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        analyzed,
        "a new photo waited on the caption backlog — captions done: {}",
        captioned.load(Ordering::Relaxed)
    );
    assert!(
        captioned.load(Ordering::Relaxed) < 12,
        "it should have overtaken the backlog, not waited it out"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_library_reports_what_it_is_still_waiting_on() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    for seed in 1..=5u8 {
        add(&store, dir.path(), seed);
    }

    let state = AppState::new(
        store,
        ThumbnailCache::new(dir.path().join("thumbs"), 128),
        Arc::new(MockEmbedder::new()) as Arc<dyn Embedder + Send + Sync>,
        Arc::new(MockCaptioner::new()) as Arc<dyn Captioner + Send + Sync>,
        Arc::new(MockOcrReader::new()) as Arc<dyn OcrReader + Send + Sync>,
        Arc::new(MockObjectDetector::new()) as Arc<dyn ObjectDetector + Send + Sync>,
    );

    // Before any work: everything is pending, and the count is honest rather
    // than a spinner that says "working".
    let before = tessera_server::enrichment_status(&state);
    assert_eq!(before["pending"]["captions"], 5);
    assert_eq!(before["pending"]["appearance"], 5);
    // Faces are off unless the owner opted in, so that pass has no backlog to
    // report — five photos across five live passes (Design Law 7).
    assert_eq!(before["pending"]["faces"], 0);
    assert_eq!(before["total_pending"].as_u64().unwrap(), 25);

    state.start_enrichment();
    let mut done = false;
    for _ in 0..100 {
        if tessera_server::enrichment_status(&state)["total_pending"] == 0 {
            done = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(done, "the worker should drain the library it was given");
}
