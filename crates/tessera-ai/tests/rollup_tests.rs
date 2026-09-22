//! Pass 4 end-to-end: a synthetic March-2025 library (home in Fenton, a trip
//! to Nashville, a dense gathering) run through [`RollupEngine`] against the
//! real SQLite store, asserting entities, events, and Tier-1 rollups.

use tessera_ai::RollupEngine;
use tessera_core::{
    BrainStore, CaptionStore, ContentHash, EntityKind, EventKind, Location, NewPhoto, PhotoId,
    PhotoStore, RollupScope, TagStore, Timestamp, VaultStore,
};
use tessera_store::SqliteStore;

/// 2025-03-01 00:00 UTC in ms.
const MARCH: i64 = 1_740_787_200_000;

/// ms timestamp for March `day` 2025 at `hour:min` UTC.
fn ms(day: i64, hour: i64, min: i64) -> i64 {
    MARCH + (day - 1) * 86_400_000 + hour * 3_600_000 + min * 60_000
}

struct Lib {
    store: SqliteStore,
    next_seed: u8,
}

impl Lib {
    fn new() -> Self {
        Self {
            store: SqliteStore::open_in_memory().unwrap(),
            next_seed: 1,
        }
    }

    /// A photo filed under a particular name — the crew's, not the camera's.
    fn add_named(&mut self, taken: Option<i64>, place: Option<&str>, name: &str) -> PhotoId {
        let seed = self.next_seed;
        self.next_seed += 1;
        let mut p = NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            format!("/lib/{name}"),
            "image/jpeg",
        );
        p.taken_at = taken.map(Timestamp);
        let id = self.store.insert_photo(&p).unwrap();
        if let Some(place) = place {
            let loc = Location {
                place_name: Some(place.to_string()),
                ..Location::default()
            };
            self.store.set_location(id, &loc).unwrap();
        }
        id
    }

    fn add(&mut self, taken: Option<i64>, place: Option<&str>, caption: Option<&str>) -> PhotoId {
        let seed = self.next_seed;
        self.next_seed += 1;
        let mut p = NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            format!("/lib/{seed}.jpg"),
            "image/jpeg",
        );
        p.taken_at = taken.map(Timestamp);
        let id = self.store.insert_photo(&p).unwrap();
        if let Some(place) = place {
            let loc = Location {
                place_name: Some(place.to_string()),
                ..Location::default()
            };
            self.store.set_location(id, &loc).unwrap();
        }
        if let Some(text) = caption {
            // A real captioner's model id. The engine ignores captions from a
            // placeholder model, so a fixture named "mock" would be silently
            // testing nothing.
            self.store.put_caption(id, "moondream2", 1, text).unwrap();
        }
        id
    }

    fn add_vaulted(&mut self, taken: i64, place: &str) {
        let seed = self.next_seed;
        self.next_seed += 1;
        let mut p = NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            format!("/lib/vault-{seed}.jpg"),
            "image/jpeg",
        );
        p.taken_at = Some(Timestamp(taken));
        p.vault = Some(
            self.store
                .list_vaults()
                .unwrap()
                .first()
                .map(|v| v.id)
                .unwrap_or_else(|| self.store.create_vault("Private").unwrap()),
        );
        let id = self.store.insert_photo(&p).unwrap();
        let loc = Location {
            place_name: Some(place.to_string()),
            ..Location::default()
        };
        self.store.set_location(id, &loc).unwrap();
    }
}

