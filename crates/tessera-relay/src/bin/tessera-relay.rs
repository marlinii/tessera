//! `tessera-relay` — run a mailbox for hubs (spec §9.3).
//!
//! ```text
//! tessera-relay [--data DIR] [--quota-gb N] [--owners FILE] [--host NAME]
//!               [--live-port N | --no-live] [--discovery-port N | --no-discovery]
//!               [--no-forward] [--loopback]
//! ```
//!
//! Prints the relay's address; give it to each hub as `TESSERA_RELAY`. The
//! relay holds only sealed items and can read none of them — and carries
//! live connections between hubs whose routers will not let them meet
//! directly, end-to-end encrypted, which hubs find out about by themselves.

use std::collections::HashSet;
use std::path::PathBuf;

use tessera_relay::{load_or_create_key, Network, Relay, RelayConfig};

const USAGE: &str = "usage: tessera-relay [--data DIR] [--quota-gb N] [--owners FILE] [--host NAME]
                     [--live-port N | --no-live] [--discovery-port N | --no-discovery]
                     [--no-forward] [--loopback]

  --data DIR      where the relay keeps its key and items
                  (default: $XDG_DATA_HOME/tessera-relay or ~/.local/share/tessera-relay)
  --quota-gb N    the most one hub may keep here (default 10)
  --owners FILE   only these hub keys, one per line, may keep queues here, and
                  only they and the hubs they share with have live connections
                  carried (default: any hub that knows the address)
  --live-port N   the TCP port live connections are carried on (default 3340)
  --no-live       keep the mailbox only; carry no live connections
  --discovery-port N
                  the UDP port hubs ask \"where do you see me?\" on, which lets
                  two hubs behind routers meet directly (default 7842)
  --no-discovery  answer no such question
  --host NAME     the name or address hubs reach this machine by, when it is
                  not one of its own (behind a router that forwards the ports)
  --no-forward    do not ask a home router to forward the ports (UPnP)
  --loopback      this machine only: no internet, for testing";

fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir).join("tessera-relay");
    }
    let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
    PathBuf::from(home).join(".local/share/tessera-relay")
}

fn fail(message: &str) -> ! {
    eprintln!("tessera-relay: {message}\n\n{USAGE}");
    std::process::exit(2)
}

#[tokio::main]
async fn main() {
    let mut dir = default_dir();
    let mut config = RelayConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => {
                dir = args
                    .next()
                    .unwrap_or_else(|| fail("--data needs a folder"))
                    .into()
            }
            "--quota-gb" => {
                let n: f64 = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or_else(|| fail("--quota-gb needs a number"));
                config.quota_bytes = (n * 1024.0 * 1024.0 * 1024.0) as u64;
            }
            "--owners" => {
                let path = args.next().unwrap_or_else(|| fail("--owners needs a file"));
                let text = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| fail(&format!("cannot read {path}: {e}")));
                let owners: HashSet<String> = text
                    .lines()
                    .map(|l| l.split('#').next().unwrap_or("").trim())
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect();
                config.owners = Some(owners);
            }
            "--loopback" => config.network = Network::Loopback,
            "--live-port" => {
                config.live_port = Some(
                    args.next()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or_else(|| fail("--live-port needs a port number")),
                )
            }
            "--no-live" => config.live_port = None,
            "--discovery-port" => {
                config.discovery_port = Some(
                    args.next()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or_else(|| fail("--discovery-port needs a port number")),
                )
            }
            "--no-discovery" => config.discovery_port = None,
            "--no-forward" => config.forward = false,
            "--host" => {
                config.host = Some(args.next().unwrap_or_else(|| fail("--host needs a name")))
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            other => fail(&format!("unknown argument {other:?}")),
        }
    }
    let key = load_or_create_key(&dir.join("relay.key"))
        .unwrap_or_else(|e| fail(&format!("cannot read the relay's key: {e}")));
    let relay = Relay::start(&dir, key, config.clone())
        .await
        .unwrap_or_else(|e| fail(&format!("cannot start: {e}")));
    let addr = serde_json::to_string(&relay.addr()).unwrap_or_default();
    println!("Tessera relay {}", relay.id());
    println!("  data:  {}", dir.display());
    println!(
        "  quota: {:.1} GB per hub; {}",
        config.quota_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        match &config.owners {
            Some(o) => format!("{} hubs may keep queues", o.len()),
            None => "any hub may keep queues".into(),
        }
    );
    match relay.live_url() {
        Some(url) => println!(
            "  live:  carries live connections at {url} — hubs use it by themselves{}",
            if config.network.is_local() {
                String::new()
            } else {
                format!(
                    " (TCP port {} must be reachable)",
                    config.live_port.unwrap_or_default()
                )
            }
        ),
        None => println!("  live:  off — the mailbox only"),
    }
    if let Some(port) = relay.discovery_port() {
        println!(
            "         answers hubs' \"where do you see me?\" on UDP {port}, so hubs behind \
             routers can meet directly{}",
            if config.network.is_local() {
                ""
            } else {
                " (it must be reachable too)"
            }
        );
    }
    if let Some((public, port)) = relay.forwarded() {
        println!(
            "         your router forwards TCP {port} here (UPnP): hubs anywhere reach it at {public}"
        );
    }
    // A local-network address reaches only hubs on that network: said, with
    // what it would take to reach the rest.
    if let Some(host) = relay
        .live_url()
        .and_then(|u| u.parse::<iroh::RelayUrl>().ok())
        .and_then(|u| u.host_str().map(str::to_string))
    {
        let private = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| match ip {
                std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback(),
                std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
            });
        if private && !config.network.is_local() {
            let udp = relay
                .discovery_port()
                .map(|p| format!(" and UDP {p}"))
                .unwrap_or_default();
            println!(
                "         {host} is a local-network address, and the router did not forward the \
                 ports by itself: hubs elsewhere reach it once it forwards TCP {}{udp} here and \
                 you give --host your public address or name",
                config.live_port.unwrap_or_default()
            );
        }
    }
    // The address carries the live relay's fingerprint: the hub it is
    // given to trusts this relay's certificate from the start.
    let print = relay.live_fingerprint();
    match config.network {
        Network::Internet => println!(
            "Give hubs this: TESSERA_RELAY={}",
            tessera_relay::relay_address(&relay.id(), print.as_deref())
        ),
        Network::Loopback | Network::Relayed => println!(
            "Give hubs this: TESSERA_RELAY='{}'",
            tessera_relay::relay_address(&addr, print.as_deref())
        ),
    }
    let _ = tokio::signal::ctrl_c().await;
    relay.shutdown().await;
}
