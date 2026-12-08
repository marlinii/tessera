//! The Phase 4 milestone, end to end over real iroh connections on this
//! machine: *two hubs share a contribute-rights album; revocation works*
//! (spec §16).

use std::path::Path;
use std::sync::Arc;

use tessera_core::{
    AlbumStore, AppearanceStore, ContentHash, ContentLevel, Location, MemoryLevel, NewAlbum,
    NewAppearance, PhotoId, PhotoStore, Role, Scope, SensitivityTier, ShareStore, VaultStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::{load_or_create_key, Hub, HubConfig, Network, Places, ShareError, Size};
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
            places,
            network: Network::Loopback,
            port: None,
        },
    )
    .await
    .unwrap();
    Side { hub, store, dir }
}

/// A real image file, distinct per `shade`, imported the way a scan would.
fn photo(side: &Side, shade: u8, name: &str) -> (PhotoId, Vec<u8>) {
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

#[tokio::test]
async fn two_hubs_share_a_contribute_album_and_revocation_works() {
    let owner = hub("Marlin's hub").await;
    let crew = hub("Crew truck").await;
    let stranger = hub("Somebody").await;

    // --- The owner's album: one ordinary photo, one vaulted, one sensitive,
    //     and one of the owner's that is not in the album at all.
    let (plain, plain_bytes) = photo(&owner, 10, "pole.png");
    let (vaulted, vaulted_bytes) = photo(&owner, 20, "private.png");
    let (sensitive, _) = photo(&owner, 30, "license.png");
    let (elsewhere, elsewhere_bytes) = photo(&owner, 40, "elsewhere.png");
    let store = owner.store.as_ref();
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
    let judged = NewAppearance {
        aesthetic: 0.734,
        ..NewAppearance::default()
    };
    store.put_appearance(plain, 1, &judged).unwrap();
    let vault = store.create_vault("Private").unwrap();
    store.put_in_vault(vaulted, Some(vault)).unwrap();
    // Unlocked for the owner: the lock is the owner's, and a peer still sees
    // nothing of a vault this share does not carry.
    store.unlock_vault(vault).unwrap();
    store
        .set_sensitivity(sensitive, SensitivityTier::Sensitive)
        .unwrap();
    let album = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    for id in [plain, vaulted, sensitive] {
        store.add_photo_to_album(album, id, None).unwrap();
    }

    // --- Pairing: one invite, redeemed once, pins both sides.
    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_as_seen = crew.hub.accept_invite(&invite).await.unwrap();
    assert_eq!(owner_as_seen.name, "Marlin's hub");
    assert_eq!(owner_as_seen.endpoint, owner.hub.id());
    let crew_as_seen = store.peer_by_endpoint(&crew.hub.id()).unwrap().unwrap();
    assert_eq!(crew_as_seen.name, "Crew truck");
    // Spent: nobody else gets in on it — not even the hub it was meant for.
    assert_eq!(
        refused(stranger.hub.accept_invite(&invite).await),
        "that invite is not valid"
    );
    // Redeemed again by the hub that paired: not a second pairing, just
    // where it is — the same peer comes back.
    assert_eq!(
        crew.hub.accept_invite(&invite).await.unwrap().id,
        owner_as_seen.id
    );

    // A stranger is told nothing but that it is a stranger.
    let stranger_view = stranger
        .store
        .pin_peer(
            &owner.hub.id(),
            "Marlin's hub",
            owner_as_seen.addr_hint.as_deref(),
        )
        .unwrap();
    let stranger_view = stranger.store.get_peer(stranger_view).unwrap().unwrap();
    assert_eq!(
        refused(stranger.hub.remote_shares(&stranger_view).await),
        "this hub has not paired with you"
    );

    // --- Nothing is shared until the owner shares it.
    assert!(crew
        .hub
        .remote_shares(&owner_as_seen)
        .await
        .unwrap()
        .is_empty());
    let share = tessera_share::grant(
        store,
        tessera_share::Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: crew_as_seen.id,
            role: Role::Contribute,
            content: ContentLevel::Full,
            memory: MemoryLevel::Facts,
            agents: false,
        },
    )
    .unwrap();

    // The vaulted and the sensitive photo are not refused — they are absent.
    let shares = crew.hub.remote_shares(&owner_as_seen).await.unwrap();
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].name.as_deref(), Some("Job 42"));
    assert_eq!(shares[0].photos, 1);
    let listed = crew.hub.remote_list(&owner_as_seen, share.0).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].photo, hash_of(&plain_bytes));
    assert_eq!(
        listed[0].place.as_deref(),
        Some("Sauget"),
        "facts are carried"
    );
    assert_eq!(listed[0].caption, None, "descriptions are not");
    assert_eq!(listed[0].score, Some(0.73), "how good a photo it is, too");
    assert_eq!(listed[0].made, None, "a photo that was taken says nothing");

    // Were it a picture a model generated, it would say so to the peer —
    // at any level of sharing, since a preview carries no credential.
    {
        use tessera_core::EditStore;
        store
            .record_derivation(plain, elsewhere, "[]", "owner")
            .unwrap();
        store.mark_made(plain, Some("a-model"), true, true).unwrap();
        let listed = crew.hub.remote_list(&owner_as_seen, share.0).await.unwrap();
        assert_eq!(listed[0].made.as_deref(), Some("generated"));
        store.mark_made(plain, None, false, false).unwrap();
        let listed = crew.hub.remote_list(&owner_as_seen, share.0).await.unwrap();
        assert_eq!(listed[0].made.as_deref(), Some("edited"));
    }

    // The original, byte for byte; and a preview.
    let full = crew
        .hub
        .fetch(&owner_as_seen, share.0, &listed[0].photo, Size::Full)
        .await
        .unwrap();
    assert_eq!(full, plain_bytes);
    let thumb = crew
        .hub
        .fetch(&owner_as_seen, share.0, &listed[0].photo, Size::Thumb)
        .await
        .unwrap();
    assert!(image::load_from_memory(&thumb).is_ok());

    // Knowing a hash is not a way in: vaulted, and simply not in the album,
    // are the same "no such photo".
    for bytes in [&vaulted_bytes, &elsewhere_bytes] {
        let err = crew
            .hub
            .fetch(&owner_as_seen, share.0, &hash_of(bytes), Size::Full)
            .await;
        assert_eq!(refused(err), "no such photo");
    }

    // --- The crew contributes a photo of its own.
    let (_, crew_bytes) = photo(&crew, 50, "IMG_0001.png");
    let sent = crew
        .hub
        .contribute(&owner_as_seen, share.0, "IMG_0001.png", &crew_bytes)
        .await
        .unwrap();
    assert_eq!(sent, hash_of(&crew_bytes));
    let received = store
        .find_by_content_hash(&ContentHash::from_hex(&sent).unwrap())
        .unwrap()
        .expect("the owner's library holds it");
    assert!(store.album_photos(album).unwrap().contains(&received.id));
    assert_eq!(
        store.contributed_by(received.id).unwrap(),
        Some(crew_as_seen.id)
    );
    assert!(Path::new(&received.file_path).starts_with(owner.dir.path().join("received")));
    assert_eq!(
        crew.hub
            .remote_list(&owner_as_seen, share.0)
            .await
            .unwrap()
            .len(),
        2
    );

    // Uploading bytes the owner already holds does not pull the owner's own
    // photo into the shared album.
    crew.hub
        .contribute(&owner_as_seen, share.0, "copy.png", &elsewhere_bytes)
        .await
        .unwrap();
    assert!(!store.album_photos(album).unwrap().contains(&elsewhere));
    assert_eq!(
        crew.hub
            .remote_list(&owner_as_seen, share.0)
            .await
            .unwrap()
            .len(),
        2
    );

    // --- Revocation: the same answer as a share that never existed.
    assert!(store.revoke_share(share).unwrap());
    assert!(crew
        .hub
        .remote_shares(&owner_as_seen)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        refused(crew.hub.remote_list(&owner_as_seen, share.0).await),
        "no such share"
    );
    assert_eq!(
        refused(crew.hub.remote_list(&owner_as_seen, 9_999).await),
        "no such share"
    );
    assert_eq!(
        refused(
            crew.hub
                .contribute(&owner_as_seen, share.0, "late.png", &crew_bytes)
                .await
        ),
        "no such share"
    );
    // What was already received stays: revocation is not a recall.
    assert!(store.album_photos(album).unwrap().contains(&received.id));

    // --- The owner can see everything the crew asked, answered or not, and
    //     the stranger's knock too.
    let audit = store.peer_audit(crew_as_seen.id, 100).unwrap();
    assert!(audit.iter().any(|e| e.request == "contribute" && e.allowed));
    assert!(audit.iter().any(|e| e.request == "list" && !e.allowed));
    assert!(store
        .recent_peer_audit(100)
        .unwrap()
        .iter()
        .any(|e| e.peer.is_none() && e.endpoint == stranger.hub.id()));

    owner.hub.shutdown().await;
    crew.hub.shutdown().await;
    stranger.hub.shutdown().await;
}

