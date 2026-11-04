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
    Scope {
        include,
        exclude,
        ..Default::default()
    }
    .normalised()
    .unwrap()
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
            exclude: vec![],
            ..Default::default()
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
        ..Default::default()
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

// --- People in a scope (§9.2, Design Law 7) ---------------------------------

use tessera_core::{FaceId, FaceStore, NewFace};

/// Faces for `photo`, one per cluster given — embeddings are irrelevant
/// here, so each face's vector is its cluster number.
fn faces(store: &SqliteStore, photo: PhotoId, clusters: &[i64]) -> Vec<FaceId> {
    let new: Vec<NewFace> = clusters
        .iter()
        .map(|c| NewFace {
            bbox: "[0,0,40,40]".into(),
            embedding: vec![*c as f32],
        })
        .collect();
    store.put_faces(photo, 1, &new).unwrap();
    let mut out = Vec::new();
    for (f, c) in store.faces_for(photo).unwrap().into_iter().zip(clusters) {
        store.assign_cluster(f.id, *c).unwrap();
        out.push(f.id);
    }
    out
}

fn person(key: &str) -> Selection {
    Selection {
        person: Some(key.into()),
        ..sel()
    }
}

fn key_of(store: &SqliteStore, cluster: i64) -> String {
    store
        .named_people()
        .unwrap()
        .into_iter()
        .find(|p| p.cluster_id == cluster)
        .expect("named")
        .key
}

struct People {
    store: SqliteStore,
    job: tessera_core::AlbumId,
    /// Mom (cluster 1), confirmed. In the album.
    mom_confirmed: PhotoId,
    /// Mom, not yet confirmed; also the stranger (cluster 3). In the album.
    mom_unconfirmed: PhotoId,
    /// The kid (cluster 2), confirmed. In the album.
    kid: PhotoId,
    /// Nobody: scanned, no faces. In the album.
    empty: PhotoId,
    /// Never scanned for faces. In the album.
    unscanned: PhotoId,
    mom: String,
    kid_key: String,
}

fn people() -> People {
    let store = SqliteStore::open_in_memory().unwrap();
    let job = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    let mom_confirmed = photo(&store, 1, "/p/1.jpg", Some(MAY_1));
    let mom_unconfirmed = photo(&store, 2, "/p/2.jpg", Some(MAY_1 + DAY));
    let kid = photo(&store, 3, "/p/3.jpg", Some(MAY_1 + 2 * DAY));
    let empty = photo(&store, 4, "/p/4.jpg", Some(MAY_1 + 3 * DAY));
    let unscanned = photo(&store, 5, "/p/5.jpg", Some(MAY_1 + 4 * DAY));
    for id in [mom_confirmed, mom_unconfirmed, kid, empty, unscanned] {
        store.add_photo_to_album(job, id, None).unwrap();
    }
    let confirmed = faces(&store, mom_confirmed, &[1]);
    faces(&store, mom_unconfirmed, &[1, 3]);
    let kid_face = faces(&store, kid, &[2]);
    store.put_faces(empty, 1, &[]).unwrap();
    store.name_person(1, "Mom").unwrap();
    store.name_person(2, "Kit").unwrap();
    store.confirm_faces(1, Some(&confirmed)).unwrap();
    store.confirm_faces(2, Some(&kid_face)).unwrap();
    let mom = key_of(&store, 1);
    let kid_key = key_of(&store, 2);
    People {
        store,
        job,
        mom_confirmed,
        mom_unconfirmed,
        kid,
        empty,
        unscanned,
        mom,
        kid_key,
    }
}

#[test]
fn taking_a_person_in_takes_only_what_the_owner_confirmed() {
    let lib = people();
    let store = &lib.store;
    let mom = scope(vec![person(&lib.mom)], vec![]);
    assert_eq!(
        ids(store.scope_photos(&mom).unwrap()),
        vec![lib.mom_confirmed]
    );
    assert!(!store.in_scope(&mom, lib.mom_unconfirmed).unwrap());

    // The owner's explicit choice: the library's matches too.
    let matched = scope(
        vec![Selection {
            unconfirmed: true,
            ..person(&lib.mom)
        }],
        vec![],
    );
    assert_eq!(
        ids(store.scope_photos(&matched).unwrap()),
        vec![lib.mom_confirmed, lib.mom_unconfirmed]
    );
    assert_eq!(mom.with_unconfirmed().key(), matched.key());
    assert_ne!(mom.key(), matched.key(), "different photos, different keys");

    // Confirming brings it in; a person combines with other conditions.
    let waiting: Vec<FaceId> = store
        .person_faces(1)
        .unwrap()
        .into_iter()
        .filter(|f| !f.confirmed)
        .map(|f| f.id)
        .collect();
    assert_eq!(store.confirm_faces(1, None).unwrap(), waiting);
    assert_eq!(store.scope_photos(&mom).unwrap().len(), 2);
    let mom_on_the_2nd = scope(
        vec![Selection {
            taken_from: Some(MAY_1 + DAY),
            ..person(&lib.mom)
        }],
        vec![],
    );
    assert_eq!(
        ids(store.scope_photos(&mom_on_the_2nd).unwrap()),
        vec![lib.mom_unconfirmed]
    );
}

