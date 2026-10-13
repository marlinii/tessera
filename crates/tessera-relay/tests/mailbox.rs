//! A relay over real iroh connections on this machine: who may do what with
//! a queue, and what the relay keeps.

use tessera_relay::{
    bind, Access, Mailbox, Network, Relay, RelayConfig, RelayError, NO_SUCH_QUEUE,
};

async fn relay(config: RelayConfig) -> (Relay, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let relay = Relay::start(
        dir.path(),
        iroh::SecretKey::generate(),
        RelayConfig {
            network: Network::Loopback,
            ..config
        },
    )
    .await
    .unwrap();
    (relay, dir)
}

async fn hub(relay: &Relay) -> Mailbox {
    let endpoint = bind(iroh::SecretKey::generate(), Network::Loopback)
        .await
        .unwrap();
    Mailbox::new(endpoint, relay.addr())
}

fn refused<T: std::fmt::Debug>(result: Result<T, RelayError>) -> String {
    match result {
        Err(RelayError::Refused(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn only_the_owner_and_those_it_allows_may_use_a_queue() {
    let (relay, _dir) = relay(RelayConfig::default()).await;
    let owner = hub(&relay).await;
    let reader = hub(&relay).await;
    let writer = hub(&relay).await;
    let stranger = hub(&relay).await;
    let me = owner.me();

    owner.put(&me, "album", "a", b"first").await.unwrap();
    owner.put(&me, "album", "b", b"second").await.unwrap();
    let items = owner.list(&me, "album", 0).await.unwrap();
    assert_eq!(items.len(), 2);

    // Nobody else can see it yet, and "not allowed" reads as "not there".
    assert_eq!(refused(reader.list(&me, "album", 0).await), NO_SUCH_QUEUE);
    assert_eq!(
        refused(stranger.get(&me, "album", "a").await),
        NO_SUCH_QUEUE
    );
    assert_eq!(
        refused(stranger.list(&me, "nothing", 0).await),
        NO_SUCH_QUEUE
    );

    owner
        .allow("album", &reader.me(), Access::Read)
        .await
        .unwrap();
    assert_eq!(reader.get(&me, "album", "a").await.unwrap(), b"first");
    // Reading is not writing.
    assert_eq!(
        refused(reader.put(&me, "album", "a", b"mine now").await),
        NO_SUCH_QUEUE
    );

    // Replacing an item moves it to the end, so a reader catching up from
    // where it last looked sees exactly what changed.
    let seen = items.last().unwrap().seq;
    owner.put(&me, "album", "a", b"first, again").await.unwrap();
    let changed = reader.list(&me, "album", seen).await.unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].key, "a");
    assert_eq!(changed[0].size, 12);

    // A writer drops things in, filed under its own key; it cannot read, and
    // cannot reach the owner's items.
    owner
        .allow("inbox", &writer.me(), Access::Write)
        .await
        .unwrap();
    let filed = writer.put(&me, "inbox", "a", b"for you").await.unwrap();
    assert_eq!(filed, format!("from/{}/a", writer.me()));
    assert_eq!(refused(writer.list(&me, "inbox", 0).await), NO_SUCH_QUEUE);
    assert_eq!(owner.get(&me, "inbox", &filed).await.unwrap(), b"for you");
    // And the owner cannot be talked into a name that looks like a writer's.
    assert_eq!(
        refused(owner.put(&me, "inbox", &filed, b"spoof").await),
        "that name is not allowed"
    );

    // Denied takes effect on the next request.
    owner.deny("album", &reader.me()).await.unwrap();
    assert_eq!(refused(reader.get(&me, "album", "a").await), NO_SUCH_QUEUE);

    // Deleting and dropping are the owner's own business.
    assert!(owner.delete("album", "b").await.unwrap());
    assert!(!stranger.delete("album", "a").await.unwrap());
    assert_eq!(owner.list(&me, "album", 0).await.unwrap().len(), 1);
    assert_eq!(owner.drop_queue("album").await.unwrap(), 1);
    assert!(owner.list(&me, "album", 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_hub_cannot_keep_more_than_its_quota() {
    let (relay, _dir) = relay(RelayConfig {
        quota_bytes: 100,
        ..RelayConfig::default()
    })
    .await;
    let owner = hub(&relay).await;
    let writer = hub(&relay).await;
    let me = owner.me();
    owner.put(&me, "q", "a", &[0u8; 60]).await.unwrap();
    // Replacing counts the new size, not both.
    owner.put(&me, "q", "a", &[0u8; 90]).await.unwrap();
    assert!(refused(owner.put(&me, "q", "b", &[0u8; 20]).await).contains("quota"));
    // What others leave counts against the owner who let them.
    owner.allow("q", &writer.me(), Access::Write).await.unwrap();
    assert!(refused(writer.put(&me, "q", "c", &[0u8; 20]).await).contains("quota"));
    assert_eq!(owner.usage().await.unwrap(), (90, 100));
}

#[tokio::test]
async fn a_closed_relay_keeps_queues_for_named_hubs_only() {
    let endpoint = bind(iroh::SecretKey::generate(), Network::Loopback)
        .await
        .unwrap();
    let known = endpoint.id().to_string();
    let (relay, _dir) = relay(RelayConfig {
        owners: Some([known.clone()].into()),
        ..RelayConfig::default()
    })
    .await;
    let member = Mailbox::new(endpoint, relay.addr());
    let other = hub(&relay).await;
    member.put(&known, "q", "a", b"ok").await.unwrap();
    assert!(refused(other.put(&other.me(), "q", "a", b"no").await).contains("does not keep"));
    // An allowed hub may still read a member's queue without owning any.
    member.allow("q", &other.me(), Access::Read).await.unwrap();
    assert_eq!(other.get(&known, "q", "a").await.unwrap(), b"ok");
}

#[tokio::test]
async fn items_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let key = iroh::SecretKey::generate();
    let config = RelayConfig {
        network: Network::Loopback,
        ..RelayConfig::default()
    };
    let relay = Relay::start(dir.path(), key.clone(), config.clone())
        .await
        .unwrap();
    let owner_key = iroh::SecretKey::generate();
    let owner = Mailbox::new(
        bind(owner_key.clone(), Network::Loopback).await.unwrap(),
        relay.addr(),
    );
    owner.put(&owner.me(), "q", "a", b"kept").await.unwrap();
    relay.shutdown().await;
    drop(owner);

    let relay = Relay::start(dir.path(), key, config).await.unwrap();
    let owner = Mailbox::new(
        bind(owner_key, Network::Loopback).await.unwrap(),
        relay.addr(),
    );
    assert_eq!(owner.get(&owner.me(), "q", "a").await.unwrap(), b"kept");
}
