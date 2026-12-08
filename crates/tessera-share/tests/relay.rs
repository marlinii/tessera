//! Sharing while the owner is offline, end to end over real iroh connections
//! on this machine: the owner leaves its shares on a relay, goes away, and
//! its peers still look through them, contribute to them, and lose them
//! when they are revoked (spec §9.3).

use std::sync::Arc;

use tessera_core::{
    AlbumStore, ContentHash, ContentLevel, Location, MemoryLevel, NewAlbum, Peer, PhotoId,
    PhotoStore, RelayStore, Role, Scope, SensitivityTier, ShareStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_relay::{bind, Mailbox};
use tessera_share::{
    load_or_create_key, Hub, HubConfig, Network, Places, Relay, RelayConfig, ShareError, Size,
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

async fn start(store: Arc<SqliteStore>, dir: &std::path::Path, name: &str) -> Hub<SqliteStore> {
    let key = load_or_create_key(&dir.join("hub.key")).unwrap();
    Hub::start(
        store,
        key,
        HubConfig {
            name: name.into(),
            places: places(dir),
            network: Network::Loopback,
            port: None,
        },
    )
    .await
    .unwrap()
}

async fn hub(name: &str) -> Side {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let hub = start(store.clone(), dir.path(), name).await;
    Side { hub, store, dir }
}

/// A real image file in `dir`, distinct per `shade`, imported into `store`
/// the way a scan would.
fn photo(store: &SqliteStore, dir: &std::path::Path, shade: u8, name: &str) -> (PhotoId, Vec<u8>) {
    let path = dir.join(name);
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([shade, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(id) = Indexer::new(store).ingest_file(&path).unwrap() else {
        panic!("{name} imports");
    };
    (id, std::fs::read(&path).unwrap())
}

fn hash_of(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn refused(result: Result<impl std::fmt::Debug, ShareError>) -> String {
    match result {
        Err(ShareError::Refused(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Pair `peer` with `owner`, the way the app does: the peer redeems the
/// owner's invite. Returns (the owner as the peer sees it, the peer as the
/// owner sees it).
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

/// Does `needle` appear anywhere in `haystack`?
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn peers_look_through_contribute_to_and_lose_a_share_while_the_owner_is_offline() {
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

    let owner = hub("Marlin's hub").await;
    let crew = hub("Crew truck").await;
    let viewer = hub("Aunt Laura").await;
    let store = owner.store.as_ref();

    // --- The album: one shareable photo, one held back as sensitive.
    let (plain, plain_bytes) = photo(&owner.store, owner.dir.path(), 10, "pole.png");
    let (sensitive, sensitive_bytes) = photo(&owner.store, owner.dir.path(), 30, "license.png");
    store
        .set_location(
            plain,
            &Location {
                place_name: Some("Sauget".into()),
                admin_area: Some("St. Clair County, Illinois".into()),
                ..Location::default()
            },
        )
        .unwrap();
    store
        .set_sensitivity(sensitive, SensitivityTier::Sensitive)
        .unwrap();
    let album = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    store.add_photo_to_album(album, plain, None).unwrap();
    store.add_photo_to_album(album, sensitive, None).unwrap();

    // --- The owner names its relay before pairing; peers learn it there.
    store.set_relay_addr(Some(&relay_addr)).unwrap();
    let (owner_by_crew, crew_seen) = pair(&owner, &crew).await;
    let (owner_by_viewer, viewer_seen) = pair(&owner, &viewer).await;
    assert_eq!(
        owner_by_crew.relay_hint.as_deref(),
        Some(relay_addr.as_str())
    );

    let crew_share = tessera_share::grant(
        store,
        tessera_share::Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: crew_seen.id,
            role: Role::Contribute,
            content: ContentLevel::Full,
            memory: MemoryLevel::Facts,
            agents: false,
        },
    )
    .unwrap();
    let viewer_share = tessera_share::grant(
        store,
        tessera_share::Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: viewer_seen.id,
            role: Role::View,
            content: ContentLevel::Thumbnails,
            memory: MemoryLevel::None,
            agents: false,
        },
    )
    .unwrap();

    // --- Publish: one preview and one original (the sensitive photo is not
    //     there at all), and a manifest each.
    let report = owner.hub.publish().await.unwrap().expect("a relay is set");
    assert_eq!(report.collections, 1);
    assert_eq!(report.uploaded, 2, "{report:?}");
    assert_eq!(report.manifests, 2);
    // Nothing changed, nothing is sent again.
    let again = owner.hub.publish().await.unwrap().unwrap();
    assert_eq!((again.uploaded, again.manifests), (0, 0), "{again:?}");

    // --- The relay can read none of it: no pixels, no content hash, no
    //     place, no album name, in anything it stored.
    let held = std::fs::read(relay_dir.path().join("relay.db")).unwrap();
    let wal = std::fs::read(relay_dir.path().join("relay.db-wal")).unwrap_or_default();
    for stored in [&held, &wal] {
        assert!(!contains(stored, &plain_bytes[8..72]), "pixels");
        assert!(!contains(stored, hash_of(&plain_bytes).as_bytes()), "hash");
        assert!(!contains(stored, b"Sauget"), "place");
        assert!(!contains(stored, b"Job 42"), "album name");
    }

    // --- The owner goes offline.
    let Side {
        hub: first,
        store: owner_store,
        dir: owner_dir,
    } = owner;
    let store = owner_store.as_ref();
    first.shutdown().await;
    assert!(matches!(
        crew.hub.remote_shares(&owner_by_crew).await,
        Err(ShareError::Transport(_))
    ));

    // The crew collects from the relay and looks through the album.
    let synced = crew.hub.sync(&owner_by_crew).await.unwrap().unwrap();
    assert_eq!((synced.shares, synced.previews), (1, 1), "{synced:?}");
    let mirror = crew.hub.mirror();
    let manifests = mirror.manifests(&owner_by_crew).unwrap();
    assert_eq!(manifests.len(), 1);
    let m = &manifests[0];
    assert_eq!(m.share.id, crew_share.0);
    assert_eq!(m.share.name.as_deref(), Some("Job 42"));
    assert_eq!(m.photos.len(), 1, "the sensitive photo is absent");
    assert_eq!(m.photos[0].photo.photo, hash_of(&plain_bytes));
    assert_eq!(m.photos[0].photo.place.as_deref(), Some("Sauget"));
    assert!(!m
        .photos
        .iter()
        .any(|p| p.photo.photo == hash_of(&sensitive_bytes)));

    let thumb = crew
        .hub
        .mirrored_fetch(
            &owner_by_crew,
            crew_share.0,
            &hash_of(&plain_bytes),
            Size::Thumb,
        )
        .await
        .unwrap();
    assert!(image::load_from_memory(&thumb).is_ok());
    // The original comes from the relay on demand, byte for byte.
    let full = crew
        .hub
        .mirrored_fetch(
            &owner_by_crew,
            crew_share.0,
            &hash_of(&plain_bytes),
            Size::Full,
        )
        .await
        .unwrap();
    assert_eq!(full, plain_bytes);

    // The viewer gets previews and no facts, and holds no key for originals.
    viewer.hub.sync(&owner_by_viewer).await.unwrap().unwrap();
    let seen = viewer.hub.mirror().manifests(&owner_by_viewer).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].photos[0].photo.place, None, "no facts on this dial");
    assert!(seen[0].photos[0].full.is_none());
    assert!(seen[0].keys.iter().all(|k| k.original.is_none()));
    assert_eq!(
        refused(
            viewer
                .hub
                .mirrored_fetch(
                    &owner_by_viewer,
                    viewer_share.0,
                    &hash_of(&plain_bytes),
                    Size::Full
                )
                .await
        ),
        "this share carries previews only"
    );
    // Even reaching past its manifest to the relay, the viewer cannot open
    // an original: it can fetch the sealed bytes, and has no key for them.
    let full_ref = m.photos[0].full.clone().unwrap();
    let peek = Mailbox::new(
        bind(
            load_or_create_key(&viewer.dir.path().join("hub.key")).unwrap(),
            Network::Loopback,
        )
        .await
        .unwrap(),
        relay.addr(),
    );
    let sealed = peek
        .get(
            &owner_by_viewer.endpoint,
            m.queue.as_deref().unwrap(),
            &full_ref.name,
        )
        .await
        .unwrap();
    assert!(!contains(&sealed, &plain_bytes[8..72]));

    // --- The crew contributes while the owner is away.
    let (_, crew_bytes) = photo(&crew.store, crew.dir.path(), 50, "IMG_0001.png");
    let queued = crew
        .hub
        .queue_contribution(&owner_by_crew, crew_share.0, "IMG_0001.png", &crew_bytes)
        .await
        .unwrap();
    assert_eq!(queued, hash_of(&crew_bytes));
    // A viewer may not: the relay will not take it into the inbox.
    let (_, viewer_bytes) = photo(&viewer.store, viewer.dir.path(), 60, "mine.png");
    assert_eq!(
        refused(
            viewer
                .hub
                .queue_contribution(&owner_by_viewer, viewer_share.0, "mine.png", &viewer_bytes)
                .await
        ),
        "no such queue"
    );

    // --- The owner comes back, and imports it on its next publish.
    let owner_hub = start(owner_store.clone(), owner_dir.path(), "Marlin's hub").await;
    let report = owner_hub.publish().await.unwrap().unwrap();
    assert_eq!(report.contributions, 1, "{report:?}");
    let received = store
        .find_by_content_hash(&ContentHash::from_hex(&queued).unwrap())
        .unwrap()
        .expect("the owner's library holds it");
    assert!(store.album_photos(album).unwrap().contains(&received.id));
    assert_eq!(
        store.contributed_by(received.id).unwrap(),
        Some(crew_seen.id)
    );
    let audit = store.peer_audit(crew_seen.id, 50).unwrap();
    assert!(audit
        .iter()
        .any(|e| e.request == "contribute" && e.allowed && e.detail.starts_with("via the relay")));
    // The contribution is a photo in the album now, so it went up too.
    assert_eq!(report.uploaded, 2, "{report:?}");

    // --- Revoking the viewer: a new epoch, the viewer shut out.
    let epoch_before = store
        .relay_collection(&Scope::album(album).key())
        .unwrap()
        .unwrap()
        .epoch;
    assert!(store.revoke_share(viewer_share).unwrap());
    let report = owner_hub.publish().await.unwrap().unwrap();
    assert_eq!((report.rotated, report.withdrawn), (1, 1), "{report:?}");
    let collection = store
        .relay_collection(&Scope::album(album).key())
        .unwrap()
        .unwrap();
    assert_eq!(collection.epoch, epoch_before + 1);
    let epochs = store.relay_epochs(&Scope::album(album).key()).unwrap();
    assert_ne!(epochs[0].preview_key, epochs[1].preview_key);

    // The viewer's next sync takes the share away on its side too, and the
    // relay no longer serves it the album.
    let gone = viewer.hub.sync(&owner_by_viewer).await.unwrap().unwrap();
    assert_eq!((gone.shares, gone.removed), (0, 1), "{gone:?}");
    assert!(viewer
        .hub
        .mirror()
        .manifests(&owner_by_viewer)
        .unwrap()
        .is_empty());
    assert_eq!(
        peek.get(&owner_by_viewer.endpoint, &collection.queue, &full_ref.name)
            .await
            .map_err(ShareError::from)
            .map(|_| ())
            .unwrap_err()
            .to_string(),
        "refused: no such queue"
    );

    // What is added after the rotation is sealed under keys the viewer
    // never held; the crew is handed them.
    let (late, _) = photo(store, owner_dir.path(), 70, "later.png");
    store.add_photo_to_album(album, late, None).unwrap();
    owner_hub.publish().await.unwrap().unwrap();
    crew.hub.sync(&owner_by_crew).await.unwrap().unwrap();
    let m = crew
        .hub
        .mirror()
        .manifest(&owner_by_crew, crew_share.0)
        .unwrap()
        .unwrap();
    assert_eq!(m.keys.len(), 2, "the crew holds both epochs");
    let newest = m
        .photos
        .iter()
        .filter_map(|p| p.thumb.as_ref())
        .map(|b| b.epoch)
        .max();
    assert_eq!(newest, Some(collection.epoch));
    assert_eq!(m.photos.len(), 3);

    // --- Revoking the last share takes the album off the relay entirely.
    assert!(store.revoke_share(crew_share).unwrap());
    let report = owner_hub.publish().await.unwrap().unwrap();
    assert_eq!(report.collections, 0);
    assert!(store
        .relay_collection(&Scope::album(album).key())
        .unwrap()
        .is_none());
    let gone = crew.hub.sync(&owner_by_crew).await.unwrap().unwrap();
    assert_eq!(gone.removed, 1);
    let (used, _) = Mailbox::new(
        bind(
            load_or_create_key(&owner_dir.path().join("hub.key")).unwrap(),
            Network::Loopback,
        )
        .await
        .unwrap(),
        relay.addr(),
    )
    .usage()
    .await
    .unwrap();
    assert_eq!(used, 0, "nothing of the owner's is left on the relay");

    owner_hub.shutdown().await;
    relay.shutdown().await;
}