#[test]
fn leaving_a_person_out_fails_closed() {
    let lib = people();
    let store = &lib.store;
    // The album, but not the kid: the kid's photo goes, and so does the one
    // the face pass has not looked at yet. Mom, the stranger and the empty
    // frame stay.
    let no_kid = scope(vec![Selection::album(lib.job)], vec![person(&lib.kid_key)]);
    assert_eq!(
        ids(store.scope_photos(&no_kid).unwrap()),
        vec![lib.mom_confirmed, lib.mom_unconfirmed, lib.empty]
    );
    assert!(!store.in_scope(&no_kid, lib.unscanned).unwrap());
    // Once looked at and found empty, it may go.
    store.put_faces(lib.unscanned, 1, &[]).unwrap();
    assert!(store.in_scope(&no_kid, lib.unscanned).unwrap());

    // Leaving out counts matches the owner has not confirmed: Mom's
    // unconfirmed photo is left out of "the album, not Mom".
    let no_mom = scope(vec![Selection::album(lib.job)], vec![person(&lib.mom)]);
    assert_eq!(
        ids(store.scope_photos(&no_mom).unwrap()),
        vec![lib.kid, lib.empty, lib.unscanned]
    );
    assert_eq!(
        no_mom.without_people_left_out().key(),
        scope(vec![Selection::album(lib.job)], vec![]).key()
    );
}

#[test]
fn when_the_faces_go_a_person_share_takes_nobody_in_and_leaves_everything_out() {
    let lib = people();
    let store = &lib.store;
    let mom = scope(vec![person(&lib.mom)], vec![]);
    let no_kid = scope(vec![Selection::album(lib.job)], vec![person(&lib.kid_key)]);
    assert!(!store.scope_photos(&mom).unwrap().is_empty());
    assert!(store.scope_person(&lib.mom).unwrap().is_some());

    store.forget_faces().unwrap();
    assert!(store.scope_person(&lib.mom).unwrap().is_none());
    assert!(store.scope_photos(&mom).unwrap().is_empty());
    assert!(
        store.scope_photos(&no_kid).unwrap().is_empty(),
        "nothing can say who is in what, so nothing goes"
    );

    // Faces on again, and the same cluster numbers handed out again — to
    // different people. The old keys never come back, so the shares cannot
    // come to show a stranger.
    faces(store, lib.kid, &[1]);
    store.name_person(1, "Someone else").unwrap();
    store.confirm_faces(1, None).unwrap();
    assert_ne!(key_of(store, 1), lib.mom);
    assert!(store.scope_photos(&mom).unwrap().is_empty());
}

#[test]
fn merging_people_carries_their_keys_and_can_be_undone() {
    let lib = people();
    let store = &lib.store;
    // Cluster 3 is really Mom, seen from the side; it gets named alike.
    store.name_person(3, "Mom").unwrap();
    let side_key = key_of(store, 3);
    assert_eq!(store.person_named(" mom ", 3).unwrap(), Some(1));
    let side_share = scope(vec![person(&side_key)], vec![]);

    let merged = store.merge_people(3, 1).unwrap();
    assert_eq!(merged.faces.len(), 1);
    assert_eq!(merged.keys, vec![side_key.clone()]);
    assert!(store
        .list_people()
        .unwrap()
        .iter()
        .all(|p| p.cluster_id != 3));
    // Both keys now name Mom, so a share made of either holds her.
    assert_eq!(
        store.scope_person(&side_key).unwrap().unwrap().cluster_id,
        1
    );
    assert_eq!(
        ids(store.scope_photos(&side_share).unwrap()),
        vec![lib.mom_confirmed]
    );

    store.unmerge_people(&merged, 1, 3).unwrap();
    assert_eq!(
        store.scope_person(&side_key).unwrap().unwrap().cluster_id,
        3
    );
    assert_eq!(store.person_faces(3).unwrap().len(), 1);
}

#[test]
fn not_them_takes_a_face_out_of_a_person() {
    let lib = people();
    let store = &lib.store;
    let mom = scope(vec![person(&lib.mom)], vec![]);
    let face = store.faces_for(lib.mom_confirmed).unwrap()[0].id;
    let moved_to = store.move_face(face, None, false).unwrap();
    assert!(moved_to > 3, "a new cluster of its own");
    assert!(store.scope_photos(&mom).unwrap().is_empty());
    // And back, as undo puts it.
    store.move_face(face, Some(1), true).unwrap();
    assert_eq!(
        ids(store.scope_photos(&mom).unwrap()),
        vec![lib.mom_confirmed]
    );
}
