//! Sharing by person (spec §9.2, Design Law 7): a peer receives the photos
//! the owner confirmed show someone, and nothing of the face layer itself;
//! leaving someone out fails closed; and when the faces go, so does every
//! person a share named — never onto someone else.

use std::sync::Arc;

use tessera_core::{
    ContentLevel, FaceStore, MemoryLevel, NewFace, PhotoId, Role, Scope, Selection, ShareStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::wire::Request;
use tessera_share::{
    grant, load_or_create_key, policy, Grant, Hub, HubConfig, Network, Places, ShareError, Size,
};
use tessera_store::SqliteStore;

struct Side {
    hub: Hub<SqliteStore>,
    store: Arc<SqliteStore>,
    places: Places,
    dir: tempfile::TempDir,
}

async fn hub(name: &str) -> Side {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let key = load_or_create_key(&dir.path().join("hub.key")).unwrap();
    let places = Places {
        thumbs: ThumbnailCache::new(dir.path().join("thumbs"), 256),
        received: dir.path().join("received"),
        mirror: dir.path().join("mirror"),
    };
    let hub = Hub::start(
        store.clone(),
        key,
        HubConfig {
            name: name.into(),
            places: places.clone(),
            network: Network::Loopback,
        },
    )
    .await
    .unwrap();
    Side {
        hub,
        store,
        places,
        dir,
    }
}

/// A real file, imported; its content hash.
fn photo(side: &Side, shade: u8) -> (PhotoId, String) {
    let path = side.dir.path().join(format!("{shade}.png"));
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([shade, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(id) = Indexer::new(side.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("{shade} imports");
    };
    let bytes = std::fs::read(&path).unwrap();
    (id, blake3::hash(&bytes).to_hex().to_string())
}

/// Faces in a photo, one per cluster; the face pass has then seen it.
fn faces(side: &Side, photo: PhotoId, clusters: &[i64]) {
    let new: Vec<NewFace> = clusters
        .iter()
        .map(|c| NewFace {
            bbox: "[3,4,20,20]".into(),
            embedding: vec![*c as f32, 0.5],
        })
        .collect();
    side.store.put_faces(photo, 1, &new).unwrap();
    for (f, c) in side
        .store
        .faces_for(photo)
        .unwrap()
        .into_iter()
        .zip(clusters)
    {
        side.store.assign_cluster(f.id, *c).unwrap();
    }
}

fn refused<T: std::fmt::Debug>(r: Result<T, ShareError>) -> String {
    match r {
        Err(ShareError::Refused(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn a_peer_gets_the_photos_confirmed_to_show_someone_and_nothing_of_their_face() {
    let owner = hub("Office").await;
    let family = hub("Grandma").await;
    let store = owner.store.as_ref();

    let (with_mom, mom_hash) = photo(&owner, 10);
    let (maybe_mom, maybe_hash) = photo(&owner, 20);
    let (kid, kid_hash) = photo(&owner, 30);
    let (new_one, new_hash) = photo(&owner, 40);
    faces(&owner, with_mom, &[1]);
    faces(&owner, maybe_mom, &[1, 2]);
    faces(&owner, kid, &[2]);
    store.name_person(1, "Mom").unwrap();
    store.name_person(2, "Kit").unwrap();
    store
        .confirm_faces(1, Some(&[store.faces_for(with_mom).unwrap()[0].id]))
        .unwrap();
    let mom = store
        .named_people()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "Mom")
        .unwrap();
    let kit = store
        .named_people()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "Kit")
        .unwrap();

    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_seen = family.hub.accept_invite(&invite).await.unwrap();
    let family_seen = store.peer_by_endpoint(&family.hub.id()).unwrap().unwrap();
    let share_of = |scope: Scope, name: Option<&str>| {
        grant(
            store,
            Grant {
                name: name.map(str::to_string),
                scope,
                landing: None,
                peer: family_seen.id,
                role: Role::View,
                content: ContentLevel::Full,
                memory: MemoryLevel::Rich,
                agents: false,
            },
        )
        .unwrap()
    };
    let person = |key: &str| Selection {
        person: Some(key.into()),
        ..Selection::default()
    };

    // --- "Photos of Mom". Taking someone in is a new use of the face
    //     layer: not while faces are paused — no agreement on record to the
    //     consent as it reads now.
    let of_mom = |name: Option<&str>| {
        grant(
            store,
            Grant {
                name: name.map(str::to_string),
                scope: Scope {
                    include: vec![person(&mom.key)],
                    exclude: vec![],
                    ..Default::default()
                },
                landing: None,
                peer: family_seen.id,
                role: Role::View,
                content: ContentLevel::Full,
                memory: MemoryLevel::Rich,
                agents: false,
            },
        )
    };
    let paused = of_mom(Some("Mom")).unwrap_err().to_string();
    assert!(paused.contains("paused"), "{paused}");
    store
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();
    // And never called by the owner's name for her unless they write it:
    // the peer sees a share's name.
    let unnamed = of_mom(None).unwrap_err().to_string();
    assert!(unnamed.contains("name this share"), "{unnamed}");
    let moms = of_mom(Some("Photos of Mum")).unwrap();
    assert_eq!(
        store.get_share(moms).unwrap().unwrap().name,
        "Photos of Mum"
    );
    let listed = family.hub.remote_list(&owner_seen, moms.0).await.unwrap();
    let got: Vec<&str> = listed.iter().map(|p| p.photo.as_str()).collect();
    assert_eq!(
        got,
        vec![mom_hash.as_str()],
        "only what the owner confirmed"
    );
    // The unconfirmed match cannot be fetched by guessing its hash.
    refused(
        family
            .hub
            .fetch(&owner_seen, moms.0, &maybe_hash, Size::Thumb)
            .await,
    );

    // What the owner's hub actually sends: no key, no face, no box, no
    // cluster — at the richest memory and fullest content there is.
    for request in [Request::Shares, Request::List { share: moms.0 }] {
        let reply =
            policy::answer(store, &owner.places, &family_seen, &request, Vec::new()).unwrap();
        let sent = reply.header.to_string();
        for leak in [
            mom.key.as_str(),
            "bbox",
            "[3,4,20,20]",
            "cluster",
            "face",
            "confirmed",
            "person",
        ] {
            assert!(!sent.contains(leak), "{leak:?} left the hub in {sent}");
        }
    }

    // Confirming her second photo sends it; that is the owner's act.
    store.confirm_faces(1, None).unwrap();
    let listed = family.hub.remote_list(&owner_seen, moms.0).await.unwrap();
    assert_eq!(listed.len(), 2);

    // --- Everything, except the kid. The kid's photos stay home, and so
    //     does the photo the face pass has not looked at yet.
    let everything = Selection {
        folder: Some(owner.dir.path().to_string_lossy().to_string()),
        ..Selection::default()
    };
    let no_kit = share_of(
        Scope {
            include: vec![everything],
            exclude: vec![person(&kit.key)],
            ..Default::default()
        },
        Some("Office photos"),
    );
    let got: Vec<String> = family
        .hub
        .remote_list(&owner_seen, no_kit.0)
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.photo)
        .collect();
    assert_eq!(
        got,
        vec![mom_hash.clone()],
        "not Kit, not the unchecked one"
    );
    refused(
        family
            .hub
            .fetch(&owner_seen, no_kit.0, &kid_hash, Size::Full)
            .await,
    );
    refused(
        family
            .hub
            .fetch(&owner_seen, no_kit.0, &new_hash, Size::Full)
            .await,
    );
    // Looked at, and nobody in it: now it may go.
    store.put_faces(new_one, 1, &[]).unwrap();
    assert!(family
        .hub
        .fetch(&owner_seen, no_kit.0, &new_hash, Size::Thumb)
        .await
        .is_ok());
    // Looked at, a face found, not yet told apart — the pass stores a
    // batch's faces before it groups them, and the face may be Kit's: it
    // stays home until it is known to be someone else's.
    let (fresh, fresh_hash) = photo(&owner, 50);
    store
        .put_faces(
            fresh,
            1,
            &[NewFace {
                bbox: "[3,4,20,20]".into(),
                embedding: vec![2.0, 0.5],
            }],
        )
        .unwrap();
    refused(
        family
            .hub
            .fetch(&owner_seen, no_kit.0, &fresh_hash, Size::Thumb)
            .await,
    );
    store
        .assign_cluster(store.faces_for(fresh).unwrap()[0].id, 1)
        .unwrap();
    assert!(family
        .hub
        .fetch(&owner_seen, no_kit.0, &fresh_hash, Size::Thumb)
        .await
        .is_ok());

    // --- Faces off. Mom's share holds nobody; the share that left the kid
    //     out holds nothing at all, because nothing can say who is in what.
    store.forget_faces().unwrap();
    assert!(family
        .hub
        .remote_list(&owner_seen, moms.0)
        .await
        .unwrap()
        .is_empty());
    assert!(family
        .hub
        .remote_list(&owner_seen, no_kit.0)
        .await
        .unwrap()
        .is_empty());
    refused(
        family
            .hub
            .fetch(&owner_seen, no_kit.0, &new_hash, Size::Thumb)
            .await,
    );

    // And no new share can name someone who is gone.
    let again = grant(
        store,
        Grant {
            name: None,
            scope: Scope {
                include: vec![person(&mom.key)],
                exclude: vec![],
                ..Default::default()
            },
            landing: None,
            peer: family_seen.id,
            role: Role::View,
            content: ContentLevel::Thumbnails,
            memory: MemoryLevel::None,
            agents: false,
        },
    );
    assert!(again.is_err());
}

#[test]
fn only_a_named_person_can_be_shared() {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open(dir.path().join("t.db")).unwrap();
    let peer = store.pin_peer("peer-key", "Grandma", None).unwrap();
    store.name_person(5, "Mom").unwrap();
    let key = store
        .scope_person(
            &store
                .named_people()
                .unwrap()
                .first()
                .map(|p| p.key.clone())
                .unwrap_or_default(),
        )
        .unwrap();
    // Named but with no faces: not offered, and nothing to share.
    assert!(key.is_none());

    let invented = grant(
        &store,
        Grant {
            name: None,
            scope: Scope {
                include: vec![Selection {
                    person: Some("0123456789abcdef0123456789abcdef".into()),
                    ..Selection::default()
                }],
                exclude: vec![],
                ..Default::default()
            },
            landing: None,
            peer,
            role: Role::View,
            content: ContentLevel::Thumbnails,
            memory: MemoryLevel::None,
            agents: false,
        },
    );
    assert!(invented
        .unwrap_err()
        .to_string()
        .contains("no longer known"));
}
