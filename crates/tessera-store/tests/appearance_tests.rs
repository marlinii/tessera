//! Appearance storage: round-trip, pass-version staleness, highlights,
//! palette/kind counts, and FTS folding of colors and kinds.

use tessera_core::{
    Appearance, AppearanceStore, ContentHash, MediaKind, NewAppearance, NewPhoto, PhotoStore,
    Swatch, TagStore, VaultStore,
};
use tessera_store::SqliteStore;

fn photo(seed: u8, path: &str) -> NewPhoto {
    NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg")
}

fn swatch(name: &str, hex: &str, fraction: f32) -> Swatch {
    Swatch {
        name: name.to_string(),
        hex: hex.to_string(),
        fraction,
    }
}

fn appearance(kind: MediaKind, aesthetic: f32, colors: Vec<Swatch>) -> NewAppearance {
    NewAppearance {
        kind,
        sharpness: 0.5,
        exposure: 0.6,
        colorfulness: 0.4,
        aesthetic,
        colors,
    }
}

#[test]
fn round_trip_and_pass_version_staleness() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p = store.insert_photo(&photo(1, "/x/truck.jpg")).unwrap();

    assert_eq!(store.photos_needing_appearance(1, 10).unwrap(), vec![p]);
    store
        .put_appearance(
            p,
            1,
            &appearance(
                MediaKind::Photo,
                0.8,
                vec![
                    swatch("Red", "#dc1e1e", 0.6),
                    swatch("gray", "#808080", 0.2),
                ],
            ),
        )
        .unwrap();

    let got: Appearance = store.appearance_for(p).unwrap().unwrap();
    assert_eq!(got.photo_id, p);
    assert_eq!(got.kind, MediaKind::Photo);
    assert!((got.aesthetic - 0.8).abs() < 1e-6);
    // Largest share first, names normalized lowercase.
    let names: Vec<&str> = got.colors.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["red", "gray"]);
    assert_eq!(got.colors[0].hex, "#dc1e1e");

    // Done at v1, stale at v2 — a better analyzer re-runs with no re-ingest.
    assert!(store.photos_needing_appearance(1, 10).unwrap().is_empty());
    assert_eq!(store.photos_needing_appearance(2, 10).unwrap(), vec![p]);

    // Re-analysis replaces the palette wholesale rather than accumulating.
    store
        .put_appearance(
            p,
            2,
            &appearance(MediaKind::Photo, 0.9, vec![swatch("blue", "#2846d2", 0.9)]),
        )
        .unwrap();
    let got = store.appearance_for(p).unwrap().unwrap();
    let names: Vec<&str> = got.colors.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["blue"]);

    assert!(store
        .appearance_for(tessera_core::PhotoId(999))
        .unwrap()
        .is_none());
}

#[test]
fn colors_and_non_photo_kinds_are_searchable() {
    let store = SqliteStore::open_in_memory().unwrap();
    let truck = store.insert_photo(&photo(1, "/x/a.jpg")).unwrap();
    let shot = store.insert_photo(&photo(2, "/x/b.jpg")).unwrap();

    store
        .put_appearance(
            truck,
            1,
            &appearance(MediaKind::Photo, 0.7, vec![swatch("red", "#dc1e1e", 0.7)]),
        )
        .unwrap();
    store
        .put_appearance(
            shot,
            1,
            &appearance(
                MediaKind::Screenshot,
                0.3,
                vec![swatch("white", "#f5f5f7", 0.8)],
            ),
        )
        .unwrap();

    // Color names and the synthetic kinds fold into FTS — zero AI at query time.
    assert_eq!(store.search("red", 10).unwrap(), vec![truck]);
    assert_eq!(store.search("screenshot", 10).unwrap(), vec![shot]);
    // …but "photo" is not indexed: it would match every photograph.
    assert!(store.search("photo", 10).unwrap().is_empty());

    // Facts from other passes survive an appearance re-index.
    store.add_user_tag(truck, "job-site").unwrap();
    store
        .put_appearance(
            truck,
            2,
            &appearance(MediaKind::Photo, 0.7, vec![swatch("blue", "#2846d2", 0.7)]),
        )
        .unwrap();
    assert_eq!(store.search("job-site", 10).unwrap(), vec![truck]);
    assert_eq!(store.search("blue", 10).unwrap(), vec![truck]);
    assert!(store.search("red", 10).unwrap().is_empty());
}

