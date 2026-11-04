//! Opening the live relay's port on a home router, by itself.
//!
//! A relay on a machine with a public address needs nothing. Behind a home
//! router it has only a local-network address, which hubs elsewhere cannot
//! reach. Most home routers will forward a port when asked — by UPnP,
//! NAT-PMP or PCP — so the relay asks for its TCP port, learns the router's
//! public address and the port outside, and says *that* is where it carries
//! live connections. It asks through iroh's own port mapper, which asks the
//! same router the same way for iroh's UDP port (so the mailbox is
//! reachable too), keeps the forward renewed while the relay runs, and
//! gives it back when it stops.
//!
//! When the router will not — none of the three on, or a second router or a
//! carrier's NAT in front of it, so the address it reports is not public —
//! nothing is forwarded, and the relay says what to do by hand.

use std::net::IpAddr;
use std::num::NonZeroU16;
use std::time::Duration;

/// How long to wait for the router's answer before doing without.
const WAIT: Duration = Duration::from_secs(8);

/// A forwarded port, while it lasts.
#[derive(Debug)]
pub struct Forwarded {
    /// The router's public address: where hubs elsewhere reach the relay.
    pub public: IpAddr,
    /// The port outside, which the router chose or matched.
    pub port: u16,
    client: portmapper::Client,
}

impl Forwarded {
    /// Give the forward back.
    pub fn close(self) {
        self.client.deactivate();
    }
}

/// Whether an address is on the internet itself, not a local network or a
/// carrier's NAT.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let cgnat = v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64;
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || cgnat)
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local())
        }
    }
}

fn client(protocol: portmapper::Protocol) -> portmapper::Client {
    portmapper::Client::new(portmapper::Config {
        protocol,
        ..portmapper::Config::default()
    })
}

/// Which ways of asking this network's router to forward a port it
/// answers: UPnP, NAT-PMP, PCP. Asks only — forwards nothing.
pub async fn router() -> Option<portmapper::ProbeOutput> {
    tokio::time::timeout(WAIT, client(portmapper::Protocol::Tcp).probe())
        .await
        .ok()?
        .ok()?
        .ok()
}

/// Ask the router to forward TCP `port` here. `None` when no router
/// answers, it refuses, or the address it reports is not public — a
/// forward would then reach no one outside.
pub async fn forward_tcp(port: u16) -> Option<Forwarded> {
    forward(port, portmapper::Protocol::Tcp).await
}

/// The same for UDP `port` — the one hubs ask "where do you see me?" on.
pub async fn forward_udp(port: u16) -> Option<Forwarded> {
    forward(port, portmapper::Protocol::Udp).await
}

async fn forward(port: u16, protocol: portmapper::Protocol) -> Option<Forwarded> {
    let client = client(protocol);
    client.update_local_port(NonZeroU16::new(port)?);
    client.procure_mapping();
    let mut external = client.watch_external_address();
    let mapped = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(addr) = *external.borrow_and_update() {
                return Some(addr);
            }
            if external.changed().await.is_err() {
                return None;
            }
        }
    })
    .await
    .ok()
    .flatten();
    match mapped {
        Some(addr) if is_public(IpAddr::V4(*addr.ip())) => Some(Forwarded {
            public: IpAddr::V4(*addr.ip()),
            port: addr.port(),
            client,
        }),
        _ => {
            client.deactivate();
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_internet_itself_is_public() {
        for ip in [
            "203.0.113.5",
            "10.0.0.2",
            "192.168.1.1",
            "172.16.4.4",
            "100.64.1.1",
            "127.0.0.1",
            "169.254.1.1",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "93.184.216.34", "2001:4860::8888"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }
}