#[tokio::test]
async fn the_dials_hold_a_view_share_to_what_it_says() {
    let owner = hub("Owner").await;
    let friend = hub("Friend").await;
    let (plain, _) = photo(&owner, 60, "a.png");
    let store = owner.store.as_ref();
    let album = store.create_album(&NewAlbum::manual("Trip")).unwrap();
    store.add_photo_to_album(album, plain, None).unwrap();
    let judged = NewAppearance {
        aesthetic: 0.9,
        ..NewAppearance::default()
    };
    store.put_appearance(plain, 1, &judged).unwrap();
    let owner_as_seen = friend
        .hub
        .accept_invite(
            &owner
                .hub
                .invite(std::time::Duration::from_secs(60))
                .unwrap(),
        )
        .await
        .unwrap();
    let peer = store.peer_by_endpoint(&friend.hub.id()).unwrap().unwrap();
    let share = tessera_share::grant(
        store,
        tessera_share::Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: peer.id,
            role: Role::View,
            content: ContentLevel::Thumbnails,
            memory: MemoryLevel::None,
            agents: false,
        },
    )
    .unwrap();

    let listed = friend
        .hub
        .remote_list(&owner_as_seen, share.0)
        .await
        .unwrap();
    assert_eq!(listed[0].place, None, "no memory, no places");
    assert_eq!(listed[0].score, None, "and no judgement of it");
    let hash = listed[0].photo.clone();
    assert!(friend
        .hub
        .fetch(&owner_as_seen, share.0, &hash, Size::Thumb)
        .await
        .is_ok());
    assert_eq!(
        refused(
            friend
                .hub
                .fetch(&owner_as_seen, share.0, &hash, Size::Full)
                .await
        ),
        "this share carries previews only"
    );
    assert_eq!(
        refused(
            friend
                .hub
                .contribute(&owner_as_seen, share.0, "x.png", b"not a photo")
                .await
        ),
        "this share does not take contributions"
    );

    // Unpairing revokes everything and forgets the key.
    assert!(store.unpair_peer(peer.id).unwrap());
    assert_eq!(
        refused(friend.hub.remote_shares(&owner_as_seen).await),
        "this hub has not paired with you"
    );
    assert!(store
        .get_share(share)
        .unwrap()
        .unwrap()
        .revoked_at
        .is_some());

    owner.hub.shutdown().await;
    friend.hub.shutdown().await;
}

