//! Face storage: scan roundtrips, clustering bookkeeping, labels, and the
//! vault exclusion.

use tessera_core::{
    ContentHash, FaceStore, NewFace, NewPhoto, PhotoStore, Timestamp, VaultId, VaultStore,
};
use tessera_store::SqliteStore;

fn photo_at(seed: u8, path: &str, taken_ms: i64, vault: Option<VaultId>) -> NewPhoto {
    let mut p = NewPhoto::new(ContentHash::from_bytes([seed; 32]), path, "image/jpeg");
    p.taken_at = Some(Timestamp(taken_ms));
    p.vault = vault;
    p
}

fn face(bbox: &str, embedding: &[f32]) -> NewFace {
    NewFace {
        bbox: bbox.to_string(),
        embedding: embedding.to_vec(),
    }
}

#[test]
fn faces_roundtrip_cluster_and_label() {
    let store = SqliteStore::open_in_memory().unwrap();
    let p1 = store
        .insert_photo(&photo_at(1, "/x/a.jpg", 2_000, None))
        .unwrap();
    let p2 = store
        .insert_photo(&photo_at(2, "/x/b.jpg", 1_000, None))
        .unwrap();

    assert_eq!(store.photos_needing_faces(1, 10).unwrap(), vec![p1, p2]);

    store
        .put_faces(p1, 1, &[face("[0,0,10,10]", &[1.0, 0.0])])
        .unwrap();
    store
        .put_faces(
            p2,
            1,
            &[
                face("[5,5,10,10]", &[0.99, 0.01]),
                face("[20,5,10,10]", &[0.0, 1.0]),
            ],
        )
        .unwrap();
    assert!(store.photos_needing_faces(1, 10).unwrap().is_empty());
    assert_eq!(store.photos_needing_faces(2, 10).unwrap().len(), 2);
    assert_eq!(store.face_count().unwrap(), 3);

    // Embeddings roundtrip; everything starts unclustered.
    let all = store.all_face_embeddings().unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].embedding, vec![1.0, 0.0]);
    assert!(all.iter().all(|f| f.cluster_id.is_none()));

    // Assign: faces 1+2 are the same person, face 3 someone else.
    store.assign_cluster(all[0].id, 1).unwrap();
    store.assign_cluster(all[1].id, 1).unwrap();
    store.assign_cluster(all[2].id, 2).unwrap();

    let people = store.list_people().unwrap();
    assert_eq!(people.len(), 2);
    assert_eq!(people[0].cluster_id, 1);
    assert_eq!(people[0].faces, 2);
    assert_eq!(people[0].photos, 2);
    assert_eq!(people[0].display_name, None);

    // Photos newest-capture-first.
    assert_eq!(store.person_photos(1).unwrap(), vec![p1, p2]);

    // One-tap label.
    store.name_person(1, "Alice").unwrap();
    let people = store.list_people().unwrap();
    assert_eq!(people[0].display_name.as_deref(), Some("Alice"));

    // A rescan replaces what the detector alone made of the photo: the
    // unnamed face goes, and what it finds now returns unclustered. Alice's
    // face, not found again where it was, is kept — earlier, with no
    // template, still hers.
    store
        .put_faces(p2, 2, &[face("[30,30,10,10]", &[0.5, 0.5])])
        .unwrap();
    let after = store.faces_for(p2).unwrap();
    assert_eq!(after.len(), 2);
    assert!(after.iter().any(|f| f.cluster_id == Some(1) && f.earlier));
    assert!(after.iter().any(|f| f.cluster_id.is_none() && !f.earlier));
    assert!(store
        .all_face_embeddings()
        .unwrap()
        .iter()
        .all(|f| !f.embedding.is_empty()));
}

#[test]
fn photos_in_a_vault_never_enter_the_face_layer() {
    let store = SqliteStore::open_in_memory().unwrap();
    let away = store.create_vault("Private").unwrap();
    let open = store
        .insert_photo(&photo_at(3, "/x/open.jpg", 1_000, None))
        .unwrap();
    store
        .insert_photo(&photo_at(4, "/x/hidden.jpg", 2_000, Some(away)))
        .unwrap();

    // The pass never even sees it — and still does not once the vault is
    // open, because a cluster outlives the unlocking that let it form.
    assert_eq!(store.photos_needing_faces(1, 10).unwrap(), vec![open]);
    store.unlock_vault(away).unwrap();
    assert_eq!(store.photos_needing_faces(1, 10).unwrap(), vec![open]);
}

/// Milliseconds at the start of `year` (UTC), close enough for a test.
fn in_year(year: i64) -> i64 {
    (year - 1970) * 365 * 86_400_000 + 200 * 86_400_000
}

