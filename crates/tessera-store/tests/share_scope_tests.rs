//! Share scopes (spec §9.2): which photos a scope selects, as storage sees
//! it. What is held back from sharing at all — vaulted, sensitive — is the
//! policy's to remove, and is tested there.

use tessera_core::{
    AlbumStore, ContentHash, ContentLevel, Location, MemoryLevel, NewAlbum, NewPhoto, NewShare,
    NewTag, PeerId, PhotoId, PhotoStore, Role, Scope, Selection, ShareStore, TagStore, Timestamp,
};
use tessera_store::SqliteStore;

const DAY: i64 = 86_400_000;
const MAY_1: i64 = 1_714_521_600_000; // 2024-05-01T00:00Z

fn photo(store: &SqliteStore, seed: u8, path: &str, taken: Option<i64>) -> PhotoId {
    let mut p = NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg");
    p.taken_at = taken.map(Timestamp);
    store.insert_photo(&p).unwrap()
}

fn place(store: &SqliteStore, id: PhotoId, town: &str, area: &str) {
    store
        .set_location(
            id,
            &Location {
                place_name: Some(town.into()),
                admin_area: Some(area.into()),
                ..Location::default()
            },
        )
        .unwrap();
}

fn ids(photos: Vec<tessera_core::Photo>) -> Vec<PhotoId> {
    photos.into_iter().map(|p| p.id).collect()
}

fn sel() -> Selection {
    Selection::default()
}

fn scope(include: Vec<Selection>, exclude: Vec<Selection>) -> Scope {
    Scope { include, exclude }.normalised().unwrap()
}

struct Library {
    store: SqliteStore,
    job: tessera_core::AlbumId,
    /// In the album, Belleville, 2 May, tagged `crew` by the owner.
    a: PhotoId,
    /// In the album, Belleville, 20 June.
    b: PhotoId,
    /// Not in the album, Sauget in St. Clair County, 3 May, a detector's `crew`.
    c: PhotoId,
    /// Not in the album, no place, no time, under /jobs/42.
    d: PhotoId,
    /// Under /jobs/4 — a folder whose name is a prefix of the other's.
    e: PhotoId,
}

fn library() -> Library {
    let store = SqliteStore::open_in_memory().unwrap();
    let a = photo(&store, 1, "/jobs/42/a.jpg", Some(MAY_1 + DAY));
    let b = photo(&store, 2, "/jobs/42/b.jpg", Some(MAY_1 + 50 * DAY));
    let c = photo(&store, 3, "/home/c.jpg", Some(MAY_1 + 2 * DAY));
    let d = photo(&store, 4, "/jobs/42/sub/d.jpg", None);
    let e = photo(&store, 5, "/jobs/4/e.jpg", Some(MAY_1 + 3 * DAY));
    place(&store, a, "Belleville", "Illinois");
    place(&store, b, "Belleville", "Illinois");
    place(&store, c, "Sauget", "St. Clair County, Illinois");
    store.add_user_tag(a, "crew").unwrap();
    store
        .replace_ai_tags(
            c,
            1,
            &[NewTag {
                tag: "crew".into(),
                confidence: 0.9,
            }],
        )
        .unwrap();
    let job = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    store.add_photo_to_album(job, a, None).unwrap();
    store.add_photo_to_album(job, b, None).unwrap();
    Library {
        store,
        job,
        a,
        b,
        c,
        d,
        e,
    }
}

#[test]
fn each_kind_of_selection_takes_in_what_it_names() {
    let l = library();
    let got = |s: Selection| ids(l.store.scope_photos(&scope(vec![s], vec![])).unwrap());

    assert_eq!(got(Selection::album(l.job)), vec![l.a, l.b]);
    assert_eq!(
        got(Selection {
            place: Some("belleville".into()),
            ..sel()
        }),
        vec![l.a, l.b],
        "a town, whatever its case"
    );
    assert_eq!(
        got(Selection {
            place: Some("Illinois".into()),
            ..sel()
        }),
        vec![l.a, l.c, l.b],
        "an area takes in the longer areas that end with it"
    );
    assert_eq!(
        got(Selection {
            place: Some("nois".into()),
            ..sel()
        }),
        vec![],
        "but not a word that only ends the same way"
    );
    assert_eq!(
        got(Selection {
            taken_from: Some(MAY_1),
            taken_to: Some(MAY_1 + 31 * DAY),
            ..sel()
        }),
        vec![l.a, l.c, l.e],
        "May — and a photo with no time is in no range"
    );
    assert_eq!(
        got(Selection {
            folder: Some("/jobs/42/".into()),
            ..sel()
        }),
        vec![l.a, l.b, l.d],
        "a folder and everything under it"
    );
    assert_eq!(
        got(Selection {
            folder: Some("/jobs/4".into()),
            ..sel()
        }),
        vec![l.e],
        "/jobs/4 does not take in /jobs/42"
    );
}

