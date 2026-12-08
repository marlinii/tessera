//! A hub asks for the port it had last time, so the addresses its phones
//! and peers kept still lead to it; it takes another when that one is in
//! use rather than not starting.

use tessera_relay::{bind_on, ipv4_port, tls::Pins, Network};

#[tokio::test]
async fn the_port_asked_for_or_another_when_taken() {
    let pins = Pins::default();
    let first = bind_on(iroh::SecretKey::generate(), Network::Loopback, &pins, None)
        .await
        .unwrap();
    let had = ipv4_port(&first).unwrap();
    // Gone, as a library is when it stops: its socket with it.
    first.close().await;
    drop(first);

    // Back on the port it had.
    let again = bind_on(
        iroh::SecretKey::generate(),
        Network::Loopback,
        &pins,
        Some(had),
    )
    .await
    .unwrap();
    assert_eq!(ipv4_port(&again), Some(had));

    // That port is taken now: another, and still up.
    let other = bind_on(
        iroh::SecretKey::generate(),
        Network::Loopback,
        &pins,
        Some(had),
    )
    .await
    .unwrap();
    let got = ipv4_port(&other).unwrap();
    assert_ne!(got, had);
    assert_ne!(got, 0);
    again.close().await;
    other.close().await;
}