#[test]
fn circles_count_people_and_ties_year_by_year() {
    let store = SqliteStore::open_in_memory().unwrap();
    // Alice (1) and Bob (2) together in 2019 and 2021; Alice and Cara (3)
    // together in 2021; Cara alone, undated; Dev (4) in one photo only.
    let shots: &[(u8, Option<i64>, &[i64])] = &[
        (1, Some(2019), &[1, 2]),
        (2, Some(2021), &[1, 2, 3]),
        (3, Some(2021), &[1]),
        (4, None, &[3]),
        (5, Some(2020), &[4]),
    ];
    for (seed, year, people) in shots {
        let mut p = NewPhoto::new(
            ContentHash::from_bytes([*seed; 32]),
            format!("/x/{seed}.jpg"),
            "image/jpeg",
        );
        p.taken_at = year.map(|y| Timestamp(in_year(y)));
        let id = store.insert_photo(&p).unwrap();
        let faces: Vec<NewFace> = people
            .iter()
            .map(|n| face(&format!("[{n},0,10,10]"), &[*n as f32]))
            .collect();
        store.put_faces(id, 1, &faces).unwrap();
    }
    for f in store.all_face_embeddings().unwrap() {
        store.assign_cluster(f.id, f.embedding[0] as i64).unwrap();
    }
    store.name_person(1, "Alice").unwrap();

    let circles = store.circles(10, 2).unwrap();
    let ids: Vec<i64> = circles.people.iter().map(|p| p.cluster_id).collect();
    assert_eq!(ids, vec![1, 2, 3], "Dev's one photo is below the floor");
    let alice = &circles.people[0];
    assert_eq!(alice.display_name.as_deref(), Some("Alice"));
    assert_eq!(alice.photos, 3);
    let years: Vec<(i32, u64)> = alice.years.iter().map(|y| (y.year, y.photos)).collect();
    assert_eq!(years, vec![(2019, 1), (2021, 2)]);
    // The undated photo counts toward Cara and toward no year.
    let cara = &circles.people[2];
    assert_eq!(cara.photos, 2);
    assert_eq!(cara.years.len(), 1);

    let ties: Vec<(i64, i64, u64)> = circles.ties.iter().map(|t| (t.a, t.b, t.photos)).collect();
    assert_eq!(ties, vec![(1, 2, 2), (1, 3, 1), (2, 3, 1)]);
    let years: Vec<i32> = circles.ties[0].years.iter().map(|y| y.year).collect();
    assert_eq!(years, vec![2019, 2021]);

    // The edge opens to the photos of the two together, newest first.
    assert_eq!(store.photos_together(1, 2).unwrap().len(), 2);
    assert_eq!(store.photos_together(2, 1).unwrap().len(), 2);
    assert!(store.photos_together(2, 4).unwrap().is_empty());

    // A limit keeps the most-photographed and only their ties.
    let two = store.circles(2, 1).unwrap();
    assert_eq!(two.people.len(), 2);
    assert_eq!(two.ties.len(), 1);
}

#[test]
fn turning_faces_off_destroys_every_face_and_name_and_stays_off() {
    use tessera_core::BrainStore;
    let store = SqliteStore::open_in_memory().unwrap();
    // On from the start, with nothing agreed to: on this computer, faces
    // need no agreement — only sharing people does.
    assert!(tessera_core::faces_on(&store).unwrap());
    assert!(store.faces_turned_off().unwrap().is_none());
    assert!(store.face_consent().unwrap().is_none());
    assert!(!tessera_core::may_share_people(&store).unwrap());
    let consent = store.record_face_consent("2026-11-draft").unwrap();
    assert_eq!(store.face_consent().unwrap(), Some(consent));
    assert!(tessera_core::may_share_people(&store).unwrap());

    let p = store
        .insert_photo(&photo_at(1, "/x/a.jpg", 1_000, None))
        .unwrap();
    store
        .put_faces(
            p,
            1,
            &[face("[0,0,10,10]", &[1.0]), face("[20,0,10,10]", &[0.0])],
        )
        .unwrap();
    for f in store.all_face_embeddings().unwrap() {
        store.assign_cluster(f.id, 1).unwrap();
    }
    store.name_person(1, "Alice").unwrap();
    store
        .record_correction("person:1", None, Some(r#"{"name":"Alice"}"#), Some("owner"))
        .unwrap();
    store
        .record_correction(
            "pole 12",
            None,
            Some(r#"{"label":"pole 13"}"#),
            Some("owner"),
        )
        .unwrap();

    let gone = store.forget_faces().unwrap();
    assert_eq!((gone.faces, gone.names), (2, 1));
    assert_eq!(store.face_count().unwrap(), 0);
    assert!(store.list_people().unwrap().is_empty());
    assert!(store.face_consent().unwrap().is_none());
    assert!(store.corrections_for("person:").unwrap().is_empty());
    // The photo, and corrections that are not about faces, stay.
    assert_eq!(store.count().unwrap(), 1);
    assert_eq!(store.corrections_for("pole").unwrap().len(), 1);
    // Off, and remembered so: nothing of faces may be used, and the
    // agreement to share people went with the rest.
    assert!(store.faces_turned_off().unwrap().is_some());
    assert!(!tessera_core::faces_on(&store).unwrap());
    assert!(!tessera_core::may_share_people(&store).unwrap());
    // Turned on again: the pass would scan the photo again from nothing,
    // and sharing people waits for a new agreement.
    store.turn_faces_on().unwrap();
    assert!(tessera_core::faces_on(&store).unwrap());
    assert!(!tessera_core::may_share_people(&store).unwrap());
    assert_eq!(store.photos_needing_faces(1, 10).unwrap(), vec![p]);
}