/// Home in Fenton (Mar 1–3 + a Mar 22 gathering + one undated photo, 20
/// photos), a Nashville trip (Mar 14–16, 6 photos), one vaulted photo that
/// must never surface.
fn march_library() -> Lib {
    let mut lib = Lib::new();

    // Ordinary home days: small sessions, no event expected.
    for (day, times) in [
        (1, vec![(10, 0), (10, 5), (10, 10), (14, 0)]),
        (2, vec![(9, 0), (9, 30), (10, 0)]),
        (3, vec![(16, 0), (16, 20), (16, 40)]),
    ] {
        for (h, m) in times {
            lib.add(
                Some(ms(day, h, m)),
                Some("Fenton"),
                Some("A dog in the yard"),
            );
        }
    }

    // The trip: daily bursts in Nashville reconnect into one multi-day cluster.
    for (day, times) in [
        (14, vec![(15, 0), (15, 30), (20, 0)]),
        (15, vec![(11, 0), (12, 0)]),
        (16, vec![(9, 0)]),
    ] {
        for (h, m) in times {
            lib.add(
                Some(ms(day, h, m)),
                Some("Nashville"),
                Some("A guitar on a stage"),
            );
        }
    }

    // A dense single evening at home: a gathering.
    for i in 0..9 {
        lib.add(
            Some(ms(22, 18, i * 25)),
            Some("Fenton"),
            Some("A dog wearing a party hat"),
        );
    }

    // Undated photos still count toward place entities, never toward events.
    lib.add(None, Some("Fenton"), None);

    // Vaulted photos never enter the brain (Design Law 6).
    lib.add_vaulted(ms(15, 13, 0), "Nashville");

    lib
}

#[test]
fn march_library_builds_entities_events_and_rollups() {
    let lib = march_library();
    let store = &lib.store;

    let report = RollupEngine::new(store).run().unwrap();
    assert_eq!(report.entities, 2);
    assert_eq!(report.events, 2);
    assert_eq!(report.rollups, 6);

    // Place entities: Fenton (home) and Nashville, GPS-grounded appearances.
    let places = store.list_entities(Some(EntityKind::Place)).unwrap();
    let fenton = places.iter().find(|e| e.label == "Fenton").unwrap();
    let nashville = places.iter().find(|e| e.label == "Nashville").unwrap();
    assert_eq!(store.entity_photos(fenton.id).unwrap().len(), 20);
    // The vaulted Nashville photo is excluded.
    assert_eq!(store.entity_photos(nashville.id).unwrap().len(), 6);

    // Events: the trip and the gathering, newest first.
    let events = store.list_events().unwrap();
    assert_eq!(events.len(), 2);
    let gathering = &events[0];
    assert_eq!(gathering.kind, EventKind::Gathering);
    assert_eq!(gathering.place.as_deref(), Some("Fenton"));
    assert_eq!(gathering.title, "Mar 22, 2025 — Fenton");
    assert_eq!(gathering.member_entities, vec![fenton.id]);
    let trip = &events[1];
    assert_eq!(trip.kind, EventKind::Trip);
    assert_eq!(trip.title, "Trip to Nashville");
    assert_eq!(trip.place.as_deref(), Some("Nashville"));
    assert_eq!(trip.member_entities, vec![nashville.id]);
    assert_eq!(trip.time_start, Timestamp(ms(14, 15, 0)));
    assert_eq!(trip.time_end, Timestamp(ms(16, 9, 0)));

    // Event rollup narrates the trip.
    let trip_rollup = store
        .get_rollup(RollupScope::Event, &trip.id.0.to_string())
        .unwrap()
        .unwrap();
    assert!(trip_rollup.summary_text.contains("Trip to Nashville"));
    assert!(trip_rollup.summary_text.contains("Mar 14–16, 2025"));
    assert!(trip_rollup.summary_text.contains("6 photos"));

    // Month rollup: dated photos only (25 across 7 days), events + terms.
    let month = store
        .get_rollup(RollupScope::Month, "2025-03")
        .unwrap()
        .unwrap();
    assert!(
        month.summary_text.contains("25 photos across 7 days"),
        "got: {}",
        month.summary_text
    );
    assert!(month.summary_text.contains("Trip to Nashville"));
    assert!(month.summary_text.contains("dog"));
    let stats: serde_json::Value = serde_json::from_str(&month.stats_json).unwrap();
    assert_eq!(stats["photos"], 25);
    assert_eq!(stats["days"], 7);

    // Year rollup mirrors the month (one active month).
    let year = store
        .get_rollup(RollupScope::Year, "2025")
        .unwrap()
        .unwrap();
    assert!(year.summary_text.contains("25 photos across 7 days"));

    // Place rollup keyed by entity id; the undated photo counts, days don't grow.
    let fenton_rollup = store
        .get_rollup(RollupScope::Place, &fenton.id.0.to_string())
        .unwrap()
        .unwrap();
    assert!(
        fenton_rollup
            .summary_text
            .contains("20 photos across 4 days"),
        "got: {}",
        fenton_rollup.summary_text
    );
}

