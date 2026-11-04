//! Turning faces off, as the consent text promises it (Design Law 7): every
//! template, box and name gone — from the tables, from the records that
//! named people, from what agents' calls left in the audit log, and from
//! the database file itself, where a deleted row lingers in free space and
//! in the write-ahead log until the file is rewritten. And the file was
//! never anyone's to read but its owner's.

use tessera_core::{
    BrainStore, ContentHash, FaceStore, NewFace, NewPhoto, PhotoStore, PolicyStore, ShareStore,
};
use tessera_store::SqliteStore;

/// A template no other data would ever spell: 128 floats, as the face
/// pass stores them.
fn template(seed: f32) -> Vec<f32> {
    (0..128)
        .map(|i| 31_337.0 + seed + i as f32 * 0.125)
        .collect()
}

fn bytes_of(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Everything on disk that is the database: the file, its log, its index.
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

#[test]
fn turning_faces_off_leaves_nothing_of_them_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("tessera.db");
    let store = SqliteStore::open(&db).unwrap();
    store.record_face_consent("v1").unwrap();
    let p = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([7; 32]),
            "/lib/a.jpg",
            "image/jpeg",
        ))
        .unwrap();
    // Scanned twice, the way a re-detection would: the first templates
    // were deleted long before turning off, and linger as free space.
    let (first, second) = (template(0.0), template(1.0));
    store
        .put_faces(
            p,
            1,
            &[NewFace {
                bbox: "[11,22,33,44]".into(),
                embedding: first.clone(),
            }],
        )
        .unwrap();
    store
        .put_faces(
            p,
            2,
            &[NewFace {
                bbox: "[11,22,33,44]".into(),
                embedding: second.clone(),
            }],
        )
        .unwrap();
    let f = store.faces_for(p).unwrap()[0].id;
    store.assign_cluster(f, 1).unwrap();
    let name = "Zebediah Quuxworth";
    store.name_person(1, name).unwrap();
    // Two paired hubs: one is Zebediah's, the owner said; the other no one's.
    let key = store.named_people().unwrap()[0].key.clone();
    let his = store
        .pin_peer("aa".repeat(32).as_str(), "Hub one", None)
        .unwrap();
    let nobodys = store
        .pin_peer("bb".repeat(32).as_str(), "Hub two", None)
        .unwrap();
    store.anchor_peer(his, Some(&key)).unwrap();
    store.anchor_peer(nobodys, None).unwrap();
    assert_eq!(store.peer_anchors().unwrap().len(), 2);
    store
        .record_correction(
            "person:1",
            None,
            Some(&format!(r#"{{"name":"{name}"}}"#)),
            Some("owner"),
        )
        .unwrap();
    store
        .record_correction(
            "suggestion:faded:abc",
            None,
            Some(&format!(r#"{{"dismissed":true,"title":"{name}"}}"#)),
            Some("owner"),
        )
        .unwrap();
    store
        .record_correction(
            "suggestion:occasion:123",
            None,
            Some(r#"{"dismissed":true,"title":"Trip"}"#),
            Some("owner"),
        )
        .unwrap();
    store
        .record_correction(
            "place:Fenton",
            None,
            Some(r#"{"label":"Fenton, MI"}"#),
            Some("owner"),
        )
        .unwrap();
    // What agents asked of the face layer, as the audit keeps it.
    store
        .record_audit(
            "claude",
            "label_cluster",
            &format!(r#"{{"cluster_id":1,"name":"{name}"}}"#),
            true,
            true,
        )
        .unwrap();
    store
        .record_audit(
            "claude",
            "record_correction",
            &format!(r#"{{"target":"person:1","after":{{"name":"{name}"}}}}"#),
            false,
            false,
        )
        .unwrap();
    store
        .record_audit(
            "claude",
            "navigate_to",
            r#"{"target":"person:1"}"#,
            true,
            true,
        )
        .unwrap();
    store
        .record_audit("claude", "search_photos", r#"{"query":"lake"}"#, true, true)
        .unwrap();
    store
        .record_audit("claude", "tag_photos", "not json", true, true)
        .unwrap();
    let before = on_disk(&db);
    assert!(
        contains(&before, &bytes_of(&second)),
        "the test can see a template"
    );
    assert!(contains(&before, name.as_bytes()));

    let gone = store.forget_faces().unwrap();
    assert_eq!((gone.faces, gone.names), (1, 1));
    assert!(gone.scrubbed, "nothing else held the database open");

    // Out of every table that said who is who — whose a hub is included;
    // the hubs themselves stay paired.
    assert!(store.peer_anchors().unwrap().is_empty());
    assert_eq!(store.list_peers().unwrap().len(), 2);
    assert!(store.corrections_for("person:").unwrap().is_empty());
    assert!(store
        .corrections_for("suggestion:faded:")
        .unwrap()
        .is_empty());
    assert_eq!(
        store.corrections_for("suggestion:occasion:").unwrap().len(),
        1
    );
    assert_eq!(store.corrections_for("place:").unwrap().len(), 1);
    let audit = store.recent_audit(10).unwrap();
    assert_eq!(audit.len(), 5, "every call stays on the record");
    for entry in &audit {
        match entry.tool.as_str() {
            "label_cluster" | "record_correction" | "navigate_to" => {
                assert!(entry.args_json.contains("forgotten"), "{entry:?}")
            }
            "search_photos" => assert!(entry.args_json.contains("lake")),
            _ => assert_eq!(entry.args_json, "not json"),
        }
    }

    // And out of the file: neither template — the live one nor the one
    // deleted at the re-scan — nor the name, anywhere on disk.
    let after = on_disk(&db);
    for (what, needle) in [
        ("the live template", bytes_of(&second)),
        ("the template deleted at the re-scan", bytes_of(&first)),
        ("the name", name.as_bytes().to_vec()),
        ("the key a hub was anchored by", key.as_bytes().to_vec()),
        ("the box", b"[11,22,33,44]".to_vec()),
    ] {
        assert!(
            !contains(&after, &needle),
            "{what} is still in the database file"
        );
    }
    // What was not about faces is all still there.
    assert_eq!(store.count().unwrap(), 1);
    drop(store);
    let store = SqliteStore::open(&db).unwrap();
    assert_eq!(store.corrections_for("place:").unwrap().len(), 1);
}

#[test]
fn a_rewrite_that_could_not_finish_is_finished_on_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("tessera.db");
    let store = SqliteStore::open(&db).unwrap();
    let p = store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([8; 32]),
            "/lib/b.jpg",
            "image/jpeg",
        ))
        .unwrap();
    let t = template(5.0);
    store
        .put_faces(
            p,
            1,
            &[NewFace {
                bbox: "[1,2,3,4]".into(),
                embedding: t.clone(),
            }],
        )
        .unwrap();
    // Another program reading the library, mid-read, when faces go off:
    // the log cannot be emptied under it.
    let reader = rusqlite::Connection::open(&db).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM face;")
        .unwrap();
    let gone = store.forget_faces().unwrap();
    assert_eq!(gone.faces, 1);
    assert!(!gone.scrubbed, "a reader held the log");
    reader.execute_batch("COMMIT;").unwrap();
    drop(reader);
    drop(store);

    // The next open owes it, and pays.
    let store = SqliteStore::open(&db).unwrap();
    assert_eq!(store.face_count().unwrap(), 0);
    assert!(
        !contains(&on_disk(&db), &bytes_of(&t)),
        "the template is still on disk"
    );
}

#[cfg(unix)]
#[test]
fn the_database_is_its_owners_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let dir = tempfile::tempdir().unwrap();

    // A new library: owner-only from the first byte, its log too.
    let db = dir.path().join("new.db");
    let store = SqliteStore::open(&db).unwrap();
    store
        .insert_photo(&NewPhoto::new(
            ContentHash::from_bytes([9; 32]),
            "/lib/c.jpg",
            "image/jpeg",
        ))
        .unwrap();
    assert_eq!(mode(&db), 0o600);
    let wal = dir.path().join("new.db-wal");
    if wal.exists() {
        assert_eq!(mode(&wal), 0o600);
    }
    drop(store);

    // One others could read, from before: closed to them on open.
    let old = dir.path().join("old.db");
    drop(SqliteStore::open(&old).unwrap());
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o664)).unwrap();
    drop(SqliteStore::open(&old).unwrap());
    assert_eq!(mode(&old), 0o600);

    // And the data directory Tessera makes for itself.
    let data = dir.path().join("share/tessera");
    tessera_core::config::create_private_dir(&data).unwrap();
    assert_eq!(mode(&data), 0o700);
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o775)).unwrap();
    tessera_core::config::create_private_dir(&data).unwrap();
    assert_eq!(mode(&data), 0o700);
}
