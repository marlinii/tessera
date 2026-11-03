//! Surfacing (spec §10.4): what the library offers to gather, and what an
//! answer does — against the real store.

use tessera_core::suggest::{answer, suggestions, undo, Answered, ANSWER};
use tessera_core::{
    AlbumStore, AppearanceStore, BrainStore, ContentHash, EventKind, FaceStore, NewAlbum, NewFace,
    NewPhoto, PhotoId, PhotoStore, SensitivityTier, SuggestionKind, Timestamp,
};
use tessera_store::SqliteStore;

const DAY: i64 = 86_400_000;
const YEAR: i64 = 365 * DAY;
/// 2026-11-03.
const NOW: Timestamp = Timestamp(1_793_664_000_000);

fn at(years_ago: f64) -> i64 {
    NOW.0 - (years_ago * YEAR as f64) as i64
}

struct Lib {
    store: SqliteStore,
    seed: u32,
}

impl Lib {
    /// A photo taken `at`, showing the people (clusters) given.
    fn photo(&mut self, taken: i64, people: &[i64]) -> PhotoId {
        self.seed += 1;
        let mut bytes = [0u8; 32];
        bytes[..4].copy_from_slice(&self.seed.to_le_bytes());
        let mut p = NewPhoto::new(
            ContentHash::from_bytes(bytes),
            format!("/lib/{}.jpg", self.seed),
            "image/jpeg",
        );
        p.taken_at = Some(Timestamp(taken));
        let id = self.store.insert_photo(&p).unwrap();
        let faces: Vec<NewFace> = people
            .iter()
            .enumerate()
            .map(|(i, c)| NewFace {
                bbox: format!("[{},0,20,20]", i * 30),
                embedding: vec![*c as f32],
            })
            .collect();
        self.store.put_faces(id, 1, &faces).unwrap();
        for (f, c) in self.store.faces_for(id).unwrap().into_iter().zip(people) {
            self.store.assign_cluster(f.id, *c).unwrap();
        }
        id
    }
}

/// Mom (1) and Grandpa (2): eight photos together 2015–2019, Grandpa alone
/// in two more, Mom alone recently. A summer trip in 2021 of ten photos.
/// A gathering last month. Work in 2020.
fn library() -> Lib {
    let mut l = Lib {
        store: SqliteStore::open_in_memory().unwrap(),
        seed: 0,
    };
    for i in 0..8 {
        l.photo(at(11.0 - i as f64 * 0.5), &[1, 2]);
    }
    l.photo(at(8.0), &[2]);
    l.photo(at(7.5), &[2]);
    for i in 0..5 {
        l.photo(at(0.2 + i as f64 * 0.1), &[1]);
    }
    // Mom and the kid (3): seven old photos together, and one this year —
    // a life going on, not a tie to bring back.
    for i in 0..7 {
        l.photo(at(9.0 - i as f64 * 0.3), &[1, 3]);
    }
    l.photo(at(0.3), &[1, 3]);
    let trip = at(5.3);
    for i in 0..10 {
        l.photo(trip + i * 3_600_000, &[]);
    }
    l.store
        .put_event(
            EventKind::Trip,
            "Trip to Nashville",
            Timestamp(trip),
            Timestamp(trip + 9 * 3_600_000),
            Some("Nashville"),
            &[],
        )
        .unwrap();
    let recent = at(0.08);
    for i in 0..10 {
        l.photo(recent + i * 60_000, &[]);
    }
    l.store
        .put_event(
            EventKind::Gathering,
            "Gathering — Oct 3",
            Timestamp(recent),
            Timestamp(recent + 9 * 60_000),
            None,
            &[],
        )
        .unwrap();
    let job = at(6.0);
    for i in 0..10 {
        l.photo(job + i * 60_000, &[]);
    }
    l.store
        .put_event(
            EventKind::Job,
            "Work — Mar 2",
            Timestamp(job),
            Timestamp(job + 9 * 60_000),
            None,
            &[],
        )
        .unwrap();
    l.store.name_person(1, "Mom").unwrap();
    l.store.name_person(2, "Grandpa").unwrap();
    l.store.name_person(3, "Kit").unwrap();
    l
}

/// The photos of the "together" suggestion.
fn together_of(l: &Lib) -> Vec<PhotoId> {
    suggestions(&l.store, NOW, true, 10)
        .unwrap()
        .into_iter()
        .find(|s| s.kind == SuggestionKind::Together)
        .unwrap()
        .photos
}

fn kinds(l: &Lib, people: bool) -> Vec<(SuggestionKind, String, usize)> {
    suggestions(&l.store, NOW, people, 10)
        .unwrap()
        .into_iter()
        .map(|s| (s.kind, s.title, s.photos.len()))
        .collect()
}

