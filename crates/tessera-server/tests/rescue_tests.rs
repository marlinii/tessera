//! Rescued from screenshots (spec §10.4) through the owner's API: a
//! screenshot of a chat with a photo in it is offered, shown as the photo
//! alone, kept as a photo of its own — and the keeping undone; another is
//! turned down, and that undone too.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use image::{Rgb, RgbImage};
use serde_json::Value;
use tower::ServiceExt;

use tessera_ai::{AppearanceIndex, PixelAnalyzer};
use tessera_core::{BrainStore, PhotoId, PhotoStatus, PhotoStore, Timestamp};
use tessera_index::{Indexer, Outcome};
use tessera_server::{
    app, AppState, MockCaptioner, MockEmbedder, MockObjectDetector, MockOcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

/// Something like a photograph: light, shapes, grain.
fn photograph(w: u32, h: u32, seed: u32) -> RgbImage {
    let mut s = seed.wrapping_mul(2_654_435_761) | 1;
    RgbImage::from_fn(w, h, |x, y| {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        let n = (s % 23) as i32 - 11;
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let c = |v: f32| (v as i32 + n).clamp(0, 255) as u8;
        Rgb([
            c(90.0 + 120.0 * fx + 30.0 * (fy * 9.0).sin()),
            c(70.0 + 100.0 * fy + 40.0 * (fx * 7.0).cos()),
            c(150.0 - 80.0 * fy + 25.0 * ((fx + fy) * 11.0).sin()),
        ])
    })
}

/// A phone's chat: a status bar, flat bubbles of glyphs, and — when given —
/// a photo someone sent.
fn chat(photo: Option<&RgbImage>) -> RgbImage {
    let (w, h) = (1170, 2532);
    let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
    let fill = |img: &mut RgbImage, x: u32, y: u32, fw: u32, fh: u32, c: [u8; 3]| {
        for yy in y..(y + fh).min(h) {
            for xx in x..(x + fw).min(w) {
                img.put_pixel(xx, yy, Rgb(c));
            }
        }
    };
    fill(&mut img, 0, 0, w, 120, [246, 246, 246]);
    for (i, y) in [300u32, 520, 2000, 2240].iter().enumerate() {
        let x = if i % 2 == 0 { 60 } else { 420 };
        fill(&mut img, x, *y, 690, 160, [233, 233, 235]);
        for gx in (x + 20..x + 670).step_by(9) {
            if gx % 5 != 0 {
                fill(&mut img, gx, y + 50, 5, 24, [30, 30, 30]);
                fill(&mut img, gx, y + 95, 5, 24, [30, 30, 30]);
            }
        }
    }
    if let Some(p) = photo {
        for (px, py, c) in p.enumerate_pixels() {
            img.put_pixel(380 + px, 800 + py, *c);
        }
    }
    img
}

struct Library {
    router: Router,
    state: AppState,
    dir: tempfile::TempDir,
}

fn library() -> Library {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let state = AppState::new(
        store,
        ThumbnailCache::new(dir.path().join("thumbs"), 384),
        Arc::new(MockEmbedder::new()),
        Arc::new(MockCaptioner::new()),
        Arc::new(MockOcrReader::new()),
        Arc::new(MockObjectDetector::new()),
    )
    .with_rescued(dir.path().join("rescued"));
    Library {
        router: app(state.clone()),
        state,
        dir,
    }
}

fn screenshot(l: &Library, name: &str, img: &RgbImage, at: i64) -> PhotoId {
    let path = l.dir.path().join(name);
    img.save(&path).unwrap();
    let Outcome::Imported(id) = Indexer::new(l.state.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("{name} imports");
    };
    l.state.store.set_taken_at(id, Some(Timestamp(at))).unwrap();
    id
}

async fn call(l: &Library, method: &str, uri: &str) -> (StatusCode, Value, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(if method == "POST" { "{}" } else { "" }))
        .unwrap();
    let resp = l.router.clone().oneshot(request).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        bytes,
    )
}

