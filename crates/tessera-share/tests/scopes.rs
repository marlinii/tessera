//! Shares wider and narrower than one album (spec §9.2): a scope of
//! albums, places, dates, tags and folders, less its exclusions — decided
//! on the owner's hub at the moment of asking, never past what is held back
//! from sharing, and never described to the peer.

use std::sync::Arc;

use tessera_core::{
    AlbumStore, ContentLevel, Error, Location, MemoryLevel, NewAlbum, Peer, PeerId, PhotoId,
    PhotoStore, RelayStore, Role, Scope, Selection, ShareStore, TagStore, VaultStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::wire::Request;
use tessera_share::{
    grant, load_or_create_key, Grant, Hub, HubConfig, Network, Places, Relay, RelayConfig,
    ShareError, Size,
};
use tessera_store::SqliteStore;

struct Side {
    hub: Hub<SqliteStore>,
    store: Arc<SqliteStore>,
    dir: tempfile::TempDir,
}

fn places(dir: &std::path::Path) -> Places {
    Places {
        thumbs: ThumbnailCache::new(dir.join("thumbs"), 256),
        received: dir.join("received"),
        mirror: dir.join("mirror"),
    }
}

async fn hub(name: &str) -> Side {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let key = load_or_create_key(&dir.path().join("hub.key")).unwrap();
    let hub = Hub::start(
        store.clone(),
        key,
        HubConfig {
            name: name.into(),
            places: places(dir.path()),
            network: Network::Loopback,
            port: None,
        },
    )
    .await
    .unwrap();
    Side { hub, store, dir }
}

fn photo(side: &Side, shade: u8, name: &str) -> (PhotoId, String) {
    let path = side.dir.path().join(name);
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([shade, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(id) = Indexer::new(side.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("{name} imports");
    };
    let bytes = std::fs::read(&path).unwrap();
    (id, blake3::hash(&bytes).to_hex().to_string())
}

fn town(store: &SqliteStore, id: PhotoId, name: &str) {
    store
        .set_location(
            id,
            &Location {
                place_name: Some(name.into()),
                admin_area: Some("St. Clair County, Illinois".into()),
                ..Location::default()
            },
        )
        .unwrap();
}

async fn pair(owner: &Side, peer: &Side) -> (Peer, Peer) {
    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_seen = peer.hub.accept_invite(&invite).await.unwrap();
    let peer_seen = owner
        .store
        .peer_by_endpoint(&peer.hub.id())
        .unwrap()
        .unwrap();
    (owner_seen, peer_seen)
}

fn refused(result: Result<impl std::fmt::Debug, ShareError>) -> String {
    match result {
        Err(ShareError::Refused(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn view(peer: PeerId, scope: Scope) -> Grant {
    Grant {
        name: None,
        scope,
        landing: None,
        peer,
        role: Role::View,
        content: ContentLevel::Full,
        memory: MemoryLevel::Facts,
        agents: false,
    }
}

#[tokio::test]
async fn a_place_less_a_tag_is_what_the_peer_sees_and_nothing_else() {
    let owner = hub("Owner").await;
    let crew = hub("Crew").await;
    let store = owner.store.as_ref();

    // Belleville: one to share, one the owner tagged private, one vaulted.
    // Sauget: not in the scope at all.
    let (pole, pole_hash) = photo(&owner, 10, "pole.png");
    let (private, private_hash) = photo(&owner, 20, "private.png");
    let (vaulted, vaulted_hash) = photo(&owner, 30, "vaulted.png");
    let (elsewhere, elsewhere_hash) = photo(&owner, 40, "elsewhere.png");
    for id in [pole, private, vaulted] {
        town(store, id, "Belleville");
    }
    town(store, elsewhere, "Sauget");
    store.add_user_tag(private, "private").unwrap();
    let vault = store.create_vault("Paperwork").unwrap();
    store.put_in_vault(vaulted, Some(vault)).unwrap();

    let (owner_seen, crew_seen) = pair(&owner, &crew).await;
    let share = grant(
        store,
        view(
            crew_seen.id,
            Scope {
                include: vec![Selection {
                    place: Some("Belleville".into()),
                    ..Selection::default()
                }],
                exclude: vec![Selection {
                    tag: Some("private".into()),
                    ..Selection::default()
                }],
                ..Default::default()
            },
        ),
    )
    .unwrap();

    let shares = crew.hub.remote_shares(&owner_seen).await.unwrap();
    assert_eq!(shares.len(), 1);
    assert_eq!(
        shares[0].name.as_deref(),
        Some("Belleville"),
        "named from what it takes in"
    );
    assert_eq!(
        shares[0].photos, 1,
        "the private and the vaulted are absent, not refused"
    );
    let listed = crew.hub.remote_list(&owner_seen, share.0).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].photo, pole_hash);

    // Knowing a hash is no way in, whichever reason keeps it out.
    for hash in [&private_hash, &vaulted_hash, &elsewhere_hash] {
        assert_eq!(
            refused(
                crew.hub
                    .fetch(&owner_seen, share.0, hash, Size::Thumb)
                    .await
            ),
            "no such photo"
        );
    }
    assert!(crew
        .hub
        .fetch(&owner_seen, share.0, &pole_hash, Size::Full)
        .await
        .is_ok());

    // The scope never leaves the hub: what it leaves out would say what is
    // being kept back.
    let answer = tessera_share::policy::answer(
        store,
        &places(owner.dir.path()),
        &crew_seen,
        &Request::Shares,
        Vec::new(),
    )
    .unwrap();
    let said = answer.header.to_string();
    assert!(!said.contains("private"), "{said}");
    assert!(!said.contains("scope"), "{said}");

    // Decided at the moment of asking: the scope follows the library.
    let (later, later_hash) = photo(&owner, 50, "later.png");
    town(store, later, "Belleville");
    store.add_user_tag(pole, "private").unwrap();
    let listed = crew.hub.remote_list(&owner_seen, share.0).await.unwrap();
    assert_eq!(
        listed.iter().map(|p| p.photo.clone()).collect::<Vec<_>>(),
        vec![later_hash]
    );
    assert_eq!(
        refused(
            crew.hub
                .fetch(&owner_seen, share.0, &pole_hash, Size::Thumb)
                .await
        ),
        "no such photo"
    );

    owner.hub.shutdown().await;
    crew.hub.shutdown().await;
}

#[test]
fn a_grant_is_checked_before_it_is_kept() {
    let store = SqliteStore::open_in_memory().unwrap();
    let peer = store.pin_peer(&"ab".repeat(32), "Crew", None).unwrap();
    let job = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    let other = store.create_album(&NewAlbum::manual("Other")).unwrap();
    let belleville = Selection {
        place: Some("Belleville".into()),
        ..Selection::default()
    };
    let invalid = |r: tessera_core::Result<_>| match r {
        Err(Error::InvalidData(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    };

    // Contributions need somewhere to land, inside the share.
    let mut g = view(
        peer,
        Scope {
            include: vec![belleville.clone()],
            exclude: vec![],
            ..Default::default()
        },
    );
    g.role = Role::Contribute;
    assert!(invalid(grant(&store, g.clone())).contains("album for them to land in"));
    g.landing = Some(job);
    assert!(invalid(grant(&store, g.clone())).contains("album the share takes in"));
    g.scope.include.push(Selection::album(job));
    let id = grant(&store, g).unwrap();
    assert_eq!(store.get_share(id).unwrap().unwrap().landing, Some(job));

    // A contributing album share lands in its album without being told.
    let mut g = view(peer, Scope::album(job));
    g.role = Role::Contribute;
    let id = grant(&store, g).unwrap();
    assert_eq!(store.get_share(id).unwrap().unwrap().landing, Some(job));

    // An album that is not there, in or out.
    let missing = tessera_core::AlbumId(999);
    assert!(matches!(
        grant(&store, view(peer, Scope::album(missing))),
        Err(Error::NotFound { .. })
    ));
    let out = Scope {
        include: vec![belleville.clone()],
        exclude: vec![Selection::album(missing)],
        ..Default::default()
    };
    assert!(matches!(
        grant(&store, view(peer, out)),
        Err(Error::NotFound { .. })
    ));

    // Nothing taken in.
    assert!(invalid(grant(&store, view(peer, Scope::default()))).contains("take something in"));

    // A made-up name says what is taken in — never what is left out, and
    // never a whole path.
    const MAY_1: i64 = 1_714_521_600_000;
    let scope = Scope {
        include: vec![
            Selection::album(job),
            Selection {
                place: Some("Belleville".into()),
                taken_from: Some(MAY_1),
                taken_to: Some(MAY_1 + 31 * 86_400_000),
                ..Selection::default()
            },
            Selection {
                folder: Some("/home/marlin/Field/2024/".into()),
                ..Selection::default()
            },
        ],
        exclude: vec![
            Selection::album(other),
            Selection {
                tag: Some("private".into()),
                ..Selection::default()
            },
        ],
        ..Default::default()
    };
    let id = grant(&store, view(peer, scope)).unwrap();
    assert_eq!(
        store.get_share(id).unwrap().unwrap().name,
        "Job 42 + Belleville, May 2024 + 2024"
    );
    // And the owner's own name wins.
    let mut g = view(peer, Scope::album(job));
    g.name = Some("  Pole transfers ".into());
    let id = grant(&store, g).unwrap();
    assert_eq!(store.get_share(id).unwrap().unwrap().name, "Pole transfers");
}

#[tokio::test]
async fn a_narrower_share_of_an_album_is_sealed_under_keys_of_its_own() {
    let relay_dir = tempfile::tempdir().unwrap();
    let relay = Relay::start(
        relay_dir.path(),
        iroh::SecretKey::generate(),
        RelayConfig {
            network: Network::Loopback,
            ..RelayConfig::default()
        },
    )
    .await
    .unwrap();
    let relay_addr = serde_json::to_string(&relay.addr()).unwrap();

    let owner = hub("Owner").await;
    let spouse = hub("Spouse").await;
    let aunt = hub("Aunt").await;
    let store = owner.store.as_ref();
    let (kept, kept_hash) = photo(&owner, 10, "beach.png");
    let (private, private_hash) = photo(&owner, 20, "bedroom.png");
    store.add_user_tag(private, "private").unwrap();
    let trip = store.create_album(&NewAlbum::manual("Trip")).unwrap();
    store.add_photo_to_album(trip, kept, None).unwrap();
    store.add_photo_to_album(trip, private, None).unwrap();

    store.set_relay_addr(Some(&relay_addr)).unwrap();
    let (_, spouse_seen) = pair(&owner, &spouse).await;
    let (owner_by_aunt, aunt_seen) = pair(&owner, &aunt).await;
    let whole = Scope::album(trip);
    let narrow = Scope {
        include: vec![Selection::album(trip)],
        exclude: vec![Selection {
            tag: Some("private".into()),
            ..Selection::default()
        }],
        ..Default::default()
    }
    .normalised()
    .unwrap();
    grant(store, view(spouse_seen.id, whole.clone())).unwrap();
    let aunt_share = grant(store, view(aunt_seen.id, narrow.clone())).unwrap();

    let report = owner.hub.publish().await.unwrap().expect("a relay is set");
    assert_eq!(
        report.collections, 2,
        "same album, different photos: {report:?}"
    );
    // The whole album: two photos, two renditions each. The narrow one only
    // holds what the aunt may see — so her keys open nothing else.
    assert_eq!(
        store.relay_blobs(&relay.id(), &whole.key()).unwrap().len(),
        4
    );
    assert_eq!(
        store.relay_blobs(&relay.id(), &narrow.key()).unwrap().len(),
        2
    );
    let queues: Vec<String> = store
        .relay_collections()
        .unwrap()
        .into_iter()
        .map(|c| c.queue)
        .collect();
    assert_eq!(queues.len(), 2);
    assert_ne!(queues[0], queues[1]);

    // The owner goes away; the aunt collects what is hers.
    owner.hub.shutdown().await;
    let synced = aunt.hub.sync(&owner_by_aunt).await.unwrap().unwrap();
    assert_eq!(synced.shares, 1);
    let manifests = aunt.hub.mirror().manifests(&owner_by_aunt).unwrap();
    let m = &manifests[0];
    assert_eq!(m.share.id, aunt_share.0);
    assert_eq!(m.share.name.as_deref(), Some("Trip"));
    let hashes: Vec<&str> = m.photos.iter().map(|p| p.photo.photo.as_str()).collect();
    assert_eq!(hashes, vec![kept_hash.as_str()]);
    assert!(!hashes.contains(&private_hash.as_str()));
    let narrow_queue = store
        .relay_collection(&narrow.key())
        .unwrap()
        .unwrap()
        .queue;
    assert_eq!(m.queue.as_deref(), Some(narrow_queue.as_str()));

    spouse.hub.shutdown().await;
    aunt.hub.shutdown().await;
    relay.shutdown().await;
}