#[test]
fn what_is_offered_is_what_the_library_is_sure_of() {
    let l = library();
    assert_eq!(
        kinds(&l, true),
        vec![
            (SuggestionKind::Faded, "Grandpa".into(), 10),
            (SuggestionKind::Together, "Mom & Grandpa".into(), 8),
            (
                SuggestionKind::Occasion,
                "Trip to Nashville, July 2021".into(),
                10
            ),
        ],
        "not Mom alone (photographed this year), not Mom and Kit (together this \
         year), not last month's gathering, not work"
    );
    let all = suggestions(&l.store, NOW, true, 10).unwrap();
    assert_eq!(
        all[1].sentence,
        "8 photos of Mom and Grandpa, 2015–2019 — you have not opened any of them here. Gather them in an album?"
    );
    assert!(all[0].from_faces && all[1].from_faces && !all[2].from_faces);
    // Without the face layer, only the occasion.
    assert_eq!(kinds(&l, false).len(), 1);
}

#[test]
fn opened_sensitive_and_gathered_photos_are_not_offered() {
    let l = library();
    let together = together_of(&l);
    // Opened three of the eight: five left, fewer than six.
    for p in &together[..3] {
        l.store.record_view(*p, NOW).unwrap();
    }
    assert!(!kinds(&l, true)
        .iter()
        .any(|k| k.0 == SuggestionKind::Together));

    let l = library();
    let together = together_of(&l);
    for p in &together[..3] {
        l.store
            .set_sensitivity(*p, SensitivityTier::Sensitive)
            .unwrap();
    }
    assert!(!kinds(&l, true)
        .iter()
        .any(|k| k.0 == SuggestionKind::Together));

    let l = library();
    let together = together_of(&l);
    let album = l.store.create_album(&NewAlbum::manual("Old ones")).unwrap();
    for p in &together[..4] {
        l.store.add_photo_to_album(album, *p, None).unwrap();
    }
    assert!(
        !kinds(&l, true)
            .iter()
            .any(|k| k.0 == SuggestionKind::Together),
        "half gathered already"
    );
}

#[test]
fn yes_makes_the_album_no_puts_it_away_and_both_undo() {
    let l = library();
    let s = &l.store;
    let first = suggestions(s, NOW, true, 10)
        .unwrap()
        .into_iter()
        .find(|x| x.kind == SuggestionKind::Together)
        .unwrap();
    let Some(Answered::Album(album)) = answer(s, &first.key, true, NOW, true, "owner").unwrap()
    else {
        panic!("an album");
    };
    assert_eq!(s.get_album(album).unwrap().unwrap().name, "Mom & Grandpa");
    assert_eq!(s.album_photos(album).unwrap(), first.photos);
    // Answered: not offered again — and its photos are gathered now.
    assert!(!suggestions(s, NOW, true, 10)
        .unwrap()
        .iter()
        .any(|x| x.key == first.key));
    assert_eq!(
        answer(s, &first.key, true, NOW, true, "owner").unwrap(),
        None
    );

    let trip = suggestions(s, NOW, true, 10)
        .unwrap()
        .into_iter()
        .find(|x| x.kind == SuggestionKind::Occasion)
        .unwrap();
    assert_eq!(
        answer(s, &trip.key, false, NOW, true, "owner").unwrap(),
        Some(Answered::Declined)
    );
    assert!(!suggestions(s, NOW, true, 10)
        .unwrap()
        .iter()
        .any(|x| x.key == trip.key));

    // Undo both: the album goes, and both are offered again.
    for c in s.corrections_for(ANSWER).unwrap() {
        s.delete_correction(c.id).unwrap();
        undo(s, c.after_json.as_deref()).unwrap();
    }
    assert!(s.get_album(album).unwrap().is_none());
    let keys: Vec<String> = suggestions(s, NOW, true, 10)
        .unwrap()
        .into_iter()
        .map(|x| x.key)
        .collect();
    assert!(keys.contains(&first.key) && keys.contains(&trip.key));
}

#[test]
fn an_album_someone_added_to_since_is_kept_on_undo() {
    let mut l = library();
    let first = suggestions(&l.store, NOW, true, 10).unwrap()[0].clone();
    let Some(Answered::Album(album)) =
        answer(&l.store, &first.key, true, NOW, true, "owner").unwrap()
    else {
        panic!("an album");
    };
    let mine = l.photo(at(3.0), &[]);
    l.store.add_photo_to_album(album, mine, None).unwrap();
    let c = l.store.corrections_for(ANSWER).unwrap().remove(0);
    l.store.delete_correction(c.id).unwrap();
    undo(&l.store, c.after_json.as_deref()).unwrap();
    assert_eq!(l.store.album_photos(album).unwrap(), vec![mine]);
}
