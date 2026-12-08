//! Shared spaces (spec §9.4): one of the owner's albums that several peers
//! look at and add to — each with their own role, all seeing one gallery.

use std::sync::Arc;

use tessera_core::{
    AlbumStore, ContentLevel, MemoryLevel, NewAlbum, Peer, PhotoId, PhotoStore, RelayStore, Role,
    Scope, ShareStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::policy::{
    add_member, open_space, set_member_role, MAY_NOT_REMOVE, ONLY_YOUR_OWN,
};
use tessera_share::{
    grant, load_or_create_key, Grant, Hub, HubConfig, Member, Network, Places, Relay, RelayConfig,
    ShareError, Size,
};
use tessera_store::SqliteStore;

struct Side {
    hub: Hub<SqliteStore>,
    store: Arc<SqliteStore>,
    dir: tempfile::TempDir,
}

async fn start(store: Arc<SqliteStore>, dir: &std::path::Path, name: &str) -> Hub<SqliteStore> {
    let key = load_or_create_key(&dir.join("hub.key")).unwrap();
    Hub::start(
        store,
        key,
        HubConfig {
            name: name.into(),
            places: Places {
                thumbs: ThumbnailCache::new(dir.join("thumbs"), 256),
                received: dir.join("received"),
                mirror: dir.join("mirror"),
            },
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
        None,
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
    //     their own role, the space's dials, and who else is in it.
    let member = |name: &str, role| Member {
        name: name.into(),
        role,
    };
    for (side, owner_seen, role, others) in [
        (
            &viewer,
            &owner_by_viewer,
            Role::View,
            vec![
                member("Cousin", Role::Contribute),
                member("Sister", Role::Curate),
            ],
        ),
        (
            &adder,
            &owner_by_adder,
            Role::Contribute,
            vec![
                member("Grandma", Role::View),
                member("Sister", Role::Curate),
            ],
        ),
        (
            &curator,
            &owner_by_curator,
            Role::Curate,
            vec![
                member("Cousin", Role::Contribute),
                member("Grandma", Role::View),
            ],
        ),
    ] {
        let shares = side.hub.remote_shares(owner_seen).await.unwrap();
        assert_eq!(shares.len(), 1);
        assert_eq!(shares[0].name.as_deref(), Some("Reunion 2026"));
        assert!(shares[0].space);
        assert_eq!(shares[0].role, role);
        assert_eq!(shares[0].content, ContentLevel::Full);
        assert_eq!(shares[0].photos, 1);
        assert_eq!(shares[0].members, others);
    }

    // --- What one member adds, every member sees, along with who added it.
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
    let seen = viewer
        .hub
        .remote_list(&owner_by_viewer, to_viewer.0)
        .await
        .unwrap();
    let by = |hash: &str| seen.iter().find(|p| p.photo == hash).unwrap().by.clone();
    assert_eq!(by(&swing_hash).as_deref(), Some("Cousin"));
    assert_eq!(by(&cake_hash), None, "the owner's own");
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
    // --- A collaborator who may add takes out what they added, and only
    //     that.
    assert_eq!(
        refused(
            adder
                .hub
                .remove(&owner_by_adder, to_adder.0, &cake_hash)
                .await
        ),
        ONLY_YOUR_OWN
    );
    let (_, slide_bytes, slide_hash) = photo(&adder, 25, "slide.png");
    adder
        .hub
        .contribute(&owner_by_adder, to_adder.0, "slide.png", &slide_bytes)
        .await
        .unwrap();
    adder
        .hub
        .remove(&owner_by_adder, to_adder.0, &slide_hash)
        .await
        .unwrap();
    assert_eq!(
        gallery(&adder, &owner_by_adder, to_adder.0).await,
        (both.clone(), vec![swing_hash.clone()])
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
        None,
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
        None,
        ContentLevel::Thumbnails,
        MemoryLevel::Facts,
        false,
    )
    .unwrap();
    assert!(open_space(
        &store,
        album,
        None,
        ContentLevel::Full,
        MemoryLevel::Rich,
        true
    )
    .is_err());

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
    assert!(open_space(
        &store,
        smart,
        None,
        ContentLevel::Full,
        MemoryLevel::Facts,
        false
    )
    .is_err());
}

#[tokio::test]
async fn taking_a_photo_out_while_the_owner_is_away_waits_for_them() {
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
    let adder = hub("Cousin").await;
    let store = owner.store.as_ref();
    store.set_relay_addr(Some(&relay_addr)).unwrap();

    let reunion = store
        .create_album(&NewAlbum::manual("Reunion 2026"))
        .unwrap();
    let (cake, _, cake_hash) = photo(&owner, 10, "cake.png");
    store.add_photo_to_album(reunion, cake, None).unwrap();
    let space = open_space(
        store,
        reunion,
        None,
        ContentLevel::Full,
        MemoryLevel::Facts,
        false,
    )
    .unwrap();
    let (owner_by_adder, adder_seen) = pair(&owner, &adder).await;
    let to_adder = add_member(store, space, adder_seen.id, Role::Contribute).unwrap();
    let (_, swing_bytes, swing_hash) = photo(&adder, 20, "swing.png");
    adder
        .hub
        .contribute(&owner_by_adder, to_adder.0, "swing.png", &swing_bytes)
        .await
        .unwrap();
    owner.hub.publish().await.unwrap().expect("a relay is set");
    adder.hub.sync(&owner_by_adder).await.unwrap().unwrap();

    // --- The owner goes away. The member asks for both photos to come out:
    //     the request is only left, so nothing is decided yet.
    let Side {
        hub: first,
        store: owner_store,
        dir: owner_dir,
    } = owner;
    first.shutdown().await;
    let store = owner_store.as_ref();
    assert!(adder
        .hub
        .remove(&owner_by_adder, to_adder.0, &swing_hash)
        .await
        .is_err());
    for hash in [&swing_hash, &cake_hash] {
        adder
            .hub
            .queue_removal(&owner_by_adder, to_adder.0, hash)
            .await
            .unwrap();
    }
    assert_eq!(store.album_photos(reunion).unwrap().len(), 2);

    // The member's hub remembers what it asked, whenever it looks: both
    // photos are still in its relay copy, and both are on their way out.
    let mirrored = |side: &Side| {
        side.hub
            .mirror()
            .manifest(&owner_by_adder, to_adder.0)
            .unwrap()
            .unwrap()
            .photos
            .into_iter()
            .map(|p| p.photo)
            .collect::<Vec<_>>()
    };
    let mut seen = mirrored(&adder);
    let refused_yet = adder
        .hub
        .settle_removals(&owner_by_adder, to_adder.0, &mut seen, false)
        .await
        .unwrap();
    assert!(refused_yet.is_empty());
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|p| p.leaving));

    // --- Back online, the owner's hub decides each by the rules: the
    //     member's own photo comes out, the owner's stays.
    let owner_hub = start(owner_store.clone(), owner_dir.path(), "Owner").await;
    let report = owner_hub.publish().await.unwrap().unwrap();
    assert_eq!(report.contributions, 1, "{report:?}");
    assert_eq!(store.album_photos(reunion).unwrap(), vec![cake]);
    let audit = store.peer_audit(adder_seen.id, 20).unwrap();
    let removals: Vec<_> = audit
        .iter()
        .filter(|e| e.request == "remove")
        .map(|e| (e.allowed, e.detail.clone()))
        .collect();
    assert_eq!(
        removals,
        vec![
            (false, format!("via the relay: {ONLY_YOUR_OWN}")),
            (
                true,
                format!("via the relay: took {} out", &swing_hash[..12])
            ),
        ]
    );

    // --- The member, looking live, finds its own photo gone — settled —
    //     and asks again for the owner's, which is refused, and says so
    //     until it has been read.
    // (On loopback a restarted hub has a new address; an invite carries it.)
    let invite = owner_hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_by_adder = adder.hub.accept_invite(&invite).await.unwrap();
    let mut live = adder
        .hub
        .remote_list(&owner_by_adder, to_adder.0)
        .await
        .unwrap();
    let refused_now = adder
        .hub
        .settle_removals(&owner_by_adder, to_adder.0, &mut live, true)
        .await
        .unwrap();
    assert_eq!(live.len(), 1);
    assert!(!live[0].leaving);
    assert_eq!(refused_now.len(), 1);
    assert_eq!(refused_now[0].photo, cake_hash);
    assert_eq!(refused_now[0].refused.as_deref(), Some(ONLY_YOUR_OWN));
    assert!(adder
        .hub
        .forget_removal(&owner_by_adder, to_adder.0, &cake_hash)
        .await
        .unwrap());
    assert!(adder
        .store
        .pending_removals(owner_by_adder.id, to_adder.0)
        .unwrap()
        .is_empty());

    // --- And the member sees it gone once they collect again.
    adder.hub.sync(&owner_by_adder).await.unwrap().unwrap();
    let kept = adder.hub.mirror().manifests(&owner_by_adder).unwrap();
    assert_eq!(kept[0].photos.len(), 1);
    assert_eq!(kept[0].photos[0].photo.photo, cake_hash);

    owner_hub.shutdown().await;
    adder.hub.shutdown().await;
    relay.shutdown().await;
}

/// Faces in a photo, one per cluster; the face pass has then seen it.
fn faces(side: &Side, photo: PhotoId, clusters: &[i64]) {
    use tessera_core::{FaceStore, NewFace};
    let new: Vec<NewFace> = clusters
        .iter()
        .map(|c| NewFace {
            bbox: format!("[{},4,20,20]", c * 30),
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

#[tokio::test]
async fn a_space_of_someone_holds_every_confirmed_photo_of_them_and_what_members_add() {
    use tessera_core::FaceStore;
    let owner = hub("Office").await;
    let cousin = hub("Cousin").await;
    let sister = hub("Sister").await;
    let store = owner.store.as_ref();

    // Mom (1) confirmed in two photos and only matched in a third; one
    // photo of someone else; none of them in any album.
    let (mom_a, _, mom_a_hash) = photo(&owner, 40, "mom-a.png");
    let (mom_b, _, mom_b_hash) = photo(&owner, 41, "mom-b.png");
    let (maybe, _, maybe_hash) = photo(&owner, 42, "maybe-mom.png");
    let (other, _, other_hash) = photo(&owner, 43, "someone.png");
    faces(&owner, mom_a, &[1]);
    faces(&owner, mom_b, &[1, 2]);
    faces(&owner, maybe, &[1]);
    faces(&owner, other, &[2]);
    store.name_person(1, "Mom").unwrap();
    let confirmed: Vec<_> = [mom_a, mom_b]
        .iter()
        .map(|p| {
            store
                .faces_for(*p)
                .unwrap()
                .into_iter()
                .find(|f| f.cluster_id == Some(1))
                .unwrap()
                .id
        })
        .collect();
    store.confirm_faces(1, Some(&confirmed)).unwrap();
    let mom = store.named_people().unwrap()[0].key.clone();

    // Someone unnamed or unknown cannot be a space's person.
    let reel = store.create_album(&NewAlbum::manual("Mom")).unwrap();
    assert!(open_space(
        store,
        reel,
        Some("not-a-key"),
        ContentLevel::Full,
        MemoryLevel::Facts,
        false
    )
    .is_err());
    // Nor before the owner agreed to share people: its members are told
    // who is in what.
    let paused = open_space(
        store,
        reel,
        Some(&mom),
        ContentLevel::Full,
        MemoryLevel::Facts,
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(paused.contains("agreement to share people"), "{paused}");
    store
        .record_face_consent(&tessera_core::consent_version())
        .unwrap();
    let space = open_space(
        store,
        reel,
        Some(&mom),
        ContentLevel::Full,
        MemoryLevel::Facts,
        false,
    )
    .unwrap();
    let (owner_by_cousin, cousin_seen) = pair(&owner, &cousin).await;
    let (owner_by_sister, sister_seen) = pair(&owner, &sister).await;
    let to_cousin = add_member(store, space, cousin_seen.id, Role::Contribute).unwrap();
    let to_sister = add_member(store, space, sister_seen.id, Role::Curate).unwrap();

    // --- Every member sees her confirmed photos; not the match nobody
    //     confirmed, not the photo of someone else.
    let hers = sorted(vec![mom_a_hash.clone(), mom_b_hash.clone()]);
    assert_eq!(
        gallery(&cousin, &owner_by_cousin, to_cousin.0).await.0,
        hers
    );
    let listed = cousin.hub.remote_shares(&owner_by_cousin).await.unwrap();
    assert_eq!(listed[0].name.as_deref(), Some("Mom"));
    assert!(listed[0].space);

    // --- What a member adds joins them: everyone's photos of her.
    let (_, swing_bytes, swing_hash) = photo(&cousin, 50, "mom-at-the-swing.png");
    cousin
        .hub
        .contribute(
            &owner_by_cousin,
            to_cousin.0,
            "mom-at-the-swing.png",
            &swing_bytes,
        )
        .await
        .unwrap();
    let with_swing = sorted(vec![
        mom_a_hash.clone(),
        mom_b_hash.clone(),
        swing_hash.clone(),
    ]);
    assert_eq!(
        gallery(&sister, &owner_by_sister, to_sister.0).await.0,
        with_swing
    );

    // --- Confirming the match brings it in; for every member at once.
    let maybe_face = store.faces_for(maybe).unwrap()[0].id;
    store.confirm_faces(1, Some(&[maybe_face])).unwrap();
    let all_four = sorted(vec![
        mom_a_hash.clone(),
        mom_b_hash.clone(),
        maybe_hash.clone(),
        swing_hash.clone(),
    ]);
    assert_eq!(
        gallery(&cousin, &owner_by_cousin, to_cousin.0).await.0,
        all_four
    );

    // --- A contributor may take out only what they added: a photo here
    //     because it shows her is not theirs.
    assert_eq!(
        refused(
            cousin
                .hub
                .remove(&owner_by_cousin, to_cousin.0, &mom_b_hash)
                .await
        ),
        ONLY_YOUR_OWN
    );
    // A curator may — and it leaves the space for everyone, though it is
    // in no album: out of the space, never out of the library.
    sister
        .hub
        .remove(&owner_by_sister, to_sister.0, &mom_b_hash)
        .await
        .unwrap();
    let without_b = sorted(vec![
        mom_a_hash.clone(),
        maybe_hash.clone(),
        swing_hash.clone(),
    ]);
    assert_eq!(
        gallery(&cousin, &owner_by_cousin, to_cousin.0).await.0,
        without_b
    );
    assert!(store.get_photo(mom_b).unwrap().is_some());
    assert_eq!(
        refused(
            cousin
                .hub
                .fetch(&owner_by_cousin, to_cousin.0, &mom_b_hash, Size::Full)
                .await
        ),
        "no such photo"
    );

    // --- Put into the space's album again, it is back.
    store.add_photo_to_album(reel, mom_b, None).unwrap();
    assert_eq!(
        gallery(&cousin, &owner_by_cousin, to_cousin.0).await.0,
        all_four
    );

    // --- Nothing of the face layer reaches a member: the scope, the key
    //     and the person stay on the owner's side.
    let listed = cousin.hub.remote_shares(&owner_by_cousin).await.unwrap();
    let wire = serde_json::to_string(&listed).unwrap();
    assert!(!wire.contains(&mom), "the person's key does not travel");
    assert!(!wire.contains(&other_hash));

    // --- Faces turned off: the space holds its album, and no longer anyone
    //     the library cannot name.
    store.forget_faces().unwrap();
    assert_eq!(
        gallery(&cousin, &owner_by_cousin, to_cousin.0).await.0,
        sorted(vec![mom_b_hash.clone(), swing_hash.clone()])
    );
}
