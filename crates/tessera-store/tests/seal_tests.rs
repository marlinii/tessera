//! Face templates sealed at rest (Design Law 7): on disk they are
//! ciphertext under a key the library does not keep; without that key no
//! template is written or read; a library from before sealing is sealed in
//! place and the clear templates scrubbed from the file; and a lost key
//! loses only the templates, never who the owner said is who.

use tessera_core::{ContentHash, FaceStore, NewFace, NewPhoto, PhotoId, PhotoStore};
use tessera_store::{FaceKey, SqliteStore};

fn template(seed: f32) -> Vec<f32> {
    (0..128)
        .map(|i| 27_182.0 + seed + i as f32 * 0.25)
        .collect()
}

fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn on_disk(db: &std::path::Path) -> Vec<u8> {
    let mut all = Vec::new();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut path = db.as_os_str().to_owned();
        path.push(suffix);
        if let Ok(b) = std::fs::read(&path) {
            all.extend(b);
        }
    }
    all
}

fn has(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn photo(store: &SqliteStore, seed: u8) -> PhotoId {
    store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([seed; 32]),
            format!("/lib/{seed}.jpg"),
            "image/jpeg",
        ))
        .unwrap()
}

fn scan(store: &SqliteStore, p: PhotoId, t: &[f32]) -> tessera_core::Result<()> {
    store.put_faces(
        p,
        1,
        &[NewFace {
            bbox: "[10,10,40,40]".into(),
            embedding: t.to_vec(),
        }],
    )
}

#[test]
fn sealed_templates_are_ciphertext_on_disk_and_need_their_key() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("tessera.db");
    let store = SqliteStore::open(&db).unwrap();
    let key = FaceKey::generate().unwrap();
    let hex = key.to_hex();
    assert_eq!(store.install_face_key(key).unwrap(), 0);
    assert!(store.faces_sealed().unwrap());
    let id = store.face_key_id().unwrap();
    assert_eq!(store.face_key_id().unwrap(), id, "one name, kept");

    let p = photo(&store, 1);
    let t = template(0.0);
    scan(&store, p, &t).unwrap();
    // The face pass reads it back as it was…
    let got = store.all_face_embeddings().unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].embedding, t);
    // …and the file holds none of it.
    assert!(!has(&on_disk(&db), &bytes_of(&t)[..64]));

    // No key loaded: nothing written, nothing read — never in the clear.
    store.drop_face_key();
    assert!(store.all_face_embeddings().is_err());
    let other = photo(&store, 2);
    assert!(scan(&store, other, &template(1.0)).is_err());
    assert!(store.faces_for(other).unwrap().is_empty());
    // What needs no template still works: whose faces they are.
    store.assign_cluster(got[0].id, 1).unwrap();
    store.name_person(1, "Ada").unwrap();
    assert_eq!(store.person_photos(1).unwrap(), vec![p]);

    // A new process, the same key from the keychain: back as it was.
    drop(store);
    let store = SqliteStore::open(&db).unwrap();
    assert!(
        store.all_face_embeddings().is_err(),
        "sealed across restarts"
    );
    assert!(
        store
            .install_face_key(FaceKey::generate().unwrap())
            .is_err(),
        "not its key"
    );
    assert!(!store.face_key_loaded());
    store
        .install_face_key(FaceKey::from_hex(&hex).unwrap())
        .unwrap();
    assert_eq!(store.all_face_embeddings().unwrap()[0].embedding, t);
}

#[test]
fn a_library_from_before_sealing_is_sealed_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("tessera.db");
    let store = SqliteStore::open(&db).unwrap();
    let p = photo(&store, 3);
    let t = template(2.0);
    scan(&store, p, &t).unwrap();
    assert!(!store.faces_sealed().unwrap());
    assert!(
        has(&on_disk(&db), &bytes_of(&t)[..64]),
        "in the clear before"
    );

    assert_eq!(
        store
            .install_face_key(FaceKey::generate().unwrap())
            .unwrap(),
        1
    );
    assert_eq!(store.all_face_embeddings().unwrap()[0].embedding, t);
    // Sealed, and the clear copy scrubbed from the file and its log.
    assert!(
        !has(&on_disk(&db), &bytes_of(&t)[..64]),
        "in the clear after"
    );
}

#[test]
fn a_lost_key_loses_the_templates_and_keeps_the_people() {
    let store = SqliteStore::open_in_memory().unwrap();
    store
        .install_face_key(FaceKey::generate().unwrap())
        .unwrap();
    let (a, b) = (photo(&store, 4), photo(&store, 5));
    scan(&store, a, &template(3.0)).unwrap();
    scan(&store, b, &template(4.0)).unwrap();
    let fa = store.faces_for(a).unwrap()[0].id;
    let fb = store.faces_for(b).unwrap()[0].id;
    store.assign_cluster(fa, 1).unwrap();
    store.assign_cluster(fb, 2).unwrap();
    store.name_person(1, "Ada").unwrap();

    store.face_templates_lost().unwrap();
    // Ada's face waits, earlier, to be found again; the stranger is gone;
    // every photo is due again.
    let waiting = store.faces_for(a).unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].earlier);
    assert_eq!(waiting[0].cluster_id, Some(1));
    assert!(store.faces_for(b).unwrap().is_empty());
    assert_eq!(store.photos_needing_faces(1, 10).unwrap().len(), 2);
    // Under a new key the pass finds her again, and she is still Ada.
    store
        .install_face_key(FaceKey::generate().unwrap())
        .unwrap();
    scan(&store, a, &template(3.5)).unwrap();
    let found = store.faces_for(a).unwrap();
    assert_eq!(found[0].id, fa);
    assert!(!found[0].earlier);
    assert_eq!(store.person_photos(1).unwrap(), vec![a]);
}

#[test]
fn turning_faces_off_forgets_the_sealing() {
    let store = SqliteStore::open_in_memory().unwrap();
    store
        .install_face_key(FaceKey::generate().unwrap())
        .unwrap();
    let id = store.face_key_id().unwrap();
    store.forget_faces().unwrap();
    assert!(!store.faces_sealed().unwrap());
    assert!(!store.face_key_loaded());
    assert_ne!(store.face_key_id().unwrap(), id, "a new key, by a new name");
}