#[test]
fn an_expired_invite_is_the_same_as_none() {
    let store = SqliteStore::open_in_memory().unwrap();
    let now = tessera_core::Timestamp::now();
    store
        .create_invite("abc", tessera_core::Timestamp(now.0 - 1))
        .unwrap();
    assert!(!store.redeem_invite("abc", now).unwrap());
    store
        .create_invite("def", tessera_core::Timestamp(now.0 + 60_000))
        .unwrap();
    assert!(store.redeem_invite("def", now).unwrap());
    assert!(!store.redeem_invite("def", now).unwrap(), "once only");
}

/// The same hub, back on the network after a restart — same key, same
/// library, a new address.
async fn restart(side: Side) -> Side {
    side.hub.shutdown().await;
    let key = load_or_create_key(&side.dir.path().join("hub.key")).unwrap();
    let hub = Hub::start(
        side.store.clone(),
        key,
        HubConfig {
            name: "Office".into(),
            places: Places {
                thumbs: ThumbnailCache::new(side.dir.path().join("thumbs"), 256),
                received: side.dir.path().join("received"),
                mirror: side.dir.path().join("mirror"),
            },
            network: Network::Loopback,
            port: None,
        },
    )
    .await
    .unwrap();
    Side { hub, ..side }
}

#[tokio::test]
async fn a_fresh_invite_from_a_hub_already_paired_says_where_it_is_now() {
    let owner = hub("Office").await;
    let crew = hub("Truck 7").await;
    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let office = crew.hub.accept_invite(&invite).await.unwrap();
    assert!(crew.hub.remote_shares(&office).await.is_ok());

    // Restarted on a network with no address lookup, the owner is somewhere
    // else, and the crew's dial goes nowhere — and is remembered as such.
    let owner = restart(owner).await;
    assert!(matches!(
        crew.hub.remote_shares(&office).await,
        Err(ShareError::Transport(_))
    ));

    // A new invite is the owner saying where it is: redeeming it is not
    // refused as "already paired", and needs no wait for the memory of the
    // failed dial to lapse.
    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let again = crew.hub.accept_invite(&invite).await.unwrap();
    assert_eq!(again.id, office.id, "the same peer, not a second one");
    assert!(crew.hub.remote_shares(&again).await.is_ok());
    assert_eq!(crew.store.list_peers().unwrap().len(), 1);
    // The owner, for its part, learned where the crew is now.
    let seen = owner
        .store
        .peer_by_endpoint(&crew.hub.id())
        .unwrap()
        .unwrap();
    assert!(seen.addr_hint.is_some());

    owner.hub.shutdown().await;
    crew.hub.shutdown().await;
}

