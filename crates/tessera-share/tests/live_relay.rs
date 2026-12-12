//! Two hubs that cannot reach each other directly — behind routers that
//! will not open a port — meet live through the relay one of them runs,
//! with nothing set on either side but that relay (spec §9.3, and the
//! owner's word: decentralized, and it should just work).
//!
//! Every endpoint here has no direct path at all (`Network::Relayed`), so
//! anything that works, works through the relay's live relay.

use std::sync::Arc;
use std::time::Duration;

use tessera_core::{
    AlbumStore, ContentLevel, MemoryLevel, NewAlbum, RelayStore, Role, Scope, ShareStore,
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
            network: Network::Relayed,
            port: None,
        },
    )
    .await
    .unwrap();
    Side { hub, store, dir }
}

#[tokio::test]
async fn hubs_that_cannot_reach_each_other_meet_through_the_owners_relay() {
    let relay_dir = tempfile::tempdir().unwrap();
    let relay = Relay::start(
        relay_dir.path(),
        iroh::SecretKey::generate(),
        RelayConfig {
            network: Network::Relayed,
            ..RelayConfig::default()
        },
    )
    .await
    .unwrap();
    let live = relay
        .live_url()
        .expect("the relay carries live connections");
    // Over TLS, with a certificate of the relay's own.
    assert!(live.starts_with("https://127.0.0.1:"), "{live}");

    let owner = hub("Office").await;
    let peer = hub("Aunt Laura").await;
    // The relay's own address says where it is carried: through itself.
    let mut relay_addr = relay.addr();
    for _ in 0..100 {
        if relay_addr.relay_urls().next().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        relay_addr = relay.addr();
    }
    assert!(relay_addr.relay_urls().next().is_some(), "{relay_addr:?}");
    owner
        .store
        .set_relay_addr(Some(&tessera_relay::relay_address(
            &serde_json::to_string(&relay_addr).unwrap(),
            relay.live_fingerprint().as_deref(),
        )))
        .unwrap();

    // The owner asks its relay, and is carried through it — set by nobody.
    let url = owner.hub.carry_through_relay().await.unwrap().unwrap();
    assert_eq!(
        url.to_string().trim_end_matches('/'),
        live.trim_end_matches('/')
    );
    assert!(owner
        .hub
        .wait_for_home_relay(Duration::from_secs(10))
        .await
        .is_some());

    // A photo, an album, an invite — which now says where the owner is.
    let path = owner.dir.path().join("lake.png");
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([90, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(photo) = Indexer::new(owner.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("imports");
    };
    let hash = blake3::hash(&std::fs::read(&path).unwrap())
        .to_hex()
        .to_string();
    let album = owner.store.create_album(&NewAlbum::manual("Lake")).unwrap();
    owner.store.add_photo_to_album(album, photo, None).unwrap();
    let invite = owner.hub.invite(Duration::from_secs(60)).unwrap();

    // The same invite with the relay's fingerprint taken out: the peer has
    // nothing vouching for the relay's certificate, and will not talk to it
    // — which is what anyone standing in for the relay looks like.
    let mut bare = tessera_share::invite::Invite::decode(&invite).unwrap();
    assert!(bare.relay_tls.is_some(), "the invite vouches for the relay");
    bare.relay_tls = None;
    let stranger = hub("Somebody").await;
    assert!(
        tokio::time::timeout(
            Duration::from_secs(15),
            stranger.hub.accept_invite(&bare.encode())
        )
        .await
        .map_or(true, |r| r.is_err()),
        "talked to a relay nobody vouched for"
    );

    // The peer has no relay of its own and no setting: it pairs, sees the
    // share, and fetches the photo — all of it through the owner's relay,
    // over TLS to the certificate the invite vouched for.
    let owner_seen = peer.hub.accept_invite(&invite).await.unwrap();
    let laura = owner
        .store
        .peer_by_endpoint(&peer.hub.id())
        .unwrap()
        .unwrap();
    let share = grant(
        owner.store.as_ref(),
        Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: laura.id,
            role: Role::View,
            content: ContentLevel::Full,
            memory: MemoryLevel::None,
            agents: false,
        },
    )
    .unwrap();
    let listed = peer.hub.remote_list(&owner_seen, share.0).await.unwrap();
    assert_eq!(listed.len(), 1);
    let full = peer
        .hub
        .fetch(&owner_seen, share.0, &hash, Size::Full)
        .await
        .unwrap();
    assert_eq!(blake3::hash(&full).to_hex().to_string(), hash);

    relay.shutdown().await;
}

/// A relay kept for named owners carries only them and the hubs they let in
/// — and a newcomer while one of them has an invite open, so it can pair.
#[tokio::test]
async fn a_relay_kept_for_its_owners_carries_a_newcomer_only_while_invited() {
    let owner = hub("Office").await;
    let stranger = hub("Somebody").await;
    let relay_dir = tempfile::tempdir().unwrap();
    let relay = Relay::start(
        relay_dir.path(),
        iroh::SecretKey::generate(),
        RelayConfig {
            network: Network::Relayed,
            owners: Some([owner.hub.id()].into_iter().collect()),
            ..RelayConfig::default()
        },
    )
    .await
    .unwrap();
    let mut relay_addr = relay.addr();
    while relay_addr.relay_urls().next().is_none() {
        tokio::time::sleep(Duration::from_millis(50)).await;
        relay_addr = relay.addr();
    }
    owner
        .store
        .set_relay_addr(Some(&tessera_relay::relay_address(
            &serde_json::to_string(&relay_addr).unwrap(),
            relay.live_fingerprint().as_deref(),
        )))
        .unwrap();
    owner.hub.carry_through_relay().await.unwrap().unwrap();
    assert!(owner
        .hub
        .wait_for_home_relay(Duration::from_secs(10))
        .await
        .is_some());

    // An invite the relay was not told of: the newcomer is not carried.
    let quiet = owner.hub.invite(Duration::from_secs(60)).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(15), stranger.hub.accept_invite(&quiet))
            .await
            .map_or(true, |r| r.is_err()),
        "carried with no invite open"
    );

    // The app's invite tells the relay: carried while it is open.
    let invite = owner
        .hub
        .invite_carried(Duration::from_secs(60))
        .await
        .unwrap();
    stranger.hub.accept_invite(&invite).await.unwrap();
    relay.shutdown().await;
}