#[tokio::test]
async fn a_photo_in_a_screenshot_is_offered_kept_and_given_back() {
    let l = library();
    let store = l.state.store.as_ref();
    let sent = photograph(700, 900, 7);
    let with_photo = screenshot(&l, "IMG_0101.PNG", &chat(Some(&sent)), 1_700_000_000_000);
    let talk_only = screenshot(&l, "IMG_0102.PNG", &chat(None), 1_700_000_100_000);
    let another = screenshot(
        &l,
        "IMG_0103.PNG",
        &chat(Some(&photograph(700, 900, 8))),
        1_700_000_200_000,
    );
    let report = AppearanceIndex::new(&PixelAnalyzer::new(), store)
        .index_pending(64)
        .unwrap();
    assert_eq!(report.screenshots, 3);
    assert_eq!(report.rescuable, 2);

    // Offered: the two with a photo, newest first; not the conversation.
    let (_, listed, _) = call(&l, "GET", "/api/rescued").await;
    assert_eq!(listed["total"], 2);
    let ids: Vec<i64> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["screenshot"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![another.0, with_photo.0]);
    assert!(!ids.contains(&talk_only.0));

    // The preview is the photo alone, not the chat around it.
    let (status, _, jpeg) =
        call(&l, "GET", &format!("/api/rescued/{}/preview", with_photo.0)).await;
    assert_eq!(status, StatusCode::OK);
    let shown = image::load_from_memory(&jpeg).unwrap();
    let ratio = shown.width() as f32 / shown.height() as f32;
    assert!(
        (ratio - 700.0 / 900.0).abs() < 0.02,
        "the photo's shape: {ratio}"
    );

    // Keep it: a photo of its own, exactly the photo, dated when the
    // screenshot was taken, remembered as rescued from it.
    let (status, kept, _) = call(&l, "POST", &format!("/api/rescued/{}", with_photo.0)).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    let photo = PhotoId(kept["photo"].as_i64().unwrap());
    let record = store.get_photo(photo).unwrap().unwrap();
    assert_eq!((record.width, record.height), (Some(700), Some(900)));
    assert_eq!(record.taken_at, Some(Timestamp(1_700_000_000_000)));
    assert!(record.file_path.contains("rescued"), "{}", record.file_path);
    use tessera_core::RescueStore;
    assert_eq!(store.rescued_from(photo).unwrap(), Some(with_photo));
    // Asking again keeps nothing twice.
    let (_, again, _) = call(&l, "POST", &format!("/api/rescued/{}", with_photo.0)).await;
    assert_eq!(again["photo"], photo.0);
    let (_, listed, _) = call(&l, "GET", "/api/rescued").await;
    assert_eq!(listed["total"], 1);

    // Not a photo: no longer offered.
    let (status, _, _) = call(&l, "DELETE", &format!("/api/rescued/{}", another.0)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed, _) = call(&l, "GET", "/api/rescued").await;
    assert_eq!(listed["total"], 0);
    // A screenshot with no photo cannot be turned down, or kept.
    let (status, _, _) = call(&l, "DELETE", &format!("/api/rescued/{}", talk_only.0)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = call(&l, "POST", &format!("/api/rescued/{}", talk_only.0)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Both are corrections, and both undo: the kept photo goes to the
    // trash and its screenshot is offered again; the other is offered too.
    let rescues = store.corrections_for("rescue:").unwrap();
    assert_eq!(rescues.len(), 2);
    for c in rescues {
        let (status, _, _) = call(&l, "DELETE", &format!("/api/corrections/{}", c.id)).await;
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(
        store.get_photo(photo).unwrap().unwrap().status,
        PhotoStatus::Trashed
    );
    let (_, listed, _) = call(&l, "GET", "/api/rescued").await;
    assert_eq!(listed["total"], 2);
}