#[test]
fn highlights_are_photographs_only_and_respect_the_vault() {
    let store = SqliteStore::open_in_memory().unwrap();
    let best = store.insert_photo(&photo(1, "/x/best.jpg")).unwrap();
    let ok = store.insert_photo(&photo(2, "/x/ok.jpg")).unwrap();
    let shot = store.insert_photo(&photo(3, "/x/shot.png")).unwrap();
    let doc = store.insert_photo(&photo(4, "/x/doc.png")).unwrap();
    let secret = store.insert_photo(&photo(5, "/x/secret.jpg")).unwrap();

    store
        .put_appearance(best, 1, &appearance(MediaKind::Photo, 0.9, vec![]))
        .unwrap();
    store
        .put_appearance(ok, 1, &appearance(MediaKind::Photo, 0.5, vec![]))
        .unwrap();
    // Synthetic images can score well and still never headline a reel.
    store
        .put_appearance(shot, 1, &appearance(MediaKind::Screenshot, 0.99, vec![]))
        .unwrap();
    store
        .put_appearance(doc, 1, &appearance(MediaKind::Document, 0.98, vec![]))
        .unwrap();
    store
        .put_appearance(secret, 1, &appearance(MediaKind::Photo, 0.95, vec![]))
        .unwrap();
    let away = store.create_vault("Private").unwrap();
    store.put_in_vault(secret, Some(away)).unwrap();

    assert_eq!(store.best_photos(10).unwrap(), vec![best, ok]);
    assert_eq!(store.best_photos(1).unwrap(), vec![best]);
}

#[test]
fn palette_and_kind_counts_exclude_the_vault() {
    let store = SqliteStore::open_in_memory().unwrap();
    let a = store.insert_photo(&photo(1, "/x/a.jpg")).unwrap();
    let b = store.insert_photo(&photo(2, "/x/b.jpg")).unwrap();
    let hidden = store.insert_photo(&photo(3, "/x/h.jpg")).unwrap();

    store
        .put_appearance(
            a,
            1,
            &appearance(
                MediaKind::Photo,
                0.7,
                vec![
                    swatch("green", "#2fb43c", 0.5),
                    swatch("blue", "#2846d2", 0.2),
                ],
            ),
        )
        .unwrap();
    store
        .put_appearance(
            b,
            1,
            &appearance(
                MediaKind::Screenshot,
                0.4,
                vec![swatch("green", "#1f7a2a", 0.9)],
            ),
        )
        .unwrap();
    store
        .put_appearance(
            hidden,
            1,
            &appearance(MediaKind::Photo, 0.8, vec![swatch("red", "#dc1e1e", 0.9)]),
        )
        .unwrap();
    let away = store.create_vault("Private").unwrap();
    store.put_in_vault(hidden, Some(away)).unwrap();

    let colors = store.color_counts(10).unwrap();
    let view: Vec<(&str, u64)> = colors.iter().map(|c| (c.name.as_str(), c.photos)).collect();
    assert_eq!(view, vec![("green", 2), ("blue", 1)]);
    // The representative hex comes from the photo where the color covers most.
    assert_eq!(colors[0].hex, "#1f7a2a");

    let kinds = store.kind_counts().unwrap();
    let view: Vec<(MediaKind, u64)> = kinds.iter().map(|k| (k.kind, k.photos)).collect();
    assert_eq!(
        view,
        vec![(MediaKind::Photo, 1), (MediaKind::Screenshot, 1)]
    );
}

