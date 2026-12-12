//! Pairing codes (spec §9.3): four words read aloud find the other hub
//! through the DHT and hand over its invite under SPAKE2 — run here against
//! a DHT of a few nodes on this machine, the same protocol as the public one.

use std::sync::Arc;
use std::time::Duration;

use tessera_core::ShareStore;
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::code::{Code, Rendezvous};
use tessera_share::{load_or_create_key, Hub, HubConfig, Network, Places, ShareError};
use tessera_store::SqliteStore;

struct Side {
    hub: Hub<SqliteStore>,
    store: Arc<SqliteStore>,
    _dir: tempfile::TempDir,
}

async fn hub(name: &str, dht: &n0_mainline::Testnet) -> Side {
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
    hub.use_dht(dht.bootstrap.clone());
    Side {
        hub,
        store,
        _dir: dir,
    }
}

const TTL: Duration = Duration::from_secs(600);

async fn offer(side: &Side) -> String {
    let invite = side.hub.invite(TTL).unwrap();
    side.hub.offer_code(&invite, TTL).await.unwrap()
}

/// Whether the DHT holds where the hub that gave `code` is.
async fn left(dht: &n0_mainline::Testnet, code: &str) -> bool {
    let rendezvous = Rendezvous::join(Some(dht.bootstrap.as_slice())).unwrap();
    rendezvous
        .find(&Code::parse(code).unwrap())
        .await
        .unwrap()
        .is_some()
}

/// Whether the hub that gave `code` takes its record back within a few
/// seconds.
async fn taken_back(dht: &n0_mainline::Testnet, code: &str) -> bool {
    for _ in 0..50 {
        if !left(dht, code).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test]
async fn four_words_pair_two_hubs() {
    let dht = n0_mainline::Testnet::new(8).await.unwrap();
    let owner = hub("Office", &dht).await;
    let aunt = hub("Laura", &dht).await;
    let code = offer(&owner).await;
    assert_eq!(code.split('-').count(), 4, "{code}");
    assert!(left(&dht, &code).await, "the code says where the owner is");

    // Read aloud, typed back with spaces and only the first letters.
    let heard: Vec<String> = code
        .split('-')
        .map(|w| w[..w.len().min(4)].to_uppercase())
        .collect();
    let peer = aunt.hub.accept_code(&heard.join(" ")).await.unwrap();
    assert_eq!(peer.name, "Office");
    let seen = owner
        .store
        .peer_by_endpoint(&aunt.hub.id())
        .unwrap()
        .unwrap();
    assert_eq!(seen.name, "Laura");

    // Used: the DHT no longer says where the owner is, and the words lead
    // nowhere.
    assert!(taken_back(&dht, &code).await, "a used code is taken back");
    let third = hub("Stranger", &dht).await;
    let err = third.hub.accept_code(&code).await.unwrap_err();
    assert!(matches!(err, ShareError::Refused(_)), "{err}");
    assert!(err.to_string().contains("no hub is waiting"), "{err}");
}

#[tokio::test]
async fn wrong_words_get_nothing_and_wear_the_code_out() {
    let dht = n0_mainline::Testnet::new(8).await.unwrap();
    let owner = hub("Office", &dht).await;
    let guesser = hub("Guesser", &dht).await;
    let code = offer(&owner).await;
    let first_two: Vec<&str> = code.split('-').take(2).collect();
    let tail = if code.ends_with("zoo-zoo") {
        "abandon abandon"
    } else {
        "zoo zoo"
    };
    let wrong = format!("{} {tail}", first_two.join(" "));

    for _ in 0..tessera_share::code::TRIES {
        let err = guesser.hub.accept_code(&wrong).await.unwrap_err();
        assert!(
            err.to_string().contains("not the words"),
            "a wrong guess opens nothing: {err}"
        );
    }
    assert!(owner
        .store
        .peer_by_endpoint(&guesser.hub.id())
        .unwrap()
        .is_none());
    // Every try is in the owner's audit.
    let tries = owner
        .store
        .recent_peer_audit(50)
        .unwrap()
        .into_iter()
        .filter(|e| e.request == "pairing code")
        .count();
    assert_eq!(tries, tessera_share::code::TRIES as usize);
    // Out of tries: the record is taken back, and even the right words are
    // too late.
    assert!(
        taken_back(&dht, &code).await,
        "a worn-out code is taken back"
    );
    let err = guesser.hub.accept_code(&code).await.unwrap_err();
    assert!(err.to_string().contains("no hub is waiting"), "{err}");
}

#[tokio::test]
async fn a_code_out_of_time_is_taken_back() {
    let dht = n0_mainline::Testnet::new(8).await.unwrap();
    let owner = hub("Office", &dht).await;
    let invite = owner.hub.invite(TTL).unwrap();
    let code = owner
        .hub
        .offer_code(&invite, Duration::from_secs(1))
        .await
        .unwrap();
    assert!(left(&dht, &code).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(taken_back(&dht, &code).await, "an old code is taken back");
}

#[tokio::test]
async fn without_the_internet_there_are_no_codes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let hub = Hub::start(
        store,
        load_or_create_key(&dir.path().join("hub.key")).unwrap(),
        HubConfig {
            name: "Office".into(),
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
    let invite = hub.invite(TTL).unwrap();
    let err = hub.offer_code(&invite, TTL).await.unwrap_err();
    assert!(err.to_string().contains("need the internet"), "{err}");
}
