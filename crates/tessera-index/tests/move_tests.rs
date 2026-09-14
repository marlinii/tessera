//! A photo's file moving on disk is one photo that moved — not a deletion and
//! a stranger. This is what keeps a library from growing ghosts and twins when
//! the owner reorganizes their folders.

use std::path::Path;

use tessera_core::{PhotoStatus, PhotoStore};
use tessera_index::{Indexer, Outcome};
use tessera_store::SqliteStore;

fn write_photo(path: &Path, shade: u8) {
    let mut img = image::RgbImage::new(48, 32);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([shade, (x % 255) as u8, (y % 255) as u8]);
    }
    img.save(path).unwrap();
}

#[test]
fn a_moved_file_is_followed_not_re_imported() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let indexer = Indexer::new(&store);

    let first = dir.path().join("holiday.png");
    write_photo(&first, 40);
    let Outcome::Imported(id) = indexer.ingest_file(&first).unwrap() else {
        panic!("first ingest should import");
    };

    // The owner reorganizes: same bytes, new home, old path gone.
    let second = dir.path().join("2025").join("holiday.png");
    std::fs::create_dir_all(second.parent().unwrap()).unwrap();
    std::fs::rename(&first, &second).unwrap();

    assert_eq!(indexer.ingest_file(&second).unwrap(), Outcome::Moved(id));
    assert_eq!(store.count().unwrap(), 1, "a move must not create a twin");

    let photo = store.get_photo(id).unwrap().unwrap();
    assert_eq!(photo.file_path, second.to_string_lossy());
    assert_eq!(photo.status, PhotoStatus::Active);
    // The new name is searchable and the old one is not.
    assert_eq!(store.search("2025", 10).unwrap(), vec![id]);

    // A genuine duplicate — same bytes, both files present — is still skipped.
    let copy = dir.path().join("copy.png");
    std::fs::copy(&second, &copy).unwrap();
    assert_eq!(
        indexer.ingest_file(&copy).unwrap(),
        Outcome::SkippedDuplicate
    );
    assert_eq!(store.count().unwrap(), 1);
    // …and the photo still points at the file that is actually there.
    assert_eq!(
        store.get_photo(id).unwrap().unwrap().file_path,
        second.to_string_lossy()
    );
}

#[test]
fn a_missing_file_keeps_its_photo() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open_in_memory().unwrap();
    let path = dir.path().join("gone.png");
    write_photo(&path, 90);
    let Outcome::Imported(id) = Indexer::new(&store).ingest_file(&path).unwrap() else {
        panic!("expected an import");
    };

    // An unplugged drive and a deletion look identical from here, so the row
    // stays and only its status changes.
    std::fs::remove_file(&path).unwrap();
    let found = store
        .find_by_path(&path.to_string_lossy())
        .unwrap()
        .unwrap();
    store.set_status(found.id, PhotoStatus::Missing).unwrap();

    let photo = store.get_photo(id).unwrap().unwrap();
    assert_eq!(photo.status, PhotoStatus::Missing);
    assert_eq!(store.count().unwrap(), 1);
    // Missing photos drop out of the views that mean "photos you have".
    assert!(store.list_active().unwrap().is_empty());
}