#[test]
fn only_the_owners_own_tags_take_a_photo_in_and_any_tag_leaves_one_out() {
    let l = library();
    let crew = Selection {
        tag: Some("Crew".into()),
        ..sel()
    };
    assert_eq!(
        ids(l
            .store
            .scope_photos(&scope(vec![crew.clone()], vec![]))
            .unwrap()),
        vec![l.a],
        "the detector's guess about c does not widen the share"
    );
    let everyone = Selection {
        place: Some("Illinois".into()),
        ..sel()
    };
    assert_eq!(
        ids(l
            .store
            .scope_photos(&scope(vec![everyone], vec![crew]))
            .unwrap()),
        vec![l.b],
        "while either kind of tag is enough to keep a photo out"
    );
}

#[test]
fn conditions_in_a_selection_all_hold_and_selections_add_up() {
    let l = library();
    // Belleville in May: one selection, both conditions.
    let belleville_in_may = Selection {
        place: Some("Belleville".into()),
        taken_from: Some(MAY_1),
        taken_to: Some(MAY_1 + 31 * DAY),
        ..sel()
    };
    assert_eq!(
        ids(l
            .store
            .scope_photos(&scope(vec![belleville_in_may.clone()], vec![]))
            .unwrap()),
        vec![l.a]
    );
    // Two selections: either.
    let sauget = Selection {
        place: Some("Sauget".into()),
        ..sel()
    };
    assert_eq!(
        ids(l
            .store
            .scope_photos(&scope(vec![belleville_in_may, sauget], vec![]))
            .unwrap()),
        vec![l.a, l.c]
    );
}

#[test]
fn an_exclusion_wins_over_every_inclusion() {
    let l = library();
    let s = scope(
        vec![
            Selection::album(l.job),
            Selection {
                folder: Some("/jobs".into()),
                ..sel()
            },
        ],
        vec![Selection {
            taken_from: Some(MAY_1 + 40 * DAY),
            ..sel()
        }],
    );
    assert_eq!(ids(l.store.scope_photos(&s).unwrap()), vec![l.a, l.e, l.d]);
    assert!(l.store.in_scope(&s, l.a).unwrap());
    assert!(!l.store.in_scope(&s, l.b).unwrap(), "June is left out");
    assert!(!l.store.in_scope(&s, l.c).unwrap(), "never taken in");
}

#[test]
fn a_scope_is_tidied_and_refused_when_it_names_nothing() {
    assert!(Scope::default().normalised().is_err(), "takes nothing in");
    assert!(
        Scope {
            include: vec![sel()],
            exclude: vec![]
        }
        .normalised()
        .is_err(),
        "an empty selection"
    );
    assert!(Scope {
        include: vec![Selection {
            taken_from: Some(MAY_1),
            taken_to: Some(MAY_1),
            ..sel()
        }],
        exclude: vec![],
    }
    .normalised()
    .is_err());
    let tidy = scope(
        vec![Selection {
            tag: Some("  Crew ".into()),
            folder: Some("/jobs/42/".into()),
            place: Some(" ".into()),
            ..sel()
        }],
        vec![],
    );
    assert_eq!(
        tidy.include[0],
        Selection {
            tag: Some("crew".into()),
            folder: Some("/jobs/42".into()),
            ..sel()
        }
    );
}

#[test]
fn the_same_photos_have_the_same_key_and_different_ones_do_not() {
    let a = Selection::album(tessera_core::AlbumId(3));
    let p = Selection {
        place: Some("Belleville".into()),
        ..sel()
    };
    let one = scope(vec![a.clone(), p.clone()], vec![]);
    let other = scope(vec![p.clone(), a.clone(), a.clone()], vec![]);
    assert_eq!(one.key(), other.key(), "order and repeats do not matter");
    assert_eq!(Scope::album(tessera_core::AlbumId(3)).key(), "+album=3");
    let excluding = scope(vec![a.clone()], vec![p.clone()]);
    let including = scope(vec![a, p], vec![]);
    assert_ne!(excluding.key(), including.key());
    // A value cannot be made to read as two conditions.
    let glued = scope(
        vec![Selection {
            tag: Some("x;tag=y".into()),
            ..sel()
        }],
        vec![],
    );
    let split = scope(
        vec![Selection {
            tag: Some("x".into()),
            ..sel()
        }],
        vec![],
    );
    assert_ne!(glued.key(), split.key());
    assert!(!glued.key().contains("x;tag"));
}

#[test]
fn a_share_keeps_its_name_scope_and_landing() {
    let l = library();
    let peer = l.store.pin_peer(&"ab".repeat(32), "Crew", None).unwrap();
    let s = scope(
        vec![Selection::album(l.job)],
        vec![Selection {
            tag: Some("private".into()),
            ..sel()
        }],
    );
    let id = l
        .store
        .create_share(&NewShare {
            name: "Job 42".into(),
            scope: s.clone(),
            landing: Some(l.job),
            peer,
            role: Role::Contribute,
            content: ContentLevel::Thumbnails,
            memory: MemoryLevel::Facts,
            agents: false,
            space: None,
        })
        .unwrap();
    let got = l.store.get_share(id).unwrap().unwrap();
    assert_eq!(got.name, "Job 42");
    assert_eq!(got.scope, s);
    assert_eq!(got.landing, Some(l.job));

    let nobody = NewShare {
        name: "x".into(),
        scope: s,
        landing: None,
        peer: PeerId(999),
        role: Role::View,
        content: ContentLevel::None,
        memory: MemoryLevel::None,
        agents: false,
        space: None,
    };
    assert!(l.store.create_share(&nobody).is_err());
}