#[test]
fn rerun_is_idempotent() {
    let lib = march_library();
    let store = &lib.store;

    let first = RollupEngine::new(store).run().unwrap();
    let second = RollupEngine::new(store).run().unwrap();
    assert_eq!(first, second);

    // No duplicate entities/events/rollups accumulate across runs.
    assert_eq!(store.list_entities(None).unwrap().len(), 2);
    assert_eq!(store.list_events().unwrap().len(), 2);
    assert_eq!(store.list_rollups(RollupScope::Month).unwrap().len(), 1);
}

#[test]
fn quiet_library_asserts_nothing() {
    // Precision over delight: two lightly photographed days produce no
    // entities (one day per place), no events, and only time rollups.
    let mut lib = Lib::new();
    lib.add(Some(ms(1, 10, 0)), Some("Fenton"), None);
    lib.add(Some(ms(2, 10, 0)), Some("Lake Orion"), None);
    lib.add(None, None, None);

    let report = RollupEngine::new(&lib.store).run().unwrap();
    assert_eq!(report.entities, 0);
    assert_eq!(report.events, 0);
    // Month + year only.
    assert_eq!(report.rollups, 2);
}

#[test]
fn corrections_rename_places_and_retitle_events_across_rebuilds() {
    let lib = march_library();
    let store = &lib.store;
    RollupEngine::new(store).run().unwrap();

    // The owner corrects the geocoder's name and retitles the trip.
    store
        .record_correction(
            "place:Fenton",
            Some(r#"{"label":"Fenton"}"#),
            Some(r#"{"label":"Home"}"#),
            Some("owner"),
        )
        .unwrap();
    let trip_start = ms(14, 15, 0);
    store
        .record_correction(
            &format!("event:{trip_start}"),
            Some(r#"{"title":"Trip to Nashville"}"#),
            Some(r#"{"title":"Bachelor party weekend"}"#),
            Some("owner"),
        )
        .unwrap();

    // Immediate leg of Design Law 10: the rebuild folds the corrections in.
    let report = RollupEngine::new(store).run().unwrap();
    assert_eq!(report.entities, 2);
    assert_eq!(report.events, 2);

    let places = store.list_entities(Some(EntityKind::Place)).unwrap();
    let labels: Vec<&str> = places.iter().map(|e| e.label.as_str()).collect();
    assert!(labels.contains(&"Home"), "got: {labels:?}");
    assert!(!labels.contains(&"Fenton"));

    let events = store.list_events().unwrap();
    let trip = events.iter().find(|e| e.kind == EventKind::Trip).unwrap();
    assert_eq!(trip.title, "Bachelor party weekend");
    // The gathering title now carries the corrected place name too.
    let gathering = events
        .iter()
        .find(|e| e.kind == EventKind::Gathering)
        .unwrap();
    assert_eq!(gathering.place.as_deref(), Some("Home"));

    // Rollups narrate with the corrected names.
    let month = store
        .get_rollup(RollupScope::Month, "2025-03")
        .unwrap()
        .unwrap();
    assert!(month.summary_text.contains("Bachelor party weekend"));
    assert!(
        month.summary_text.contains("Home"),
        "got: {}",
        month.summary_text
    );

    // A later correction to the same target wins.
    store
        .record_correction("place:Fenton", None, Some(r#"{"label":"The Farm"}"#), None)
        .unwrap();
    RollupEngine::new(store).run().unwrap();
    let places = store.list_entities(Some(EntityKind::Place)).unwrap();
    assert!(places.iter().any(|e| e.label == "The Farm"));

    // Corrections survive every wipe-and-rebuild.
    assert_eq!(store.list_corrections(10).unwrap().len(), 3);
}

#[test]
fn a_placeholder_captioner_does_not_get_to_describe_someones_life() {
    // Without a real VLM loaded, captions are stand-ins — the mock one names
    // the dominant colour. Summarising a month as "often in frame: solid,
    // gray" dresses a placeholder up as an observation, which is exactly what
    // a real library produced before this rule existed.
    let mut lib = Lib::new();
    let day = 1_740_787_200_000;
    for i in 0..10 {
        lib.add(Some(day + i * 600_000), Some("Fenton"), None);
    }
    for (i, photo) in lib.store.list_active().unwrap().iter().enumerate() {
        lib.store
            .put_caption(photo.id, "mock-caption-v1", 1, "a solid gray image")
            .unwrap();
        if i % 2 == 0 {
            lib.store.add_user_tag(photo.id, "utility pole").unwrap();
        }
    }

    RollupEngine::new(&lib.store).run().unwrap();
    let month = lib
        .store
        .get_rollup(RollupScope::Month, "2025-03")
        .unwrap()
        .unwrap();
    assert!(
        !month.summary_text.contains("solid") && !month.summary_text.contains("gray"),
        "placeholder caption words leaked into a summary: {}",
        month.summary_text
    );
    // What the library actually knows about these photos does get through.
    assert!(
        month.summary_text.contains("utility pole"),
        "tags should feed the summary: {}",
        month.summary_text
    );
}

#[test]
fn a_day_of_field_work_is_a_job_not_a_gathering() {
    // What the photos are of decides what the day was. Telling the owner of a
    // utility company that their Tuesday was a "gathering in O'Fallon"
    // describes their job as a social occasion.
    let mut lib = Lib::new();
    let day = 1_740_787_200_000;
    for i in 0..12 {
        lib.add(Some(day + i * 900_000), Some("O'Fallon"), None);
    }
    for photo in lib.store.list_active().unwrap() {
        lib.store.add_user_tag(photo.id, "utility pole").unwrap();
    }
    RollupEngine::new(&lib.store).run().unwrap();
    let events = lib.store.list_events().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::Job);
    assert!(
        events[0].title.starts_with("Work in O'Fallon"),
        "got {:?}",
        events[0].title
    );

    // The same day without work in frame is still a gathering.
    let mut party = Lib::new();
    for i in 0..12 {
        party.add(Some(day + i * 900_000), Some("Fenton"), None);
    }
    for photo in party.store.list_active().unwrap() {
        party.store.add_user_tag(photo.id, "birthday cake").unwrap();
    }
    RollupEngine::new(&party.store).run().unwrap();
    assert_eq!(
        party.store.list_events().unwrap()[0].kind,
        EventKind::Gathering
    );
}

#[test]
fn a_pole_photographed_on_three_visits_is_one_asset() {
    // The point of reading an identifier off a photo: the thing in the frame
    // gets an identity, so "every photo of pole 4471" is something the library
    // knows rather than a search over prose.
    use tessera_core::{NewOcrRegion, OcrStore};

    let mut lib = Lib::new();
    let day = 1_740_787_200_000;
    // Three visits to the same pole, weeks apart, plus a different pole.
    for (offset, text) in [
        (0, "Index number 4471"),
        (14 * 86_400_000, "Index number 4471"),
        (30 * 86_400_000, "index number: 4471"),
        (2 * 86_400_000, "Index number 118"),
    ] {
        let id = lib.add(Some(day + offset), Some("O'Fallon"), None);
        lib.store
            .put_ocr(id, 1, &[NewOcrRegion::text(text)])
            .unwrap();
    }

    RollupEngine::new(&lib.store).run().unwrap();

    let assets = lib.store.list_entities(Some(EntityKind::Object)).unwrap();
    let labels: Vec<&str> = assets.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(labels, vec!["index 118", "index 4471"]);

    // Three visits, one asset, three photos — however it was spelled.
    let pole = assets.iter().find(|e| e.label == "index 4471").unwrap();
    assert_eq!(lib.store.entity_photos(pole.id).unwrap().len(), 3);
    let other = assets.iter().find(|e| e.label == "index 118").unwrap();
    assert_eq!(lib.store.entity_photos(other.id).unwrap().len(), 1);
}

#[test]
fn the_owner_can_say_what_a_photo_is_of_and_recognition_does_not_argue() {
    // The case this exists for: a 213 stencilled on a pole, read as a 273.
    // The photo is filed under a pole that does not exist, and the only thing
    // that can fix it is the person who was standing there.
    use tessera_core::{NewOcrRegion, OcrStore};

    let mut lib = Lib::new();
    let day = 1_740_787_200_000;
    let misread = lib.add(Some(day), Some("Edwardsville"), None);
    lib.store
        .put_ocr(misread, 1, &[NewOcrRegion::text("Index number 273")])
        .unwrap();
    let right = lib.add(Some(day + 600_000), Some("Edwardsville"), None);
    lib.store
        .put_ocr(right, 1, &[NewOcrRegion::text("Index number 213")])
        .unwrap();

    RollupEngine::new(&lib.store).run().unwrap();
    let labels = |lib: &Lib| -> Vec<String> {
        lib.store
            .list_entities(Some(EntityKind::Object))
            .unwrap()
            .into_iter()
            .map(|e| e.label)
            .collect()
    };
    assert_eq!(labels(&lib), vec!["index 213", "index 273"]);

    // "This one is 213 as well."
    lib.store
        .record_correction(
            &format!("asset-photo:{}", misread.0),
            None,
            Some(r#"{"assets":["index 213"]}"#),
            Some("owner"),
        )
        .unwrap();
    RollupEngine::new(&lib.store).run().unwrap();

    // The pole that never existed is gone, and the real one has both visits.
    assert_eq!(labels(&lib), vec!["index 213"]);
    let pole = lib
        .store
        .list_entities(Some(EntityKind::Object))
        .unwrap()
        .remove(0);
    let photos = lib.store.entity_photos(pole.id).unwrap();
    assert_eq!(photos.len(), 2);
    assert!(photos.contains(&misread) && photos.contains(&right));

    // The other direction of the same fact: from the photo, what it is of.
    let of = lib.store.photo_entities(misread).unwrap();
    assert!(
        of.iter().any(|e| e.label == "index 213"),
        "the photo does not know what it is of: {of:?}"
    );

    // And it holds: a rebuild re-reads "273" off the pixels every time, and
    // the owner's sentence wins every time (Design Law 10's second leg).
    RollupEngine::new(&lib.store).run().unwrap();
    assert_eq!(labels(&lib), vec!["index 213"]);

    // "Actually that photo is not of a pole at all."
    lib.store
        .record_correction(
            &format!("asset-photo:{}", misread.0),
            None,
            Some(r#"{"assets":[]}"#),
            Some("owner"),
        )
        .unwrap();
    RollupEngine::new(&lib.store).run().unwrap();
    let pole = lib
        .store
        .list_entities(Some(EntityKind::Object))
        .unwrap()
        .remove(0);
    assert_eq!(lib.store.entity_photos(pole.id).unwrap(), vec![right]);
}

#[test]
fn renaming_an_asset_pours_it_into_the_one_it_should_have_been() {
    use tessera_core::{NewOcrRegion, OcrStore};

    let mut lib = Lib::new();
    let day = 1_740_787_200_000;
    for (offset, text) in [
        (0, "Index number 4471"),
        (86_400_000, "Index number 4471"),
        (2 * 86_400_000, "Index number 4477"),
    ] {
        let id = lib.add(Some(day + offset), Some("Clayton"), None);
        lib.store
            .put_ocr(id, 1, &[NewOcrRegion::text(text)])
            .unwrap();
    }
    RollupEngine::new(&lib.store).run().unwrap();
    assert_eq!(
        lib.store
            .list_entities(Some(EntityKind::Object))
            .unwrap()
            .len(),
        2
    );

    // One sentence — "that one is 4471 too" — is a rename and a merge at once.
    lib.store
        .record_correction(
            "asset:index 4477",
            Some(r#"{"label":"index 4477"}"#),
            Some(r#"{"label":"index 4471"}"#),
            Some("owner"),
        )
        .unwrap();
    RollupEngine::new(&lib.store).run().unwrap();

    let assets = lib.store.list_entities(Some(EntityKind::Object)).unwrap();
    assert_eq!(assets.len(), 1, "{assets:?}");
    assert_eq!(assets[0].label, "index 4471");
    assert_eq!(lib.store.entity_photos(assets[0].id).unwrap().len(), 3);
}

#[test]
fn a_library_with_no_identifiers_grows_no_assets() {
    // Most photo libraries are not job logs. Nothing here should invent
    // equipment out of a birthday party.
    let mut lib = Lib::new();
    let day = 1_740_787_200_000;
    for i in 0..10 {
        lib.add(
            Some(day + i * 600_000),
            Some("Fenton"),
            Some("a dog in the yard"),
        );
    }
    RollupEngine::new(&lib.store).run().unwrap();
    assert!(lib
        .store
        .list_entities(Some(EntityKind::Object))
        .unwrap()
        .is_empty());
}

#[test]
fn the_two_halves_of_a_job_find_each_other_through_the_file_name() {
    // A crew photographs a pole before the work and after it, and files both
    // under the ticket. Nothing in the pixels says they are the same job —
    // the capture app burns in an index number, and on a real library the two
    // frames came back with different ones, or with none.
    use tessera_core::{NewOcrRegion, OcrStore};

    let mut lib = Lib::new();
    let day = 1_740_787_200_000;
    let pre = lib.add_named(Some(day), Some("Dayton"), "NJUNS-7005116_Pre.jpg");
    let post = lib.add_named(
        Some(day + 7_200_000),
        Some("Dayton"),
        "NJUNS-7005116_Post.jpg",
    );
    // A different job the same morning, and a photo the camera named itself.
    let other = lib.add_named(Some(day + 600_000), Some("Dayton"), "A01ZFNR-TW-2020.JPG");
    let counter = lib.add_named(Some(day + 900_000), Some("Dayton"), "TC_01412.JPG");
    // The before frame also carries a pole number in its overlay.
    lib.store
        .put_ocr(pre, 1, &[NewOcrRegion::text("Index number 4471")])
        .unwrap();

    RollupEngine::new(&lib.store).run().unwrap();

    let by_label = |label: &str| -> Vec<PhotoId> {
        let e = lib
            .store
            .list_entities(Some(EntityKind::Object))
            .unwrap()
            .into_iter()
            .find(|e| e.label == label);
        e.map(|e| lib.store.entity_photos(e.id).unwrap())
            .unwrap_or_default()
    };

    // One ticket, both halves of the job.
    let ticket = by_label("ticket NJUNS-7005116");
    assert_eq!(ticket.len(), 2, "the job's two frames are not together");
    assert!(ticket.contains(&pre) && ticket.contains(&post));

    // The pole read off the pixels is still its own thing: a ticket is the
    // work, an index number is the pole, and the photo is of both.
    assert_eq!(by_label("index 4471"), vec![pre]);
    assert_eq!(by_label("ticket A01ZFNR-TW-2020"), vec![other]);

    // And the camera's own counter names nothing at all.
    let labels: Vec<String> = lib
        .store
        .list_entities(Some(EntityKind::Object))
        .unwrap()
        .into_iter()
        .map(|e| e.label)
        .collect();
    assert!(
        !labels.iter().any(|l| l.contains("01412")),
        "a camera counter became an asset: {labels:?}"
    );
    assert!(lib.store.photo_entities(counter).unwrap().is_empty());
}
