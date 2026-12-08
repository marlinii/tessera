//! Sharing a vault (spec §9.1 as revised in `docs/vaults.md`): a share whose
//! scope names the vault — seen into only while the vault is unlocked, only
//! live, and by no one else at all.

use std::sync::Arc;

use tessera_core::{
    ContentLevel, Error, Location, MemoryLevel, Peer, PeerId, PhotoId, PhotoStore, RelayStore,
    Role, Scope, Selection, SensitivityTier, ShareStore, TagStore, VaultContents, VaultId,
    VaultStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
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

fn belleville(store: &SqliteStore, id: PhotoId) {
    store
        .set_location(
            id,
            &Location {
                place_name: Some("Belleville".into()),
                admin_area: Some("Illinois".into()),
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

fn in_vault(v: VaultId) -> Selection {
    Selection {
        vault: Some(v),
        ..Selection::default()
    }
}

async fn hashes(side: &Side, owner: &Peer, share: i64) -> Vec<String> {
    let mut out: Vec<String> = side
        .hub
        .remote_list(owner, share)
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.photo)
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn a_shared_vault_is_seen_into_while_it_is_open_and_by_no_one_else() {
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
    let crew = hub("Crew").await;
    let store = owner.store.as_ref();

    // Out in the library: one Belleville photo. In the Paperwork vault: a
    // Belleville photo, one the owner tagged private, one tiered sensitive.
    let (out, out_hash) = photo(&owner, 10, "pole.png");
    let (deed, deed_hash) = photo(&owner, 20, "deed.png");
    let (private, private_hash) = photo(&owner, 30, "letter.png");
    let (passport, passport_hash) = photo(&owner, 40, "passport.png");
    belleville(store, out);
    belleville(store, deed);
    store.add_user_tag(private, "private").unwrap();
    store
        .set_sensitivity(passport, SensitivityTier::Sensitive)
        .unwrap();
    let paperwork = store.create_vault("Paperwork").unwrap();
    for id in [deed, private, passport] {
        store.put_in_vault(id, Some(paperwork)).unwrap();
    }

    store.set_relay_addr(Some(&relay_addr)).unwrap();
    let (owner_by_spouse, spouse_seen) = pair(&owner, &spouse).await;
    let (owner_by_crew, crew_seen) = pair(&owner, &crew).await;
    let to_spouse = grant(
        store,
        view(
            spouse_seen.id,
            Scope {
                include: vec![in_vault(paperwork)],
                exclude: vec![Selection {
                    tag: Some("private".into()),
                    ..Selection::default()
                }],
                ..Default::default()
            },
        ),
    )
    .unwrap();
    // The crew's share takes in Belleville — which the deed is filed under —
    // and names no vault.
    let to_crew = grant(
        store,
        view(
            crew_seen.id,
            Scope {
                include: vec![Selection {
                    place: Some("Belleville".into()),
                    ..Selection::default()
                }],
                exclude: vec![],
                ..Default::default()
            },
        ),
    )
    .unwrap();

    // --- Sealed: the spouse's share holds nothing, and knowing a hash is
    //     no way in.
    let shares = spouse.hub.remote_shares(&owner_by_spouse).await.unwrap();
    assert_eq!(shares[0].name.as_deref(), Some("Paperwork"));
    assert_eq!(shares[0].photos, 0);
    assert_eq!(
        refused(
            spouse
                .hub
                .fetch(&owner_by_spouse, to_spouse.0, &deed_hash, Size::Thumb)
                .await
        ),
        "no such photo"
    );
    assert_eq!(
        hashes(&crew, &owner_by_crew, to_crew.0).await,
        vec![out_hash.clone()]
    );

    // --- Unlocked: the spouse sees in — less what the share leaves out, and
    //     never what is sensitive. The crew's share is exactly as it was: a
    //     place does not reach into a vault, open or not.
    store.unlock_vault(paperwork).unwrap();
    assert_eq!(
        hashes(&spouse, &owner_by_spouse, to_spouse.0).await,
        vec![deed_hash.clone()]
    );
    assert!(spouse
        .hub
        .fetch(&owner_by_spouse, to_spouse.0, &deed_hash, Size::Full)
        .await
        .is_ok());
    for hash in [&private_hash, &passport_hash] {
        assert_eq!(
            refused(
                spouse
                    .hub
                    .fetch(&owner_by_spouse, to_spouse.0, hash, Size::Thumb)
                    .await
            ),
            "no such photo"
        );
    }
    assert_eq!(
        hashes(&crew, &owner_by_crew, to_crew.0).await,
        vec![out_hash.clone()]
    );
    assert_eq!(
        refused(
            crew.hub
                .fetch(&owner_by_crew, to_crew.0, &deed_hash, Size::Thumb)
                .await
        ),
        "no such photo"
    );

    // --- Even open, nothing of the vault goes onto the relay: it is read
    //     while the owner is away, when the vault is sealed again.
    let report = owner.hub.publish().await.unwrap().expect("a relay is set");
    assert_eq!(report.manifests, 2, "{report:?}");
    let collection = store
        .relay_collection(&to_spouse_scope(store, to_spouse.0))
        .unwrap()
        .unwrap();
    assert!(store
        .relay_blobs(&relay.id(), &collection.collection)
        .unwrap()
        .is_empty());
    spouse.hub.sync(&owner_by_spouse).await.unwrap().unwrap();
    let m = spouse.hub.mirror().manifests(&owner_by_spouse).unwrap();
    assert!(m[0].photos.is_empty(), "the manifest names none of it");

    // --- Locked again: gone again.
    store.lock_vault(paperwork).unwrap();
    assert!(hashes(&spouse, &owner_by_spouse, to_spouse.0)
        .await
        .is_empty());

    // --- Deleting the vault ends every share into it — the photos are back
    //     in the library, and the owner shared a vault, not them — and a
    //     vault later given the same id inherits nothing.
    store
        .delete_vault(paperwork, VaultContents::Release)
        .unwrap();
    assert!(store
        .get_share(to_spouse)
        .unwrap()
        .unwrap()
        .revoked_at
        .is_some());
    assert!(store
        .get_share(to_crew)
        .unwrap()
        .unwrap()
        .revoked_at
        .is_none());
    let again = store.create_vault("Keepsakes").unwrap();
    assert_eq!(again, paperwork, "SQLite hands the id out again");
    store.put_in_vault(out, Some(again)).unwrap();
    store.unlock_vault(again).unwrap();
    assert_eq!(
        refused(spouse.hub.remote_list(&owner_by_spouse, to_spouse.0).await),
        "no such share"
    );
    // And the deed, back in the library, now reaches the crew by its place.
    assert_eq!(
        hashes(&crew, &owner_by_crew, to_crew.0).await,
        vec![deed_hash]
    );

    owner.hub.shutdown().await;
    spouse.hub.shutdown().await;
    crew.hub.shutdown().await;
    relay.shutdown().await;
}

fn to_spouse_scope(store: &SqliteStore, share: i64) -> String {
    store
        .get_share(tessera_core::ShareId(share))
        .unwrap()
        .unwrap()
        .scope
        .key()
}

#[test]
fn a_vault_that_is_not_there_cannot_be_shared() {
    let store = SqliteStore::open_in_memory().unwrap();
    let peer = store.pin_peer(&"ab".repeat(32), "Crew", None).unwrap();
    assert!(matches!(
        grant(
            &store,
            view(
                peer,
                Scope {
                    include: vec![in_vault(VaultId(9))],
                    exclude: vec![],
                    ..Default::default()
                }
            )
        ),
        Err(Error::NotFound { .. })
    ));
    let v = store.create_vault("Paperwork").unwrap();
    let id = grant(
        &store,
        view(
            peer,
            Scope {
                include: vec![in_vault(v)],
                exclude: vec![],
                ..Default::default()
            },
        ),
    )
    .unwrap();
    assert_eq!(store.get_share(id).unwrap().unwrap().name, "Paperwork");
}
