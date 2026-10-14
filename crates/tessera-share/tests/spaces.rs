//! Shared spaces (spec §9.4): one of the owner's albums that several peers
//! look at and add to — each with their own role, all seeing one gallery.

use std::sync::Arc;

use tessera_core::{
    AlbumStore, ContentLevel, MemoryLevel, NewAlbum, Peer, PhotoId, PhotoStore, Role, Scope,
    ShareStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::policy::{add_member, open_space, set_member_role, MAY_NOT_REMOVE};
use tessera_share::{
    grant, load_or_create_key, Grant, Hub, HubConfig, Network, Places, ShareError, Size,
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
        },
    )
    .await
    .unwrap();
    Side { hub, store, dir }
}

/// A small photo written into `side`'s folder: its id there, its bytes and
/// its hash.
fn photo(side: &Side, shade: u8, name: &str) -> (PhotoId, Vec<u8>, String) {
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
    let hash = blake3::hash(&bytes).to_hex().to_string();
    (id, bytes, hash)
}

/// Pair `peer` with `owner`: how each sees the other.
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

/// The hashes in a share, sorted, and which of them the asker added.
async fn gallery(side: &Side, owner: &Peer, share: i64) -> (Vec<String>, Vec<String>) {
    let photos = side.hub.remote_list(owner, share).await.unwrap();
    let mut all: Vec<String> = photos.iter().map(|p| p.photo.clone()).collect();
    let mut mine: Vec<String> = photos
        .iter()
        .filter(|p| p.mine)
        .map(|p| p.photo.clone())
        .collect();
    all.sort();
    mine.sort();
    (all, mine)
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[tokio::test]
async fn a_space_is_one_gallery_each_member_sees_and_changes_as_their_role_allows() {
    let owner = hub("Owner").await;
    let viewer = hub("Grandma").await;
    let adder = hub("Cousin").await;
    let curator = hub("Sister").await;
    let store = owner.store.as_ref();

    // The owner's album, with one photo of their own in it and one kept out.
    let reunion = store
        .create_album(&NewAlbum::manual("Reunion 2026"))
        .unwrap();
    let (cake, _, cake_hash) = photo(&owner, 10, "cake.png");
    let (_, _, elsewhere_hash) = photo(&owner, 15, "elsewhere.png");
    store.add_photo_to_album(reunion, cake, None).unwrap();

    let space = open_space(
        store,
        reunion,
        ContentLevel::Full,
        MemoryLevel::Facts,
        false,
    )
    .unwrap();

    let (owner_by_viewer, viewer_seen) = pair(&owner, &viewer).await;
    let (owner_by_adder, adder_seen) = pair(&owner, &adder).await;
    let (owner_by_curator, curator_seen) = pair(&owner, &curator).await;
    let to_viewer = add_member(store, space, viewer_seen.id, Role::View).unwrap();
    let to_adder = add_member(store, space, adder_seen.id, Role::Contribute).unwrap();
    let to_curator = add_member(store, space, curator_seen.id, Role::Curate).unwrap();
    assert!(
        add_member(store, space, viewer_seen.id, Role::Curate).is_err(),
        "one membership each; a role is changed, not added to"
    );

    // --- Each member sees the space by the album's name, as a space, with
    //     their own role and the space's dials.
    for (side, owner_seen, role) in [
        (&viewer, &owner_by_viewer, Role::View),
        (&adder, &owner_by_adder, Role::Contribute),
        (&curator, &owner_by_curator, Role::Curate),
    ] {
        let shares = side.hub.remote_shares(owner_seen).await.unwrap();
        assert_eq!(shares.len(), 1);
        assert_eq!(shares[0].name.as_deref(), Some("Reunion 2026"));
        assert!(shares[0].space);
        assert_eq!(shares[0].role, role);
        assert_eq!(shares[0].content, ContentLevel::Full);
        assert_eq!(shares[0].photos, 1);
    }

    // --- What one member adds, every member sees; only its sender is told
    //     it is theirs.
    let (_, swing_bytes, swing_hash) = photo(&adder, 20, "swing.png");
    adder
        .hub
        .contribute(&owner_by_adder, to_adder.0, "swing.png", &swing_bytes)
        .await
        .unwrap();
    let both = sorted(vec![cake_hash.clone(), swing_hash.clone()]);
    assert_eq!(
        gallery(&adder, &owner_by_adder, to_adder.0).await,
        (both.clone(), vec![swing_hash.clone()])
    );
    assert_eq!(
        gallery(&viewer, &owner_by_viewer, to_viewer.0).await,
        (both.clone(), vec![])
    );
    assert!(viewer
        .hub
        .fetch(&owner_by_viewer, to_viewer.0, &swing_hash, Size::Full)
        .await
        .is_ok());

    // --- A share is for looking: no adding, no taking out. Adding is not
    //     taking out.
    let (_, hat_bytes, _) = photo(&viewer, 30, "hat.png");
    assert_eq!(
        refused(
            viewer
                .hub
                .contribute(&owner_by_viewer, to_viewer.0, "hat.png", &hat_bytes)
                .await
        ),
        "this share does not take contributions"
    );
    assert_eq!(
        refused(
            viewer
                .hub
                .remove(&owner_by_viewer, to_viewer.0, &cake_hash)
                .await
        ),
        MAY_NOT_REMOVE
    );
    assert_eq!(
        refused(
            adder
                .hub
                .remove(&owner_by_adder, to_adder.0, &swing_hash)
                .await
        ),
        MAY_NOT_REMOVE,
        "not even their own"
    );

    // --- Taking out: any photo in the space — the owner's own too — and
    //     only out of the space. A photo the space does not hold is not
    //     one there is to take out.
    assert_eq!(
        refused(
            curator
                .hub
                .remove(&owner_by_curator, to_curator.0, &elsewhere_hash)
                .await
        ),
        "no such photo"
    );
    curator
        .hub
        .remove(&owner_by_curator, to_curator.0, &cake_hash)
        .await
        .unwrap();
    for (side, owner_seen, share) in [
        (&viewer, &owner_by_viewer, to_viewer.0),
        (&adder, &owner_by_adder, to_adder.0),
        (&curator, &owner_by_curator, to_curator.0),
    ] {
        assert_eq!(
            gallery(side, owner_seen, share).await.0,
            vec![swing_hash.clone()]
        );
    }
    assert_eq!(store.album_photos(reunion).unwrap().len(), 1);
    assert!(
        store.get_photo(cake).unwrap().is_some(),
        "still in the owner's library"
    );
    let audit = store.peer_audit(curator_seen.id, 10).unwrap();
    let removals: Vec<_> = audit.iter().filter(|e| e.request == "remove").collect();
    assert_eq!(removals.len(), 2, "the refusal is recorded too");
    assert!(removals[0].allowed);
    assert_eq!(removals[0].detail, format!("took {} out", &cake_hash[..12]));

    // --- The owner changes a role in place: the viewer may now add.
    set_member_role(store, to_viewer, Role::Contribute).unwrap();
    viewer
        .hub
        .contribute(&owner_by_viewer, to_viewer.0, "hat.png", &hat_bytes)
        .await
        .unwrap();
    assert_eq!(store.album_photos(reunion).unwrap().len(), 2);

    // --- Taking photos out is a space's alone: a plain share can't grant it.
    assert!(grant(
        store,
        Grant {
            name: None,
            scope: Scope::album(reunion),
            landing: None,
            peer: viewer_seen.id,
            role: Role::Curate,
            content: ContentLevel::Full,
            memory: MemoryLevel::Facts,
            agents: false,
        }
    )
    .is_err());

    // --- Closing the space ends it for everyone; the album and what was
    //     added to it stay in the library, and can be a space again.
    assert!(store.close_space(space).unwrap());
    for (side, owner_seen, share) in [
        (&viewer, &owner_by_viewer, to_viewer.0),
        (&adder, &owner_by_adder, to_adder.0),
        (&curator, &owner_by_curator, to_curator.0),
    ] {
        assert_eq!(
            refused(side.hub.remote_list(owner_seen, share).await),
            "no such share"
        );
        assert!(side.hub.remote_shares(owner_seen).await.unwrap().is_empty());
    }
    assert_eq!(store.album_photos(reunion).unwrap().len(), 2);
    assert!(store.list_spaces().unwrap().is_empty());
    assert!(add_member(store, space, viewer_seen.id, Role::View).is_err());
    open_space(
        store,
        reunion,
        ContentLevel::Thumbnails,
        MemoryLevel::None,
        false,
    )
    .unwrap();

    for side in [&owner, &viewer, &adder, &curator] {
        side.hub.shutdown().await;
    }
}

#[test]
fn an_album_is_one_open_space_at_a_time_and_agents_follow_the_space() {
    let store = SqliteStore::open_in_memory().unwrap();
    let album = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    let a = store.pin_peer(&"ab".repeat(32), "Crew A", None).unwrap();
    let b = store.pin_peer(&"cd".repeat(32), "Crew B", None).unwrap();
    let space = open_space(
        &store,
        album,
        ContentLevel::Thumbnails,
        MemoryLevel::Facts,
        false,
    )
    .unwrap();
    assert!(open_space(&store, album, ContentLevel::Full, MemoryLevel::Rich, true).is_err());

    let sa = add_member(&store, space, a, Role::Curate).unwrap();
    let sb = add_member(&store, space, b, Role::View).unwrap();
    assert!(store.set_space_agents(space, true).unwrap());
    for s in [sa, sb] {
        let share = store.get_share(s).unwrap().unwrap();
        assert!(share.agents);
        assert_eq!(share.space, Some(space));
        assert_eq!(share.content, ContentLevel::Thumbnails);
    }
    // A member taken out on their own leaves the rest as they were.
    assert!(store.revoke_share(sb).unwrap());
    assert!(store.get_share(sa).unwrap().unwrap().revoked_at.is_none());
    // And may be let back in.
    add_member(&store, space, b, Role::Contribute).unwrap();

    let smart = store
        .create_album(&NewAlbum {
            name: "Poles".into(),
            kind: tessera_core::AlbumKind::Smart,
            rule_json: Some("{}".into()),
            owner_identity: None,
        })
        .unwrap();
    assert!(open_space(&store, smart, ContentLevel::Full, MemoryLevel::Facts, false).is_err());
}
