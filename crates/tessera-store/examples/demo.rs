//! A tiny end-to-end demo of the Sprint 1 core.
//!
//! Run with: `cargo run -p tessera-store --example demo`

use tessera_core::{ContentHash, ExifEntry, Location, NewPhoto, Phash, PhotoStore};
use tessera_store::SqliteStore;

fn main() -> tessera_core::Result<()> {
    let store = SqliteStore::open_in_memory()?;

    let mut photo = NewPhoto::new(
        ContentHash::from_bytes([1u8; 32]),
        "/home/marlin/Photos/2024/beach_sunset.jpg",
        "image/jpeg",
    );
    photo.phash = Some(Phash(0x00FF_00FF_00FF_00FF));
    let id = store.insert_photo(&photo)?;
    store.set_location(
        id,
        &Location {
            place_name: Some("Santa Monica".into()),
            country: Some("USA".into()),
            ..Default::default()
        },
    )?;
    store.add_exif(id, &[ExifEntry::new("Make", "Canon")])?;

    println!("inserted photo {id}");
    println!("library holds {} photo(s)", store.count()?);
    for term in ["beach", "Monica", "Canon", "helicopter"] {
        println!("  search {term:>10?} -> {:?}", store.search(term, 10)?);
    }

    // A near-duplicate (2 bits flipped) is found within a distance-4 threshold.
    let mut similar = NewPhoto::new(
        ContentHash::from_bytes([2u8; 32]),
        "/home/marlin/Photos/2024/beach_sunset_edit.jpg",
        "image/jpeg",
    );
    similar.phash = Some(Phash(0x00FF_00FF_00FF_00FD));
    store.insert_photo(&similar)?;
    let near = store.find_near_duplicates(Phash(0x00FF_00FF_00FF_00FF), 4)?;
    println!(
        "near-duplicates of the original: {:?}",
        near.iter()
            .map(|n| (n.photo.id.0, n.distance))
            .collect::<Vec<_>>()
    );

    Ok(())
}
