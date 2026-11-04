//! Whose a paired hub is (spec §9.3, "a pairing anchors naturally to a
//! contact"): said by the owner, naming the person by their stable key, so
//! it follows them through a merge and names no one once they are unnamed.

use tessera_core::{ContentHash, FaceStore, NewFace, NewPhoto, PeerId, PhotoStore, ShareStore};
use tessera_store::SqliteStore;

fn person(store: &SqliteStore, seed: u8, cluster: i64, name: &str) -> String {
    let p = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            format!("/lib/{seed}.jpg"),
            "image/jpeg",
        ))
        .unwrap();
    store
        .put_faces(
            p,
            1,
            &[NewFace {
                bbox: "[0,0,10,10]".into(),
                embedding: vec![seed as f32; 4],
            }],
        )
        .unwrap();
    let f = store.faces_for(p).unwrap()[0].id;
    store.assign_cluster(f, cluster).unwrap();
    store.name_person(cluster, name).unwrap();
    store
        .named_people()
        .unwrap()
        .into_iter()
        .find(|n| n.cluster_id == cluster)
        .unwrap()
        .key
}

fn peer(store: &SqliteStore, n: u8, name: &str) -> PeerId {
    store
        .pin_peer(&format!("{n:02x}").repeat(32), name, None)
        .unwrap()
}

#[test]
fn a_hub_is_someones_through_a_merge_and_no_ones_once_they_are_unnamed() {
    let store = SqliteStore::open_in_memory().unwrap();
    let laura = person(&store, 1, 10, "Laura");
    let _aunt = person(&store, 2, 20, "Aunt L");
    let hub = peer(&store, 1, "Laura's laptop");

    // Nobody named that: refused, nothing recorded.
    assert!(store.anchor_peer(hub, Some("not-a-key")).is_err());
    assert!(store.peer_anchors().unwrap().is_empty());

    store.anchor_peer(hub, Some(&laura)).unwrap();
    let anchors = store.peer_anchors().unwrap();
    assert_eq!(anchors.len(), 1);
    let who = anchors[0].person.as_ref().unwrap();
    assert_eq!((who.cluster_id, who.name.as_str()), (10, "Laura"));

    // Laura turns out to be Aunt L: merged, the hub follows.
    store.merge_people(10, 20).unwrap();
    let who = store.peer_anchors().unwrap()[0].person.clone().unwrap();
    assert_eq!((who.cluster_id, who.name.as_str()), (20, "Aunt L"));

    // Unnamed: the hub is no one's now — not someone else's.
    store.unname_person(20).unwrap();
    assert!(store.peer_anchors().unwrap().is_empty());
}

#[test]
fn none_of_them_is_remembered_and_unpairing_forgets_it_all() {
    let store = SqliteStore::open_in_memory().unwrap();
    let hub = peer(&store, 2, "Stranger");
    store.anchor_peer(hub, None).unwrap();
    let anchors = store.peer_anchors().unwrap();
    assert_eq!(anchors.len(), 1);
    assert!(anchors[0].person.is_none(), "said: none of them");
    store.unanchor_peer(hub).unwrap();
    assert!(store.peer_anchors().unwrap().is_empty(), "asked again");

    let laura = person(&store, 3, 30, "Laura");
    let hers = peer(&store, 3, "Laura");
    store.anchor_peer(hers, Some(&laura)).unwrap();
    store.unpair_peer(hers).unwrap();
    assert!(store.peer_anchors().unwrap().is_empty());
}