#[test]
fn derivation_records_where_a_made_image_came_from() {
    use tessera_core::EditStore;

    let store = SqliteStore::open_in_memory().unwrap();
    let original = store.insert_photo(&photo(1, "/x/mom.jpg")).unwrap();
    let edited = store
        .insert_photo(&photo(2, "/x/mom (edited).jpg"))
        .unwrap();
    let edited_again = store
        .insert_photo(&photo(3, "/x/mom (edited 2).jpg"))
        .unwrap();

    assert!(store.derivation_of(edited).unwrap().is_none());
    store
        .record_derivation(edited, original, r#"[{"op":"caption"}]"#, "claude")
        .unwrap();
    store
        .record_derivation(edited_again, original, r#"[{"op":"caption"}]"#, "owner")
        .unwrap();

    let d = store.derivation_of(edited).unwrap().unwrap();
    assert_eq!(d.source_id, original);
    assert_eq!(d.created_by, "claude");
    // The original knows everything made from it.
    let made = store.derivatives_of(original).unwrap();
    assert_eq!(made.len(), 2);
    assert!(store.derivatives_of(edited).unwrap().is_empty());

    // A photo cannot claim to be its own source.
    assert!(store
        .record_derivation(edited, edited, "[]", "owner")
        .is_err());
}

/// A photo taken at `y-m-d 12:00` by the camera's clock.
fn taken(store: &SqliteStore, seed: u8, y: i64, m: i64, d: i64) -> tessera_core::PhotoId {
    let noon = tessera_core::Timestamp::from_civil(y, m as u32, d as u32)
        .unwrap()
        .0
        + 12 * 3_600_000;
    let mut p = photo(seed, &format!("/lib/{seed}.jpg"));
    p.taken_at = Some(tessera_core::Timestamp(noon));
    store.insert_photo(&p).unwrap()
}

#[test]
fn on_this_day_is_earlier_years_best_first_with_one_frame_a_burst() {
    let store = SqliteStore::open_in_memory().unwrap();
    let dull = taken(&store, 1, 2023, 10, 14);
    let fine = taken(&store, 2, 2023, 10, 14);
    let older = taken(&store, 3, 2019, 10, 14);
    let unscored = taken(&store, 4, 2021, 10, 14);
    let _other_day = taken(&store, 5, 2023, 10, 15);
    let _this_year = taken(&store, 6, 2026, 10, 14);
    let receipt = taken(&store, 7, 2022, 10, 14);
    let passport = taken(&store, 8, 2022, 10, 14);
    let hidden = taken(&store, 9, 2022, 10, 14);
    let burst: Vec<_> = (10..14).map(|s| taken(&store, s, 2020, 10, 14)).collect();

    store
        .put_appearance(dull, 1, &appearance(MediaKind::Photo, 0.2, vec![]))
        .unwrap();
    store
        .put_appearance(fine, 1, &appearance(MediaKind::Photo, 0.9, vec![]))
        .unwrap();
    store
        .put_appearance(receipt, 1, &appearance(MediaKind::Document, 0.9, vec![]))
        .unwrap();
    store
        .set_sensitivity(passport, tessera_core::SensitivityTier::Sensitive)
        .unwrap();
    let v = store.create_vault("Private").unwrap();
    store.put_in_vault(hidden, Some(v)).unwrap();
    for (i, id) in burst.iter().enumerate() {
        store.set_live_photo_pair(*id, "burst-1").unwrap();
        store
            .put_appearance(
                *id,
                1,
                &appearance(MediaKind::Photo, 0.1 * i as f32, vec![]),
            )
            .unwrap();
    }
    // No quality measured, so no keeper: the best-looking frame stands in.
    assert_eq!(store.best_in_group("burst-1").unwrap(), None);
    let keeper = burst[3];

    let got = store.on_this_day(10, 14, 2026, 10).unwrap();
    assert_eq!(
        got,
        vec![
            (2023, fine),
            (2023, dull),
            (2021, unscored),
            (2020, keeper),
            (2019, older),
        ],
        "not this year, not another day; no documents, sensitive or vaulted; \
         a burst is its keeper"
    );
    assert_eq!(
        store.on_this_day(10, 14, 2026, 1).unwrap()[0],
        (2023, fine),
        "a cap per year keeps the best"
    );
    assert!(store.on_this_day(2, 30, 2026, 10).unwrap().is_empty());
}
