//! Sensitive photos, added on purpose (spec §9.1: "sensitive is excluded
//! from every grant unless explicitly added"): held back from every share
//! until the owner chooses one, by itself, for one share — and then only
//! that one goes, only there. A chosen photo must be one the share takes
//! in; a vaulted one can never be chosen.

use std::sync::Arc;

use tessera_core::{
    AlbumStore, ContentLevel, MemoryLevel, NewAlbum, PhotoId, PhotoStore, Role, Scope,
    SensitivityTier, ShareStore, VaultStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::{
    grant, load_or_create_key, policy, Grant, Hub, HubConfig, Network, Places, ShareError, Size,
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

fn refused<T: std::fmt::Debug>(r: Result<T, ShareError>) {
    match r {
        Err(ShareError::Refused(_)) => {}
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn a_sensitive_photo_goes_only_where_the_owner_sent_it() {
    let owner = hub("Office").await;
    let family = hub("Spouse").await;
    let store = owner.store.as_ref();
    let album = store.create_album(&NewAlbum::manual("Insurance")).unwrap();
    let (card, card_hash) = photo(&owner, 10);
    let (scan, scan_hash) = photo(&owner, 20);
    let (car, car_hash) = photo(&owner, 30);
    for p in [card, scan, car] {
        store.add_photo_to_album(album, p, None).unwrap();
    }
    // The insurance card and the medical scan are sensitive; the car is not.
    store
        .set_sensitivity(card, SensitivityTier::Sensitive)
        .unwrap();
    store
        .set_sensitivity(scan, SensitivityTier::Sensitive)
        .unwrap();

    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_seen = family.hub.accept_invite(&invite).await.unwrap();
    let spouse = store.peer_by_endpoint(&family.hub.id()).unwrap().unwrap();
    let share_of = |sensitive: Vec<PhotoId>| {
        grant(
            store,
            Grant {
                name: Some("Insurance".into()),
                scope: Scope {
                    sensitive,
                    ..Scope::album(album)
                },
                landing: None,
                peer: spouse.id,
                role: Role::View,
                content: ContentLevel::Full,
                memory: MemoryLevel::Facts,
                agents: false,
            },
        )
    };
    let listed = |share: tessera_core::ShareId| {
        let hub = &family.hub;
        let owner_seen = owner_seen.clone();
        async move {
            let mut got: Vec<String> = hub
                .remote_list(&owner_seen, share.0)
                .await
                .unwrap()
                .into_iter()
                .map(|p| p.photo)
                .collect();
            got.sort();
            got
        }
    };

    // Held back, and the owner is shown what is.
    let plain = share_of(vec![]).unwrap();
    assert_eq!(listed(plain).await, vec![car_hash.clone()]);
    let held = policy::sensitive_held(store, &Scope::album(album)).unwrap();
    let mut held: Vec<PhotoId> = held.into_iter().map(|p| p.id).collect();
    held.sort_by_key(|p| p.0);
    assert_eq!(held, vec![card, scan]);

    // The card, chosen for this share: it goes; the scan stays home.
    let with_card = share_of(vec![card]).unwrap();
    let mut expected = vec![car_hash.clone(), card_hash.clone()];
    expected.sort();
    assert_eq!(listed(with_card).await, expected);
    assert!(family
        .hub
        .fetch(&owner_seen, with_card.0, &card_hash, Size::Full)
        .await
        .is_ok());
    refused(
        family
            .hub
            .fetch(&owner_seen, with_card.0, &scan_hash, Size::Thumb)
            .await,
    );
    // Only there: the share without the choice still holds it back.
    refused(
        family
            .hub
            .fetch(&owner_seen, plain.0, &card_hash, Size::Thumb)
            .await,
    );
    // The choice is part of what the share holds, so a relay seals the two
    // apart.
    let (a, b) = (
        store.get_share(plain).unwrap().unwrap().scope.key(),
        store.get_share(with_card).unwrap().unwrap().scope.key(),
    );
    assert_ne!(a, b);

    // Only a sensitive photo the share takes in can be chosen — not one
    // outside it, not an ordinary one, and never a vaulted one.
    let elsewhere = store.create_album(&NewAlbum::manual("Other")).unwrap();
    let (outside, _) = photo(&owner, 40);
    store.add_photo_to_album(elsewhere, outside, None).unwrap();
    store
        .set_sensitivity(outside, SensitivityTier::Sensitive)
        .unwrap();
    assert!(share_of(vec![outside]).is_err());
    assert!(share_of(vec![car]).is_err());
    let vault = store.create_vault("Private").unwrap();
    store.put_in_vault(scan, Some(vault)).unwrap();
    assert!(share_of(vec![scan]).is_err());

    // A chosen photo made ordinary again is simply in the share; trashed,
    // it is gone from it.
    store
        .set_sensitivity(card, SensitivityTier::Personal)
        .unwrap();
    assert_eq!(listed(with_card).await, expected);
    store
        .set_status(card, tessera_core::PhotoStatus::Trashed)
        .unwrap();
    assert_eq!(listed(with_card).await, vec![car_hash]);
}
