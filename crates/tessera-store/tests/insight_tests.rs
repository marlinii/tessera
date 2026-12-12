//! The "you" dashboard (§10.6): months, places, devices and travel, counted
//! over the photos the owner can see.

use tessera_core::{
    ContentHash, ExifEntry, InsightStore, Location, NewPhoto, PhotoStore, Timestamp, VaultStore,
};
use tessera_store::SqliteStore;

const DAY: i64 = 86_400_000;
/// 2024-01-01T12:00Z.
const JAN_2024: i64 = 1_704_110_400_000;

struct Shot {
    day: i64,
    place: Option<(&'static str, &'static str, f64, f64)>,
    camera: Option<(&'static str, &'static str)>,
}

fn add(store: &SqliteStore, seed: u8, shot: &Shot, vault: Option<tessera_core::VaultId>) {
    let mut p = NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        format!("/x/{seed}.jpg"),
        "image/jpeg",
    );
    p.taken_at = Some(Timestamp(JAN_2024 + shot.day * DAY));
    p.vault = vault;
    let id = store.insert_photo(&p).unwrap();
    if let Some((place, country, lat, lon)) = shot.place {
        store
            .set_location(
                id,
                &Location {
                    lat: Some(lat),
                    lon: Some(lon),
                    place_name: Some(place.into()),
                    country: Some(country.into()),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    if let Some((make, model)) = shot.camera {
        store
            .add_exif(
                id,
                &[
                    ExifEntry::new("Make", format!("\"{make}\"")),
                    ExifEntry::new("Model", format!("\"{model}\"")),
                ],
            )
            .unwrap();
    }
}

#[test]
fn the_dashboard_counts_months_places_devices_and_travel() {
    let store = SqliteStore::open_in_memory().unwrap();
    let home = Some(("Peoria", "US", 40.69, -89.59));
    let away = Some(("Lisbon", "PT", 38.72, -9.14));
    let phone = Some(("Apple", "iPhone 13"));
    let camera = Some(("Canon", "Canon EOS R5"));
    let shots = [
        // Peoria on three different days, Lisbon on one day three times.
        Shot {
            day: 0,
            place: home,
            camera: phone,
        },
        Shot {
            day: 10,
            place: home,
            camera: phone,
        },
        Shot {
            day: 40,
            place: home,
            camera: None,
        },
        Shot {
            day: 50,
            place: away,
            camera,
        },
        Shot {
            day: 50,
            place: away,
            camera,
        },
        Shot {
            day: 50,
            place: away,
            camera: phone,
        },
        Shot {
            day: 70,
            place: None,
            camera: None,
        },
    ];
    for (i, shot) in shots.iter().enumerate() {
        add(&store, i as u8 + 1, shot, None);
    }
    // A photo in a locked vault counts for nothing.
    let vault = store.create_vault("Private").unwrap();
    add(
        &store,
        99,
        &Shot {
            day: 5,
            place: away,
            camera,
        },
        Some(vault),
    );

    let you = store.you_stats(10).unwrap();
    assert_eq!(you.photos, 7);
    assert_eq!(you.dated, 7);
    assert_eq!(you.placed, 6);
    assert_eq!(you.first, Some(Timestamp(JAN_2024)));

    let months: Vec<(&str, u64)> = you
        .months
        .iter()
        .map(|m| (m.month.as_str(), m.photos))
        .collect();
    assert_eq!(months, vec![("2024-01", 2), ("2024-02", 4), ("2024-03", 1)]);

    // Returned to most, not photographed most: three days beat three photos
    // on one afternoon.
    let places: Vec<(&str, u64, u64)> = you
        .places
        .iter()
        .map(|p| (p.place.as_str(), p.days, p.photos))
        .collect();
    assert_eq!(places, vec![("Peoria", 3, 3), ("Lisbon", 1, 3)]);
    assert_eq!(you.countries.len(), 2);

    let devices: Vec<(&str, u64)> = you
        .devices
        .iter()
        .map(|d| (d.name.as_str(), d.photos))
        .collect();
    assert_eq!(devices, vec![("Apple iPhone 13", 3), ("Canon EOS R5", 2)]);
    assert_eq!(you.devices[0].first, Some(Timestamp(JAN_2024)));
    assert_eq!(you.devices[0].last, Some(Timestamp(JAN_2024 + 50 * DAY)));

    // Two cells, a quarter degree each.
    assert_eq!(you.travel.len(), 2);
    assert_eq!(you.travel[0].photos, 3);
    assert!((you.travel.iter().find(|b| b.lon < -50.0).unwrap().lat - 40.75).abs() < 1e-9);

    // Opened, the vault's photo is the owner's again.
    store.unlock_vault(vault).unwrap();
    assert_eq!(store.you_stats(10).unwrap().photos, 8);

    // An empty library is an empty dashboard, not an error.
    let empty = SqliteStore::open_in_memory()
        .unwrap()
        .you_stats(10)
        .unwrap();
    assert_eq!(empty.photos, 0);
    assert!(empty.months.is_empty() && empty.first.is_none());
}