/// Four words through the relay: the DHT says only where the relay is, and
/// which certificate it serves — no address of the owner's — and the other
/// hub, with no direct path, pairs through it.
#[tokio::test]
async fn a_code_through_the_relay_names_only_the_relay() {
    let dht = n0_mainline::Testnet::new(8).await.unwrap();
    let relay_dir = tempfile::tempdir().unwrap();
    let relay = Relay::start(
        relay_dir.path(),
        iroh::SecretKey::generate(),
        RelayConfig {
            network: Network::Relayed,
            ..RelayConfig::default()
        },
    )
    .await
    .unwrap();
    let owner = hub("Office").await;
    let peer = hub("Aunt Laura").await;
    owner.hub.use_dht(dht.bootstrap.clone());
    peer.hub.use_dht(dht.bootstrap.clone());
    let mut relay_addr = relay.addr();
    while relay_addr.relay_urls().next().is_none() {
        tokio::time::sleep(Duration::from_millis(50)).await;
        relay_addr = relay.addr();
    }
    owner
        .store
        .set_relay_addr(Some(&tessera_relay::relay_address(
            &serde_json::to_string(&relay_addr).unwrap(),
            relay.live_fingerprint().as_deref(),
        )))
        .unwrap();
    owner.hub.carry_through_relay().await.unwrap().unwrap();
    assert!(owner
        .hub
        .wait_for_home_relay(Duration::from_secs(10))
        .await
        .is_some());

    let invite = owner
        .hub
        .invite_carried(Duration::from_secs(60))
        .await
        .unwrap();
    let code = owner
        .hub
        .offer_code(&invite, Duration::from_secs(60))
        .await
        .unwrap();
    let rendezvous = tessera_share::code::Rendezvous::join(Some(dht.bootstrap.as_slice())).unwrap();
    let words = tessera_share::code::Code::parse(&code).unwrap();
    let found = rendezvous.find(&words).await.unwrap().unwrap();
    assert_eq!(found.addr.ip_addrs().count(), 0, "{found:?}");
    assert!(found.addr.relay_urls().next().is_some(), "{found:?}");
    assert_eq!(
        found.relay_tls.map(|p| p.tls),
        relay.live_fingerprint(),
        "the record vouches for the relay's certificate"
    );

    let seen = peer.hub.accept_code(&code).await.unwrap();
    assert_eq!(seen.name, "Office");
    let mut gone = false;
    for _ in 0..50 {
        if rendezvous.find(&words).await.unwrap().is_none() {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone, "a used code is taken back");
    relay.shutdown().await;
}
