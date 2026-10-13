//! `tessera-relay` — run a mailbox for hubs (spec §9.3).
//!
//! ```text
//! tessera-relay [--data DIR] [--quota-gb N] [--owners FILE] [--loopback]
//! ```
//!
//! Prints the relay's address; give it to each hub as `TESSERA_RELAY`. The
//! relay holds only sealed items and can read none of them.

use std::collections::HashSet;
use std::path::PathBuf;

use tessera_relay::{load_or_create_key, Network, Relay, RelayConfig};

const USAGE: &str = "usage: tessera-relay [--data DIR] [--quota-gb N] [--owners FILE] [--loopback]

  --data DIR      where the relay keeps its key and items
                  (default: $XDG_DATA_HOME/tessera-relay or ~/.local/share/tessera-relay)
  --quota-gb N    the most one hub may keep here (default 10)
  --owners FILE   only these hub keys, one per line, may keep queues here
                  (default: any hub that knows the address)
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
    match config.network {
        Network::Internet => println!("Give hubs this: TESSERA_RELAY={}", relay.id()),
        Network::Loopback => println!("Give hubs this: TESSERA_RELAY='{addr}'"),
    }
    let _ = tokio::signal::ctrl_c().await;
    relay.shutdown().await;
}
