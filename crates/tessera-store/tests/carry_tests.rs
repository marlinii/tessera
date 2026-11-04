//! People carried across a re-detection (spec §6 Pass 2, Design Laws 7 and
//! 10): a new detector, or a new decoder, finds every face again, and what
//! the owner made of the faces — names, keys, confirmations, "not them" —
//! lands on the faces found in the same places. Shares by person hold the
//! same photos before, during and after.

use tessera_core::{
    BrainStore, ContentHash, DecodeStore, FaceId, FaceStore, NewFace, NewPhoto, Pass, PhotoId,
    PhotoStore, ProviderStore, Scope, Selection, ShareStore,
};
use tessera_store::SqliteStore;

fn photo(store: &SqliteStore, seed: u8) -> PhotoId {
    let p = NewPhoto::new(
        ContentHash::from_bytes([seed; 32]),
        format!("/lib/{seed}.jpg"),
        "image/jpeg",
    );
    store.insert_photo(&p).unwrap()
}

fn face(bbox: &str, v: f32) -> NewFace {
    NewFace {
        bbox: bbox.into(),
        embedding: vec![v, 1.0 - v],
    }
}

/// Scan `photo` in a `frame`, and file each face found under the cluster
/// given beside it.
fn scan(store: &SqliteStore, photo: PhotoId, frame: (u32, u32), found: &[(&str, i64)]) {
    let new: Vec<NewFace> = found
        .iter()
        .map(|(b, c)| face(b, *c as f32 / 10.0))
        .collect();
    store.put_faces_in(photo, 1, Some(frame), &new).unwrap();
    for (f, (_, c)) in store.faces_for(photo).unwrap().into_iter().zip(found) {
        store.assign_cluster(f.id, *c).unwrap();
    }
}

