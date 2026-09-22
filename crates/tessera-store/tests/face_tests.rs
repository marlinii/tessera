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

    // A rescan replaces the photo's faces (they return unclustered).
    store
        .put_faces(p2, 2, &[face("[9,9,10,10]", &[0.5, 0.5])])
        .unwrap();
    assert_eq!(store.faces_for(p2).unwrap().len(), 1);
    assert!(store.faces_for(p2).unwrap()[0].cluster_id.is_none());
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
