//! More than one relay (spec §9.3): a hub keeps its shares on every relay it
//! is given, so when one goes down its peers collect from another; and a
//! relay added later is brought up to date with everything, since the record
//! of what was left where is kept per relay.

use std::sync::Arc;

use tessera_core::{
    AlbumStore, ContentLevel, MemoryLevel, NewAlbum, Peer, RelayStore, Role, Scope, ShareStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::{
    grant, load_or_create_key, Grant, Hub, HubConfig, Network, Places, Relay, RelayConfig, Size,
};
use tessera_store::SqliteStore;

struct Side {
    hub: Hub<SqliteStore>,
    store: Arc<SqliteStore>,
    dir: tempfile::TempDir,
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
            places: Places {
                thumbs: ThumbnailCache::new(dir.path().join("thumbs"), 256),
                received: dir.path().join("received"),
                mirror: dir.path().join("mirror"),
            },
            network: Network::Loopback,
            port: None,
        },
    )
    .await
    .unwrap();
    Side { hub, store, dir }
}

async fn relay() -> (Relay, tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let relay = Relay::start(
        dir.path(),
        iroh::SecretKey::generate(),
        RelayConfig {
            network: Network::Loopback,
            ..RelayConfig::default()
        },
    )
    .await
    .unwrap();
    let addr = serde_json::to_string(&relay.addr()).unwrap();
    (relay, dir, addr)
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

#[tokio::test]
async fn shares_kept_on_two_relays_survive_one_going_down() {
    let (first, _d1, first_addr) = relay().await;
    let (second, _d2, second_addr) = relay().await;
    let owner = hub("Office").await;
    let peer = hub("Cabin").await;
    let store = owner.store.as_ref();
    store
        .set_relay_addr(Some(&format!("{first_addr};{second_addr}")))
        .unwrap();

    let path = owner.dir.path().join("dock.png");
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([40, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(photo) = Indexer::new(store).ingest_file(&path).unwrap() else {
        panic!("imports");
    };
    let hash = blake3::hash(&std::fs::read(&path).unwrap())
        .to_hex()
        .to_string();
    let album = store.create_album(&NewAlbum::manual("Dock")).unwrap();
    store.add_photo_to_album(album, photo, None).unwrap();
    let (owner_seen, cabin) = pair(&owner, &peer).await;
    let share = grant(
        store,
        Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: cabin.id,
            role: Role::View,
            content: ContentLevel::Full,
            memory: MemoryLevel::None,
            agents: false,
        },
    )
    .unwrap();

    // Published to both: each holds the share whole.
    let report = owner.hub.publish().await.unwrap().unwrap();
    assert!(report.unreachable.is_empty(), "{report:?}");
    for relay in [&first, &second] {
        assert_eq!(
            store
                .relay_blobs(&relay.id(), &Scope::album(album).key())
                .unwrap()
                .len(),
            2
        );
        assert_eq!(store.relay_manifests(&relay.id()).unwrap().len(), 1);
    }
    // The peer learned both, in order.
    let owner_seen = peer.store.get_peer(owner_seen.id).unwrap().unwrap();
    assert_eq!(
        tessera_relay::relay_list(owner_seen.relay_hint.as_deref().unwrap()).len(),
        2
    );

    // The owner goes away; then the first relay does too.
    owner.hub.shutdown().await;
    first.shutdown().await;
    let synced = peer.hub.sync(&owner_seen).await.unwrap().unwrap();
    assert_eq!(synced.shares, 1, "{synced:?}");
    let full = peer
        .hub
        .mirrored_fetch(&owner_seen, share.0, &hash, Size::Full)
        .await
        .unwrap();
    assert_eq!(blake3::hash(&full).to_hex().to_string(), hash);
    second.shutdown().await;
}

#[tokio::test]
async fn a_relay_added_later_is_given_everything() {
    let (first, _d1, first_addr) = relay().await;
    let owner = hub("Office").await;
    let peer = hub("Cabin").await;
    let store = owner.store.as_ref();
    store.set_relay_addr(Some(&first_addr)).unwrap();
    let path = owner.dir.path().join("pier.png");
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([70, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(photo) = Indexer::new(store).ingest_file(&path).unwrap() else {
        panic!("imports");
    };
    let album = store.create_album(&NewAlbum::manual("Pier")).unwrap();
    store.add_photo_to_album(album, photo, None).unwrap();
    let (_, cabin) = pair(&owner, &peer).await;
    grant(
        store,
        Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: cabin.id,
            role: Role::View,
            content: ContentLevel::Thumbnails,
            memory: MemoryLevel::None,
            agents: false,
        },
    )
    .unwrap();
    assert_eq!(owner.hub.publish().await.unwrap().unwrap().uploaded, 1);

    // A second relay, later: it is given what the first already has.
    let (second, _d2, second_addr) = relay().await;
    store
        .set_relay_addr(Some(&format!("{first_addr};{second_addr}")))
        .unwrap();
    owner.hub.publish().await.unwrap().unwrap();
    assert_eq!(
        store
            .relay_blobs(&second.id(), &Scope::album(album).key())
            .unwrap()
            .len(),
        1,
        "the new relay holds the share too"
    );
    assert_eq!(store.relay_manifests(&second.id()).unwrap().len(), 1);
    first.shutdown().await;
    second.shutdown().await;
}