fn face_at(store: &SqliteStore, photo: PhotoId, cluster: i64) -> tessera_core::Face {
    store
        .faces_for(photo)
        .unwrap()
        .into_iter()
        .find(|f| f.cluster_id == Some(cluster))
        .expect("a face in that cluster")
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

fn ids(photos: Vec<tessera_core::Photo>) -> Vec<PhotoId> {
    let mut v: Vec<PhotoId> = photos.into_iter().map(|p| p.id).collect();
    v.sort_by_key(|p| p.0);
    v
}

struct Library {
    store: SqliteStore,
    /// Mom (1), confirmed, beside a stranger (3).
    a: PhotoId,
    /// Mom, not confirmed.
    b: PhotoId,
    /// Dad (2), named; and a face the owner took out of Mom (4).
    c: PhotoId,
    /// Only the stranger.
    d: PhotoId,
    mom_face_a: FaceId,
    not_mom: FaceId,
    mom: String,
    dad: String,
}

/// The library as the first detector left it, in 1000 × 800 frames.
fn library() -> Library {
    let store = SqliteStore::open_in_memory().unwrap();
    store.adopt_provider(Pass::Faces, "detector-a").unwrap();
    let (a, b, c, d) = (
        photo(&store, 1),
        photo(&store, 2),
        photo(&store, 3),
        photo(&store, 4),
    );
    let frame = (1000, 800);
    scan(
        &store,
        a,
        frame,
        &[("[100,100,50,60]", 1), ("[300,100,50,60]", 3)],
    );
    scan(&store, b, frame, &[("[50,50,40,40]", 1)]);
    scan(
        &store,
        c,
        frame,
        &[("[10,10,30,30]", 2), ("[600,400,40,40]", 1)],
    );
    scan(&store, d, frame, &[("[700,100,50,60]", 3)]);
    store.name_person(1, "Mom").unwrap();
    store.name_person(2, "Dad").unwrap();
    let mom_face_a = face_at(&store, a, 1).id;
    store.confirm_faces(1, Some(&[mom_face_a])).unwrap();
    // "Not her": out of Mom into a cluster of its own, on the record.
    let not_mom = face_at(&store, c, 1).id;
    let to = store.move_face(not_mom, None, false).unwrap();
    assert_eq!(to, 4);
    store
        .record_correction(
            &format!("face:{}", not_mom.0),
            Some(r#"{"cluster":1,"confirmed":false,"name":"Mom"}"#),
            Some(&format!(r#"{{"cluster":{to}}}"#)),
            Some("owner"),
        )
        .unwrap();
    let mom = key_of(&store, 1);
    let dad = key_of(&store, 2);
    Library {
        store,
        a,
        b,
        c,
        d,
        mom_face_a,
        not_mom,
        mom,
        dad,
    }
}

fn of(key: &str) -> Scope {
    Scope {
        include: vec![Selection {
            person: Some(key.into()),
            ..Selection::default()
        }],
        exclude: Vec::new(),
        ..Default::default()
    }
}

fn all_but(key: &str) -> Scope {
    Scope {
        include: vec![Selection {
            folder: Some("/lib".into()),
            ..Selection::default()
        }],
        exclude: vec![Selection {
            person: Some(key.into()),
            ..Selection::default()
        }],
        ..Default::default()
    }
}

/// What each kind of share holds now.
fn shares(l: &Library) -> (Vec<PhotoId>, Vec<PhotoId>, Vec<PhotoId>) {
    (
        ids(l.store.scope_photos(&of(&l.mom)).unwrap()),
        ids(l.store.scope_photos(&all_but(&l.mom)).unwrap()),
        ids(l.store.scope_photos(&of(&l.dad)).unwrap()),
    )
}

#[test]
fn a_new_detector_keeps_who_the_owner_named_and_confirmed() {
    let l = library();
    let s = &l.store;
    let before = shares(&l);
    assert_eq!(before.0, vec![l.a], "Mom's share: her confirmed photo");
    assert_eq!(before.1, vec![l.c, l.d], "all but Mom");
    assert!(before.2.is_empty(), "Dad has nothing confirmed");

    // A new detector: everything is found again.
    assert_eq!(s.adopt_provider(Pass::Faces, "detector-b").unwrap(), 4);

    // What the detector alone made — the stranger — goes; what the owner
    // shaped waits, without a template, in its cluster.
    assert!(s.faces_for(l.d).unwrap().is_empty());
    assert_eq!(s.faces_for(l.a).unwrap().len(), 1);
    assert!(s.all_face_embeddings().unwrap().is_empty());
    let waiting = s.faces_for(l.c).unwrap();
    assert_eq!(waiting.len(), 2);
    assert!(waiting.iter().all(|f| f.earlier));
    // Names and keys stay; so do the corrections.
    assert_eq!(key_of(s, 1), l.mom);
    assert_eq!(key_of(s, 2), l.dad);
    assert_eq!(s.corrections_for("face:").unwrap().len(), 1);
    // Every photo is due again — those with faces waiting first — and no
    // fresh cluster can take a number someone holds.
    assert_eq!(
        s.photos_needing_faces(1, 10).unwrap(),
        vec![l.a, l.b, l.c, l.d]
    );
    assert!(s.max_cluster_id().unwrap() >= 4);

    // Meanwhile every share holds what it held.
    assert_eq!(shares(&l), before, "during the re-detection");
    let e = s.earlier_faces(1).unwrap();
    assert_eq!((e.waiting, e.not_found), (4, 0));

    // The new detector reads the files at half the size, draws its boxes a
    // little differently, misses Mom in b, and finds the stranger again.
    let half = (500, 400);
    let found = |p, faces: &[&str]| {
        let new: Vec<NewFace> = faces.iter().map(|b| face(b, 0.9)).collect();
        s.put_faces_in(p, 1, Some(half), &new).unwrap();
    };
    found(l.a, &["[52,48,27,33]", "[150,50,25,30]"]);
    found(l.b, &[]);
    found(l.c, &["[4,4,17,17]", "[300,200,21,20]"]);
    found(l.d, &["[350,50,25,30]"]);

    // Mom's face in a: the same row, still hers, still confirmed, the new
    // box and template.
    let mom_a = s.get_face(l.mom_face_a).unwrap().unwrap();
    assert_eq!(mom_a.cluster_id, Some(1));
    assert!(mom_a.confirmed);
    assert!(!mom_a.earlier);
    assert_eq!(mom_a.bbox, "[52,48,27,33]");
    // Not found in b: kept, earlier, moved into the new frame.
    let mom_b = face_at(s, l.b, 1);
    assert!(mom_b.earlier);
    assert_eq!(mom_b.bbox, "[25,25,20,20]");
    // "Not her" stays not her; Dad stays Dad.
    let not_mom = s.get_face(l.not_mom).unwrap().unwrap();
    assert_eq!(not_mom.cluster_id, Some(4));
    assert!(!not_mom.earlier);
    assert!(!face_at(s, l.c, 2).earlier);
    // What is new is the new detector's to group.
    let unclustered: Vec<_> = s
        .all_face_embeddings()
        .unwrap()
        .into_iter()
        .filter(|f| f.cluster_id.is_none())
        .collect();
    assert_eq!(unclustered.len(), 2);
    assert!(s.photos_needing_faces(1, 10).unwrap().is_empty());

    // Until they are grouped, a share that leaves Mom out holds back every
    // photo with a face not yet known to be someone else's: d's stranger.
    assert_eq!(shares(&l).1, vec![l.c], "between finding and grouping");
    for f in &unclustered {
        s.assign_cluster(f.id, 3).unwrap();
    }

    // And after: the same photos still.
    assert_eq!(shares(&l), before, "after the re-detection");
    let e = s.earlier_faces(1).unwrap();
    assert_eq!((e.waiting, e.not_found), (0, 1));
}

#[test]
fn a_new_decoder_carries_people_the_same_way() {
    let l = library();
    let s = &l.store;
    let before = shares(&l);
    s.reprocess_for_decoder(99).unwrap();
    assert_eq!(key_of(s, 1), l.mom);
    assert_eq!(shares(&l), before);
    // The same file, read at the same size.
    s.put_faces_in(l.a, 1, Some((1000, 800)), &[face("[101,99,50,61]", 0.5)])
        .unwrap();
    let mom_a = s.get_face(l.mom_face_a).unwrap().unwrap();
    assert!(mom_a.confirmed && !mom_a.earlier);
    assert_eq!(shares(&l), before);
}

#[test]
fn a_face_found_where_someone_else_was_is_not_theirs() {
    // Mom's earlier face was at the left; the new detector finds only a
    // face at the right. Nothing of Mom's lands on it.
    let l = library();
    let s = &l.store;
    s.adopt_provider(Pass::Faces, "detector-b").unwrap();
    s.put_faces_in(l.b, 1, Some((1000, 800)), &[face("[800,600,40,40]", 0.3)])
        .unwrap();
    let faces = s.faces_for(l.b).unwrap();
    assert_eq!(faces.len(), 2);
    let new = faces.iter().find(|f| !f.earlier).unwrap();
    assert_eq!(new.cluster_id, None);
    assert!(!new.confirmed);
}

#[test]
fn undo_still_reaches_a_carried_face() {
    // Confirming is undone by face id; the id survives the re-detection.
    let l = library();
    let s = &l.store;
    s.adopt_provider(Pass::Faces, "detector-b").unwrap();
    s.put_faces_in(l.a, 1, Some((1000, 800)), &[face("[100,100,50,60]", 0.5)])
        .unwrap();
    s.unconfirm_faces(&[l.mom_face_a]).unwrap();
    assert!(!s.get_face(l.mom_face_a).unwrap().unwrap().confirmed);
    assert!(ids(s.scope_photos(&of(&l.mom)).unwrap()).is_empty());
}

#[test]
fn a_stand_in_s_faces_are_not_carried() {
    // A stand-in's boxes are not anyone's face: a real detector starts
    // clean, and a share of someone it named fails closed, as when faces
    // are turned off.
    let store = SqliteStore::open_in_memory().unwrap();
    store.adopt_provider(Pass::Faces, "mock-faces").unwrap();
    let p = photo(&store, 1);
    scan(&store, p, (100, 100), &[("[0,0,10,10]", 1)]);
    store.name_person(1, "Mom").unwrap();
    let mom = key_of(&store, 1);
    store.adopt_provider(Pass::Faces, "yunet-sface").unwrap();
    assert_eq!(store.face_count().unwrap(), 0);
    assert!(store.named_people().unwrap().is_empty());
    assert!(store.scope_person(&mom).unwrap().is_none());
}

#[test]
fn a_rescan_by_the_same_detector_keeps_its_people_too() {
    // A new pass version re-reads each photo in turn: the person's other
    // faces never left, and this one keeps its place among them.
    let l = library();
    let s = &l.store;
    s.put_faces_in(l.a, 2, Some((1000, 800)), &[face("[100,100,50,60]", 0.5)])
        .unwrap();
    let mom_a = s.get_face(l.mom_face_a).unwrap().unwrap();
    assert_eq!(mom_a.cluster_id, Some(1));
    assert!(mom_a.confirmed);
    // The stranger beside her was the detector's, and went.
    assert_eq!(s.faces_for(l.a).unwrap().len(), 1);
}

#[test]
fn a_new_cluster_never_takes_a_held_number() {
    // Every face of Dad's waits to be found again; a face nobody has seen
    // asks for a fresh cluster — and must not be given Dad's.
    let l = library();
    let s = &l.store;
    s.adopt_provider(Pass::Faces, "detector-b").unwrap();
    let held = s.max_cluster_id().unwrap();
    assert!(held >= 4);
    s.put_faces_in(l.d, 1, Some((1000, 800)), &[face("[0,0,10,10]", 0.1)])
        .unwrap();
    let new = s.faces_for(l.d).unwrap()[0].id;
    let to = s.move_face(new, None, false).unwrap();
    assert!(to > held, "{to} must be above every held number ({held})");
}