#[tokio::test]
async fn a_shared_original_leaves_without_where_it_was_taken() {
    let owner = hub("Owner").await;
    let friend = hub("Friend").await;
    // A camera photo that says where it was taken.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tessera-index/tests/fixtures/exif_sample.jpg");
    let path = owner.dir.path().join("beach.jpg");
    std::fs::copy(&fixture, &path).unwrap();
    let original = std::fs::read(&path).unwrap();
    assert!(tessera_index::exif::read_exif(&original).location.is_some());
    let Outcome::Imported(id) = Indexer::new(owner.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("the photo imports");
    };
    let store = owner.store.as_ref();
    let album = store.create_album(&NewAlbum::manual("Beach")).unwrap();
    store.add_photo_to_album(album, id, None).unwrap();
    let owner_as_seen = friend
        .hub
        .accept_invite(
            &owner
                .hub
                .invite(std::time::Duration::from_secs(60))
                .unwrap(),
        )
        .await
        .unwrap();
    let peer = store.peer_by_endpoint(&friend.hub.id()).unwrap().unwrap();
    let share = tessera_share::grant(
        store,
        tessera_share::Grant {
            name: None,
            scope: Scope::album(album),
            landing: None,
            peer: peer.id,
            role: Role::View,
            content: ContentLevel::Full,
            memory: MemoryLevel::Facts,
            agents: false,
        },
    )
    .unwrap();
    assert!(
        !store.keeps_location(share).unwrap(),
        "removed unless the owner says"
    );
    let hash = hash_of(&original);

    let sent = friend
        .hub
        .fetch(&owner_as_seen, share.0, &hash, Size::Full)
        .await
        .unwrap();
    assert_eq!(sent.len(), original.len(), "the same file, less where");
    assert!(tessera_index::exif::read_exif(&sent).location.is_none());
    assert!(tessera_index::location::says_where(&sent).is_none());
    assert_eq!(
        image::load_from_memory(&sent).unwrap().to_rgb8().into_raw(),
        image::load_from_memory(&original)
            .unwrap()
            .to_rgb8()
            .into_raw(),
        "the same pixels"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        original,
        "the owner's file is untouched"
    );

    // The owner keeps it: the original goes as it is.
    assert!(store.set_keep_location(share, true).unwrap());
    let kept = friend
        .hub
        .fetch(&owner_as_seen, share.0, &hash, Size::Full)
        .await
        .unwrap();
    assert_eq!(kept, original);

    owner.hub.shutdown().await;
    friend.hub.shutdown().await;
}
