//! "Where do you see me?" (QUIC address discovery): a relay answers it for
//! hubs that trust its certificate — by fingerprint, as for live
//! connections — and the answer is what lets two hubs behind routers meet
//! directly. A hub that does not trust the certificate gets no answer.

use std::time::Duration;

use tessera_relay::{bind_with, tls::Pins, LiveRelay, Network, Relay, RelayConfig};

async fn relay() -> (Relay, tempfile::TempDir) {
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
    (relay, dir)
}

fn live(relay: &Relay) -> LiveRelay {
    LiveRelay {
        url: relay.live_url().unwrap().parse().unwrap(),
        discovery_port: relay.discovery_port(),
    }
}

/// Wait until `f` holds, or give up after `secs`.
async fn until(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    for _ in 0..secs * 10 {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    f()
}

#[tokio::test]
async fn a_hub_that_trusts_the_relay_is_told_where_it_is_seen() {
    let (relay, _dir) = relay().await;
    assert!(relay.discovery_port().is_some(), "answered by default");
    assert_eq!(
        relay.discovery_counts(),
        (0, 0),
        "the relay does not ask itself"
    );
    let pins = Pins::default();
    pins.trust_anywhere(&relay.live_fingerprint().unwrap());
    let hub = bind_with(iroh::SecretKey::generate(), Network::Loopback, &pins)
        .await
        .unwrap();
    let live = live(&relay);
    hub.insert_relay(live.url.clone(), live.config()).await;
    assert!(
        until(20, || relay.discovery_counts().1 > 0).await,
        "answered: {:?}",
        relay.discovery_counts()
    );
    hub.close().await;
    relay.shutdown().await;
}

#[tokio::test]
async fn a_hub_that_does_not_trust_it_is_told_nothing() {
    let (relay, _dir) = relay().await;
    let hub = bind_with(
        iroh::SecretKey::generate(),
        Network::Loopback,
        &Pins::default(),
    )
    .await
    .unwrap();
    let live = live(&relay);
    hub.insert_relay(live.url.clone(), live.config()).await;
    assert!(
        until(20, || relay.discovery_counts().0 > 0).await,
        "it asks: {:?}",
        relay.discovery_counts()
    );
    // Long enough for an answer to have come, had the hub let it.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        relay.discovery_counts().1,
        0,
        "it breaks off before it is answered: {:?}",
        relay.discovery_counts()
    );
    hub.close().await;
    relay.shutdown().await;
}
