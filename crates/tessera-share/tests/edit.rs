//! Changing what a share holds (spec §9.2): the peer gains what the new
//! scope takes in and can no longer fetch what it leaves — live and from
//! the relay — and the change is checked by the same rules as a new share.
//! A space's member shares follow their space and are not edited one by one.

use std::sync::Arc;

use tessera_core::{
    AlbumStore, ContentLevel, MemoryLevel, NewAlbum, Peer, PhotoId, RelayStore, Role, Scope,
    ShareStore, TagStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::{
    grant, load_or_create_key, policy, Grant, Hub, HubConfig, Network, Places, Relay, RelayConfig,
    ShareError, Size,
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
    (
        id,
        blake3::hash(&std::fs::read(&path).unwrap())
            .to_hex()
            .to_string(),
    )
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

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[tokio::test]
async fn a_share_changed_in_place_gains_and_loses_photos_live_and_on_the_relay() {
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
    let owner = hub("Office").await;
    let peer = hub("Aunt Laura").await;
    let store = owner.store.as_ref();
    store
        .set_relay_addr(Some(&serde_json::to_string(&relay.addr()).unwrap()))
        .unwrap();

    let summer = store.create_album(&NewAlbum::manual("Summer")).unwrap();
    let winter = store.create_album(&NewAlbum::manual("Winter")).unwrap();
    let (beach, beach_hash) = photo(&owner, 10);
    let (lake, lake_hash) = photo(&owner, 20);
    let (snow, snow_hash) = photo(&owner, 30);
    store.add_photo_to_album(summer, beach, None).unwrap();
    store.add_photo_to_album(summer, lake, None).unwrap();
    store.add_photo_to_album(winter, snow, None).unwrap();
    let (owner_seen, laura) = pair(&owner, &peer).await;
    let share = grant(
        store,
        Grant {
            name: Some("Holidays".into()),
            scope: Scope::album(summer),
            landing: None,
            peer: laura.id,
            role: Role::View,
            content: ContentLevel::Thumbnails,
            memory: MemoryLevel::None,
            agents: false,
        },
    )
    .unwrap();
    let live = || async {
        sorted(
            peer.hub
                .remote_list(&owner_seen, share.0)
                .await
                .unwrap()
                .into_iter()
                .map(|p| p.photo)
                .collect(),
        )
    };
    assert_eq!(
        live().await,
        sorted(vec![beach_hash.clone(), lake_hash.clone()])
    );
    owner.hub.publish().await.unwrap().unwrap();

    // What it would do, said before it is done.
    let to = Scope {
        include: vec![
            tessera_core::Selection::album(winter),
            tessera_core::Selection::album(summer),
        ],
        exclude: vec![tessera_core::Selection {
            tag: Some("private".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    store.add_user_tag(lake, "private").unwrap();
    let would = policy::change(store, share, &to).unwrap();
    assert_eq!(
        (would.before, would.after, would.gained, would.lost),
        (2, 2, 1, 1)
    );

    let done = policy::edit(store, share, &to, Some("Holidays, both")).unwrap();
    assert_eq!(done, would);
    let edited = store.get_share(share).unwrap().unwrap();
    assert_eq!(edited.name, "Holidays, both");
    assert_eq!(edited.scope.key(), to.normalised().unwrap().key());

    // Live: the snow comes, the lake goes and cannot be fetched by hash.
    assert_eq!(
        live().await,
        sorted(vec![beach_hash.clone(), snow_hash.clone()])
    );
    assert!(matches!(
        peer.hub
            .fetch(&owner_seen, share.0, &lake_hash, Size::Thumb)
            .await,
        Err(ShareError::Refused(_))
    ));
    let shares = peer.hub.remote_shares(&owner_seen).await.unwrap();
    assert_eq!(shares[0].name.as_deref(), Some("Holidays, both"));

    // On the relay: the share moves to the collection of what it holds now.
    owner.hub.publish().await.unwrap().unwrap();
    let collections = store.relay_collections().unwrap();
    assert_eq!(collections.len(), 1, "the old one is taken back");
    owner.hub.shutdown().await;
    peer.hub.sync(&owner_seen).await.unwrap().unwrap();
    let mirrored = peer.hub.mirror().manifests(&owner_seen).unwrap();
    assert_eq!(mirrored.len(), 1);
    assert_eq!(
        sorted(
            mirrored[0]
                .photos
                .iter()
                .map(|p| p.photo.photo.clone())
                .collect()
        ),
        sorted(vec![beach_hash.clone(), snow_hash.clone()])
    );
    assert!(peer
        .hub
        .mirrored_fetch(&owner_seen, share.0, &snow_hash, Size::Thumb)
        .await
        .is_ok());
    assert!(peer
        .hub
        .mirrored_fetch(&owner_seen, share.0, &lake_hash, Size::Thumb)
        .await
        .is_err());
}

#[test]
fn a_change_is_checked_like_a_new_share_and_spaces_are_their_own() {
    let store = SqliteStore::open_in_memory().unwrap();
    let peer = store.pin_peer(&"cd".repeat(32), "Crew", None).unwrap();
    let album = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    let other = store.create_album(&NewAlbum::manual("Job 43")).unwrap();
    let share = grant(
        &store,
        Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer,
            role: Role::Contribute,
            content: ContentLevel::Full,
            memory: MemoryLevel::Facts,
            agents: false,
        },
    )
    .unwrap();
    // Nothing taken in, an album that is not there, someone nobody named:
    // refused, as a new share would be — and the share is as it was.
    assert!(policy::edit(&store, share, &Scope::default(), None).is_err());
    assert!(policy::edit(
        &store,
        share,
        &Scope::album(tessera_core::AlbumId(99)),
        None
    )
    .is_err());
    let person = Scope {
        include: vec![tessera_core::Selection {
            person: Some("nobody".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(policy::edit(&store, share, &person, None).is_err());
    assert_eq!(
        store.get_share(share).unwrap().unwrap().scope,
        Scope::album(album)
    );
    // A contributing share follows its scope to a new landing album.
    policy::edit(&store, share, &Scope::album(other), None).unwrap();
    assert_eq!(
        store.get_share(share).unwrap().unwrap().landing,
        Some(other)
    );
    // A revoked share is not changed.
    store.revoke_share(share).unwrap();
    assert!(policy::edit(&store, share, &Scope::album(album), None).is_err());

    // A space's member shares follow the space.
    let space = policy::open_space(
        &store,
        album,
        None,
        ContentLevel::Full,
        MemoryLevel::None,
        false,
    )
    .unwrap();
    let member = policy::add_member(&store, space, peer, Role::View).unwrap();
    assert!(policy::edit(&store, member, &Scope::album(other), None).is_err());
}

/// A share kept here to look through offline (spec §9.2, "cached or
/// stream-only"): its originals are collected ahead at every sync, so they
/// open with the owner away *and* the relay gone; stopping takes away the
/// originals only it kept, previews staying as for every share; a share
/// withdrawn takes its setting with it.
#[tokio::test]
async fn originals_kept_ahead_open_with_the_owner_and_the_relay_both_gone() {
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
    let owner = hub("Office").await;
    let peer = hub("Cabin laptop").await;
    let store = owner.store.as_ref();
    store
        .set_relay_addr(Some(&serde_json::to_string(&relay.addr()).unwrap()))
        .unwrap();
    let album = store.create_album(&NewAlbum::manual("Trip")).unwrap();
    let (a, a_hash) = photo(&owner, 10);
    let (b, b_hash) = photo(&owner, 20);
    store.add_photo_to_album(album, a, None).unwrap();
    store.add_photo_to_album(album, b, None).unwrap();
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
    owner.hub.publish().await.unwrap().unwrap();
    owner.hub.shutdown().await;

    let mirror = peer.hub.mirror();
    let first = peer.hub.sync(&owner_seen).await.unwrap().unwrap();
    assert_eq!(
        (first.previews, first.originals),
        (2, 0),
        "previews only, by default"
    );
    assert_eq!(mirror.kept(&owner_seen, share.0).unwrap().missing, 2);

    mirror.keep_originals(&owner_seen, share.0, true).unwrap();
    let ahead = peer.hub.sync(&owner_seen).await.unwrap().unwrap();
    assert_eq!(ahead.originals, 2);
    let kept = mirror.kept(&owner_seen, share.0).unwrap();
    assert!(kept.keep);
    assert_eq!((kept.originals, kept.missing), (2, 0));
    assert!(kept.bytes > 0);
    // Nothing new: nothing collected again.
    assert_eq!(
        peer.hub.sync(&owner_seen).await.unwrap().unwrap().originals,
        0
    );

    // The relay goes too: the originals open from here.
    relay.shutdown().await;
    for hash in [&a_hash, &b_hash] {
        let full = peer
            .hub
            .mirrored_fetch(&owner_seen, share.0, hash, Size::Full)
            .await
            .unwrap();
        assert_eq!(blake3::hash(&full).to_hex().as_str(), hash.as_str());
    }

    // Stopped: the originals it kept go, the previews stay.
    mirror.keep_originals(&owner_seen, share.0, false).unwrap();
    let kept = mirror.kept(&owner_seen, share.0).unwrap();
    assert!(!kept.keep);
    assert_eq!(kept.originals, 0);
    assert!(peer
        .hub
        .mirrored_fetch(&owner_seen, share.0, &a_hash, Size::Thumb)
        .await
        .is_ok());
}
