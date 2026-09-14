//! The timeline: what the owner sees when they open the app.
//!
//! Two properties matter more than they sound. It must start at *now* —
//! a library bigger than one page that shows its oldest photos is showing the
//! wrong end of someone's life. And it must show photos with no capture date:
//! scans, screenshots, downloads and anything whose EXIF was stripped are
//! still the owner's photos, and a timeline that silently omits them is
//! lying about what the library holds.

use tessera_core::{ContentHash, NewPhoto, PhotoId, PhotoStore, Timestamp};
use tessera_store::SqliteStore;

const DAY: i64 = 86_400_000;

fn photo(seed: u8, path: &str, taken: Option<i64>) -> NewPhoto {
    let mut p = NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg");
    p.taken_at = taken.map(Timestamp);
    // Imported over time as well, so the undated ones have an order of their own.
    p.imported_at = Some(Timestamp(1_700_000_000_000 + i64::from(seed) * DAY));
    p
}

#[test]
fn the_timeline_starts_at_now_and_pages_backwards() {
    let store = SqliteStore::open_in_memory().unwrap();
    let base = 1_740_787_200_000;
    let mut ids = Vec::new();
    for i in 0..5u8 {
        ids.push(
            store
                .insert_photo(&photo(
                    i + 1,
                    &format!("/lib/{i}.jpg"),
                    Some(base + i64::from(i) * DAY),
                ))
                .unwrap(),
        );
    }
    let newest = *ids.last().unwrap();

    // First page: the most recent photos, newest first.
    let page = store.timeline_page(None, 2).unwrap();
    let got: Vec<PhotoId> = page.iter().map(|p| p.id).collect();
    assert_eq!(got, vec![newest, ids[3]], "the timeline must start at now");

    // Paging backwards walks into the past without repeating or skipping.
    let cursor = page.last().map(|p| (p.sort_key(), p.id)).unwrap();
    let page2 = store.timeline_page(Some(cursor), 2).unwrap();
    let got: Vec<PhotoId> = page2.iter().map(|p| p.id).collect();
    assert_eq!(got, vec![ids[2], ids[1]]);

    let cursor = page2.last().map(|p| (p.sort_key(), p.id)).unwrap();
    let page3 = store.timeline_page(Some(cursor), 2).unwrap();
    assert_eq!(page3.len(), 1);
    assert_eq!(page3[0].id, ids[0]);

    // And the end is the end.
    let cursor = page3.last().map(|p| (p.sort_key(), p.id)).unwrap();
    assert!(store.timeline_page(Some(cursor), 2).unwrap().is_empty());
}

#[test]
fn photos_without_a_capture_date_are_still_in_the_timeline() {
    let store = SqliteStore::open_in_memory().unwrap();
    let dated = store
        .insert_photo(&photo(1, "/lib/dated.jpg", Some(1_600_000_000_000)))
        .unwrap();
    let undated = store
        .insert_photo(&photo(9, "/lib/scan.png", None))
        .unwrap();

    let page = store.timeline_page(None, 10).unwrap();
    let ids: Vec<PhotoId> = page.iter().map(|p| p.id).collect();
    assert!(
        ids.contains(&undated),
        "a photo with no EXIF date is still a photo"
    );
    assert!(ids.contains(&dated));
    // With no capture time, when it arrived is the honest stand-in, and the
    // undated one here arrived long after the dated one was taken.
    assert_eq!(ids.first(), Some(&undated));
}

#[test]
fn photos_at_the_same_instant_page_without_repeating() {
    let store = SqliteStore::open_in_memory().unwrap();
    let same = 1_740_787_200_000;
    let ids: Vec<PhotoId> = (0..4u8)
        .map(|i| {
            store
                .insert_photo(&photo(i + 1, &format!("/burst/{i}.jpg"), Some(same)))
                .unwrap()
        })
        .collect();

    // A burst shares one timestamp; the cursor has to break the tie by id or
    // pages overlap and photos vanish between them.
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = store.timeline_page(cursor, 2).unwrap();
        if page.is_empty() {
            break;
        }
        cursor = page.last().map(|p| (p.sort_key(), p.id));
        seen.extend(page.into_iter().map(|p| p.id));
    }
    let mut expected = ids;
    expected.reverse();
    assert_eq!(seen, expected);
}
