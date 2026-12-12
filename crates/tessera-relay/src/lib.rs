//! # tessera-relay
//!
//! A mailbox for hubs that are not online at the same time (spec §9.3).
//!
//! Two hubs that are both up talk directly over iroh. When one of them is
//! asleep, the other can leave what it has for it here: a hub owns *queues*
//! on the relay, says which other hub keys may read each one or drop things
//! into it, and those hubs collect when they next come online.
//!
//! **The relay is trusted with availability and nothing else.** Everything a
//! hub leaves here is sealed before it arrives (`tessera-share::seal`): the
//! relay sees keys, sizes and timings — never a photo, a name, a place or a
//! content hash. It does enforce who may read and write each queue, but only
//! as a courtesy and to keep its own disk honest; a hub never relies on the
//! relay to keep a secret, because the relay could be anyone's machine.
//!
//! - [`Relay`] — the service: one iroh endpoint and one SQLite file.
//! - [`Mailbox`] — a hub's handle on a relay.
//! - [`frame`] — how a request and its reply are framed on a stream.
//! - [`Request`] — everything a hub can ask.
#![forbid(unsafe_code)]

pub mod forward;
pub mod frame;
mod mailroom;
pub mod tls;

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use iroh::endpoint::{presets, Connection};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use mailroom::{Access, Item, Mailroom};

/// The mailbox protocol's ALPN. Bumped when a request changes shape.
pub const ALPN: &[u8] = b"tessera/mailbox/1";

/// What went wrong talking to, or being, a relay.
#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    /// The relay answered, and the answer was no.
    #[error("refused: {0}")]
    Refused(String),
    /// The relay could not be reached, or the connection failed.
    #[error("transport: {0}")]
    Transport(String),
    /// Something arrived that is not what the protocol says.
    #[error("invalid: {0}")]
    Invalid(String),
    /// The relay's own storage failed.
    #[error("storage: {0}")]
    Storage(#[from] rusqlite::Error),
    /// A file could not be read or written.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl RelayError {
    pub(crate) fn transport(e: impl std::fmt::Display) -> Self {
        RelayError::Transport(e.to_string())
    }
}

/// Which network to join.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Network {
    /// The internet, with nobody's server in the middle. A hub is dialled at
    /// the addresses it gave (in an invite), found on the same local network
    /// by mDNS, and found by its key through the BitTorrent Mainline DHT —
    /// millions of nodes, run by no one — whose record names only its relay,
    /// never its own IP addresses (so by key alone only a hub with a relay
    /// is found). Connections are direct where they can be, the router
    /// opening a port where it will (UPnP, NAT-PMP, PCP). A relay that
    /// carries a connection two routers will not let through is used only
    /// when the owner names one: their own, or one they chose. Tessera ships
    /// with none, and no company's servers are asked anything.
    Internet,
    /// This machine only, no relays, no lookup: for tests and for several
    /// hubs on one box. Everyone must be dialled by an address they gave.
    Loopback,
    /// This machine only, and reachable *only* through a relay: no direct
    /// path at all, which is what two hubs behind routers that will not open
    /// a port are to each other. For tests of carrying live connections.
    Relayed,
}

impl Network {
    /// Whether this is one of the this-machine-only settings.
    pub fn is_local(self) -> bool {
        !matches!(self, Network::Internet)
    }
}

/// An iroh endpoint for `key` on `network`, not yet answering anything,
/// checking relay certificates against pins of its own, none yet.
pub async fn bind(key: SecretKey, network: Network) -> Result<Endpoint, RelayError> {
    bind_with(key, network, &tls::Pins::default()).await
}

/// An iroh endpoint for `key` on `network`, checking relay certificates
/// against `pins` (see `tls`).
pub async fn bind_with(
    key: SecretKey,
    network: Network,
    pins: &tls::Pins,
) -> Result<Endpoint, RelayError> {
    bind_as(key, network, pins, true).await
}

/// [`bind_with`], for an endpoint that only dials and is never dialled — a
/// phone, or a hub's one exchange under a key of its own: it looks others up
/// in the DHT and by mDNS, and leaves no word of itself in either.
pub async fn bind_dialler(
    key: SecretKey,
    network: Network,
    pins: &tls::Pins,
) -> Result<Endpoint, RelayError> {
    bind_as(key, network, pins, false).await
}

/// [`bind_with`], `findable` or not.
async fn bind_as(
    key: SecretKey,
    network: Network,
    pins: &tls::Pins,
    findable: bool,
) -> Result<Endpoint, RelayError> {
    match network {
        Network::Internet => internet(key, pins, None, findable).await,
        Network::Relayed => Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .ca_tls_config(pins.ca_tls_config())
            .clear_ip_transports()
            .relay_mode(iroh::RelayMode::Custom(iroh::RelayMap::empty()))
            .bind()
            .await
            .map_err(RelayError::transport),
        Network::Loopback => loopback(key, pins, 0).await,
    }
}

/// The endpoint on this machine only, on `port` (any, when 0).
async fn loopback(key: SecretKey, pins: &tls::Pins, port: u16) -> Result<Endpoint, RelayError> {
    Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .ca_tls_config(pins.ca_tls_config())
        .relay_mode(iroh::RelayMode::Custom(iroh::RelayMap::empty()))
        .bind_addr(std::net::SocketAddr::from(([127, 0, 0, 1], port)))
        .map_err(RelayError::transport)?
        .bind()
        .await
        .map_err(RelayError::transport)
}

/// [`bind_with`], on the IPv4 port `port` while it is free, any other when
/// it is not. A hub that comes back on the port it had is found again at
/// the address a phone or a peer kept, on a local network that drops the
/// multicast mDNS needs, without its address being published anywhere.
pub async fn bind_on(
    key: SecretKey,
    network: Network,
    pins: &tls::Pins,
    port: Option<u16>,
) -> Result<Endpoint, RelayError> {
    if let Some(port) = port.filter(|p| *p != 0) {
        let asked = match network {
            Network::Internet => internet(key.clone(), pins, Some(port), true).await,
            Network::Loopback => loopback(key.clone(), pins, port).await,
            // No sockets of its own to keep.
            Network::Relayed => return bind_with(key, network, pins).await,
        };
        if let Ok(endpoint) = asked {
            return Ok(endpoint);
        }
    }
    bind_with(key, network, pins).await
}

/// The endpoint on the open network: finding others through the DHT and
/// mDNS, and found through them when `findable`; on IPv4 port `port` when
/// one is asked for.
async fn internet(
    key: SecretKey,
    pins: &tls::Pins,
    port: Option<u16>,
    findable: bool,
) -> Result<Endpoint, RelayError> {
    let mut dht = iroh_mainline_address_lookup::DhtAddressLookup::builder();
    if !findable {
        dht = dht.no_publish();
    }
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .ca_tls_config(pins.ca_tls_config())
        .address_lookup(dht)
        .address_lookup(iroh_mdns_address_lookup::MdnsAddressLookup::builder().advertise(findable));
    if let Some(port) = port {
        // In place of the usual any-port IPv4 socket; IPv6 is as usual.
        builder = builder
            .bind_addr(std::net::SocketAddr::from(([0, 0, 0, 0], port)))
            .map_err(RelayError::transport)?;
    }
    // Relays are always spoken, so a peer's own relay can be dialled — a
    // hub uses the ones it is given (its own relay's, learned from it; any
    // the owner names), never a default list.
    let relays = nat_relays()?.unwrap_or_else(iroh::RelayMap::empty);
    builder = builder.relay_mode(iroh::RelayMode::Custom(relays));
    builder.bind().await.map_err(RelayError::transport)
}

/// The IPv4 port `endpoint` answers on, if it has one.
pub fn ipv4_port(endpoint: &Endpoint) -> Option<u16> {
    endpoint
        .bound_sockets()
        .into_iter()
        .find(|a| a.is_ipv4())
        .map(|a| a.port())
}

/// The relays the owner named to carry connections routers will not let
/// through (`TESSERA_NAT_RELAYS`: iroh relay URLs, separated by commas) —
/// none unless they did.
pub fn nat_relays() -> Result<Option<iroh::RelayMap>, RelayError> {
    let Some(list) = std::env::var("TESSERA_NAT_RELAYS")
        .ok()
        .filter(|v| !v.trim().is_empty())
    else {
        return Ok(None);
    };
    parse_relays(&list).map(Some)
}

fn parse_relays(list: &str) -> Result<iroh::RelayMap, RelayError> {
    let urls = list
        .split(',')
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(|u| {
            u.parse::<iroh::RelayUrl>()
                .map_err(|e| RelayError::Transport(format!("TESSERA_NAT_RELAYS: {u}: {e}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(urls.into_iter().collect())
}

/// A secret key from `path`, made on first use and written owner-read-only.
///
/// Losing it is losing the identity: whoever paired with it must pair again,
/// which is the right failure — the alternative is a key that can be
/// recovered by someone else.
pub fn load_or_create_key(path: &Path) -> std::io::Result<SecretKey> {
    if let Ok(bytes) = std::fs::read(path) {
        let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} is not a key", path.display()),
            )
        })?;
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let key = SecretKey::generate();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(path)?, &key.to_bytes())?;
    Ok(key)
}

/// Where to reach someone, from what they gave: a full address as JSON, or
/// just a key (hex or z-base-32) for address lookup to resolve.
pub fn parse_addr(text: &str) -> Result<EndpointAddr, RelayError> {
    // A relay's address may end in `#<fingerprint>` (see `relay_fingerprint`).
    let text = text.trim().split('#').next().unwrap_or_default().trim();
    if let Ok(addr) = serde_json::from_str::<EndpointAddr>(text) {
        return Ok(addr);
    }
    let id: EndpointId = text
        .parse()
        .map_err(|_| RelayError::Invalid(format!("{text:?} is not an address or a key")))?;
    Ok(EndpointAddr::new(id))
}

/// The fingerprint a relay's address carries after `#`: the certificate its
/// live relay serves, as `tessera relay` prints it — so the hub the owner
/// gives it to trusts that relay from the start, even when the relay can be
/// reached only through its live relay.
pub fn relay_fingerprint(text: &str) -> Option<String> {
    let (_, print) = text.trim().split_once('#')?;
    let print = print.trim().to_ascii_lowercase();
    (print.len() == 64 && print.bytes().all(|b| b.is_ascii_hexdigit())).then_some(print)
}

/// The relays an address list names, in the owner's order: entries
/// separated by `;` or new lines (a relay's address may itself hold commas
/// and spaces).
pub fn relay_list(text: &str) -> Vec<String> {
    text.split([';', '\n'])
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string)
        .collect()
}

/// A relay's address as the owner is given it: the address, and the live
/// relay's fingerprint when it has one.
pub fn relay_address(addr: &str, fingerprint: Option<&str>) -> String {
    match fingerprint {
        Some(print) => format!("{addr}#{print}"),
        None => addr.to_string(),
    }
}

/// Everything a hub can ask a relay.
///
/// A queue is named by its owner's key and a name the owner chose, so no
/// hub can take another's name. The asker is always the key the transport
/// authenticated; a request never says who is asking.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Leave an item; the body is the item. The owner writes under any key
    /// and replaces what was there. Anyone else needs write access, and what
    /// they leave is filed under `from/<their key>/` so it can never replace
    /// the owner's items or anyone else's.
    Put {
        /// The queue's owner, hex.
        owner: String,
        /// The queue.
        queue: String,
        /// The item's key within it.
        key: String,
    },
    /// The items in a queue changed since `after` (a sequence number from
    /// an earlier list; 0 for everything). Owner and readers only.
    List {
        /// The queue's owner, hex.
        owner: String,
        /// The queue.
        queue: String,
        /// Only items newer than this.
        #[serde(default)]
        after: i64,
    },
    /// One item's bytes. Owner and readers only.
    Get {
        /// The queue's owner, hex.
        owner: String,
        /// The queue.
        queue: String,
        /// The item.
        key: String,
    },
    /// Remove an item from one of the asker's own queues.
    Delete {
        /// The queue.
        queue: String,
        /// The item.
        key: String,
    },
    /// Let `endpoint` read, or write, one of the asker's own queues.
    Allow {
        /// The queue.
        queue: String,
        /// The other hub's key, hex.
        endpoint: String,
        /// What it may do.
        access: Access,
    },
    /// Take back everything `endpoint` was allowed on one of the asker's
    /// queues. Effective on its next request.
    Deny {
        /// The queue.
        queue: String,
        /// The other hub's key, hex.
        endpoint: String,
    },
    /// Remove one of the asker's queues, its items and everyone's access.
    Drop {
        /// The queue.
        queue: String,
    },
    /// How much the asker is storing here, and how much it may.
    Usage,
    /// Where this relay carries live connections, if it does: the URL of
    /// its iroh relay, for a hub to use as its home relay.
    Live,
    /// An owner is inviting someone new: on a relay kept for named owners,
    /// carry newcomers' live connections too for this many minutes (at most
    /// an hour) — so they can pair through it — after which only owners
    /// and the hubs they let in are carried again.
    Expect {
        /// How long the invite is good for.
        minutes: u64,
    },
}

/// How a relay is run.
#[derive(Clone, Debug)]
pub struct RelayConfig {
    /// The most one hub may keep here, counting what others leave in its
    /// queues.
    pub quota_bytes: u64,
    /// The only hubs that may own queues. `None` lets any hub — fine for a
    /// relay only your family knows the address of, and bounded by the quota
    /// either way. Anyone an owner allows may read or write its queues.
    pub owners: Option<HashSet<String>>,
    /// Which network to join.
    pub network: Network,
    /// Carry live connections too, on this TCP port — `None` to keep only
    /// the mailbox. On a this-machine-only network, any free port.
    pub live_port: Option<u16>,
    /// The name or address hubs reach this machine by, when its own
    /// addresses are not it — behind a router that forwards the port, say.
    pub host: Option<String>,
    /// Ask a home router to forward the live port (UPnP) when this machine
    /// has no public address of its own and no `host` was given.
    pub forward: bool,
    /// Answer hubs' "where do you see me?" on this UDP port (QUIC address
    /// discovery): a hub learns the address the internet sees it at, which
    /// is what lets two hubs behind routers reach each other *directly*
    /// rather than through this relay. `None` to answer nothing.
    pub discovery_port: Option<u16>,
}

/// The UDP port address discovery is answered on unless told otherwise —
/// iroh's own.
pub const DISCOVERY_PORT: u16 = 7842;

pub use iroh_relay::RelayQuicConfig;

/// Where a relay carries live connections, as it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRelay {
    /// Its URL.
    pub url: iroh::RelayUrl,
    /// The UDP port it answers address discovery on, if it does.
    pub discovery_port: Option<u16>,
}

impl LiveRelay {
    /// How an endpoint should know it.
    pub fn config(&self) -> std::sync::Arc<iroh::RelayConfig> {
        std::sync::Arc::new(iroh::RelayConfig::new(
            self.url.clone(),
            self.discovery_port.map(RelayQuicConfig::new),
        ))
    }
}

/// The TCP port live connections are carried on unless told otherwise.
pub const LIVE_PORT: u16 = 3340;

impl Default for RelayConfig {
    fn default() -> Self {
        RelayConfig {
            quota_bytes: 10 * 1024 * 1024 * 1024,
            owners: None,
            network: Network::Internet,
            live_port: Some(LIVE_PORT),
            host: None,
            forward: true,
            discovery_port: Some(DISCOVERY_PORT),
        }
    }
}

/// How long a hub waits to reach a relay, or to open a request on it, before
/// taking it for gone.
const REACH: std::time::Duration = std::time::Duration::from_secs(8);

/// How long a relay that did not answer is taken for gone.
const DOWN_FOR: std::time::Duration = std::time::Duration::from_secs(30);

/// The one refusal for a queue the asker may not use: missing and forbidden
/// read the same, so a relay is not an oracle for whose queues exist.
pub const NO_SUCH_QUEUE: &str = "no such queue";

struct Service {
    mailroom: Mailroom,
    config: RelayConfig,
    /// Where live connections are carried, once the server runs, the
    /// fingerprint of the certificate it serves them with, and the port it
    /// answers address discovery on.
    live: std::sync::OnceLock<(String, String, Option<u16>)>,
    /// Until when newcomers are carried, while an owner's invite is open.
    open_until: std::sync::Mutex<Option<std::time::Instant>>,
    /// The relay's own key: its mailbox is reached through its live relay
    /// too, so it is always let in.
    me: String,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service").finish_non_exhaustive()
    }
}

fn ok(mut header: Value) -> (Value, Vec<u8>) {
    header["ok"] = json!(true);
    (header, Vec::new())
}

fn no(message: &str) -> (Value, Vec<u8>) {
    (json!({ "ok": false, "error": message }), Vec::new())
}

/// Item keys and queue names: short, printable, unambiguous.
fn valid_name(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.chars()
            .all(|c| c.is_ascii_graphic() && c != '\\' && c != '"')
}

impl Service {
    /// Decide one request from `asker`. Everything that touches the disk.
    fn decide(&self, asker: &str, header: Value, body: Vec<u8>) -> (Value, Vec<u8>) {
        let request: Request = match serde_json::from_value(header) {
            Ok(r) => r,
            Err(_) => return no("that request is not understood"),
        };
        match self.answer(asker, request, body) {
            Ok(reply) => reply,
            Err(RelayError::Refused(message)) => no(&message),
            // The relay's own trouble is not the asker's business in detail.
            Err(e) => {
                eprintln!("tessera-relay: {e}");
                no("the relay could not do that")
            }
        }
    }

    fn may_own(&self, asker: &str) -> bool {
        self.config
            .owners
            .as_ref()
            .is_none_or(|owners| owners.contains(asker))
    }

    fn answer(
        &self,
        asker: &str,
        request: Request,
        body: Vec<u8>,
    ) -> Result<(Value, Vec<u8>), RelayError> {
        let room = &self.mailroom;
        let refuse = |m: &str| Err(RelayError::Refused(m.to_string()));
        match request {
            Request::Put { owner, queue, key } => {
                if !valid_name(&queue, 128) || !valid_name(&key, 512) {
                    return refuse("that name is not allowed");
                }
                let key = if owner == asker {
                    if !self.may_own(asker) {
                        return refuse("this relay does not keep queues for you");
                    }
                    if key.starts_with("from/") {
                        return refuse("that name is not allowed");
                    }
                    key
                } else {
                    if !room.allowed(&owner, &queue, asker, Access::Write)? {
                        return refuse(NO_SUCH_QUEUE);
                    }
                    format!("from/{asker}/{key}")
                };
                let size = body.len() as u64;
                let used = room.usage(&owner)? - room.size_of(&owner, &queue, &key)?;
                if used + size > self.config.quota_bytes {
                    return refuse("that would go over the quota on this relay");
                }
                let seq = room.put(&owner, &queue, &key, &body)?;
                Ok(ok(json!({ "key": key, "seq": seq })))
            }
            Request::List {
                owner,
                queue,
                after,
            } => {
                if owner != asker && !room.allowed(&owner, &queue, asker, Access::Read)? {
                    return refuse(NO_SUCH_QUEUE);
                }
                Ok(ok(json!({ "items": room.list(&owner, &queue, after)? })))
            }
            Request::Get { owner, queue, key } => {
                if owner != asker && !room.allowed(&owner, &queue, asker, Access::Read)? {
                    return refuse(NO_SUCH_QUEUE);
                }
                match room.get(&owner, &queue, &key)? {
                    Some(bytes) => Ok((json!({ "ok": true }), bytes)),
                    None => refuse("no such item"),
                }
            }
            Request::Delete { queue, key } => {
                let gone = room.delete(asker, &queue, &key)?;
                Ok(ok(json!({ "deleted": gone })))
            }
            Request::Allow {
                queue,
                endpoint,
                access,
            } => {
                if !self.may_own(asker) {
                    return refuse("this relay does not keep queues for you");
                }
                if !valid_name(&queue, 128) || endpoint.parse::<EndpointId>().is_err() {
                    return refuse("that name is not allowed");
                }
                room.allow(asker, &queue, &endpoint, access)?;
                Ok(ok(json!({})))
            }
            Request::Deny { queue, endpoint } => {
                room.deny(asker, &queue, &endpoint)?;
                Ok(ok(json!({})))
            }
            Request::Drop { queue } => {
                let items = room.drop_queue(asker, &queue)?;
                Ok(ok(json!({ "deleted": items })))
            }
            Request::Usage => Ok(ok(json!({
                "used": room.usage(asker)?,
                "quota": self.config.quota_bytes,
            }))),
            Request::Live => Ok(ok(match self.live.get() {
                Some((url, tls, discovery)) => {
                    json!({ "url": url, "tls": tls, "discovery_port": discovery })
                }
                None => json!({ "url": null }),
            })),
            Request::Expect { minutes } => {
                if !self.may_own(asker) {
                    return refuse("this relay does not keep queues for you");
                }
                let until = std::time::Instant::now()
                    + std::time::Duration::from_secs(minutes.min(60) * 60);
                let mut open = self.open_until.lock().unwrap_or_else(|e| e.into_inner());
                if open.is_none_or(|t| t < until) {
                    *open = Some(until);
                }
                Ok(ok(json!({})))
            }
        }
    }

    /// Whether `endpoint` may have its live connections carried here: on a
    /// relay any hub may use, anyone — capped per connection; on one kept
    /// for named owners, those owners and the hubs they let in.
    fn admits(&self, endpoint: &str) -> bool {
        if endpoint == self.me {
            return true;
        }
        match &self.config.owners {
            None => true,
            Some(owners) => {
                let inviting = self
                    .open_until
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some_and(|t| t > std::time::Instant::now());
                inviting
                    || owners.contains(endpoint)
                    || self.mailroom.mentions(endpoint).unwrap_or(false)
            }
        }
    }
}

/// The live relay's door (see [`Service::admits`]).
#[derive(Debug)]
struct Door(Arc<Service>);

impl iroh_relay::server::AccessControl for Door {
    async fn on_connect(
        &self,
        request: &iroh_relay::server::ClientRequest,
    ) -> iroh_relay::server::Access {
        let id = request.endpoint_id().to_string();
        let service = self.0.clone();
        let admitted = tokio::task::spawn_blocking(move || service.admits(&id))
            .await
            .unwrap_or(false);
        if admitted {
            iroh_relay::server::Access::Allow
        } else {
            iroh_relay::server::Access::Deny {
                reason: Some("this relay carries only the hubs it keeps queues for".into()),
            }
        }
    }
}

/// What one client may send through the live relay each second: enough for
/// photos, not enough to make the machine someone else's free pipe.
const LIVE_BYTES_PER_SECOND: u32 = 16 * 1024 * 1024;

/// The address this machine's live relay is reached at: the owner's word
/// for it, else the endpoint's own — a public address first, then one on
/// the local network — and on a this-machine-only network, loopback.
async fn live_host(endpoint: &Endpoint, config: &RelayConfig) -> String {
    if let Some(host) = config.host.as_deref().filter(|h| !h.is_empty()) {
        return host.to_string();
    }
    if config.network.is_local() {
        return "127.0.0.1".into();
    }
    // The endpoint learns its interfaces' addresses as it comes up.
    let mut best: Option<std::net::IpAddr> = None;
    for _ in 0..20 {
        let ips: Vec<std::net::IpAddr> = endpoint
            .addr()
            .ip_addrs()
            .map(|a| a.ip())
            .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
            .collect();
        let public = |ip: &std::net::IpAddr| match ip {
            std::net::IpAddr::V4(v4) => {
                // 100.64.0.0/10 is a carrier's NAT, not the internet.
                let cgnat = v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64;
                !v4.is_private() && !v4.is_link_local() && !cgnat
            }
            std::net::IpAddr::V6(v6) => !v6.is_unicast_link_local() && !v6.is_unique_local(),
        };
        best = ips
            .iter()
            .find(|ip| ip.is_ipv4() && public(ip))
            .or_else(|| ips.iter().find(|ip| public(ip)))
            .or_else(|| ips.iter().find(|ip| ip.is_ipv4()))
            .or(ips.first())
            .copied();
        if best.is_some_and(|ip| public(&ip)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    match best {
        Some(std::net::IpAddr::V6(v6)) => format!("[{v6}]"),
        Some(ip) => ip.to_string(),
        None => "127.0.0.1".into(),
    }
}

struct Handler(Arc<Service>);

impl std::fmt::Debug for Handler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl ProtocolHandler for Handler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let asker = connection.remote_id().to_string();
        while let Ok((mut send, mut recv)) = connection.accept_bi().await {
            let service = self.0.clone();
            let asker = asker.clone();
            // A failed stream is that request's problem, not the connection's.
            let _ = async move {
                let (header, body) = frame::read(&mut recv, frame::MAX_BODY).await?;
                let (reply, bytes) =
                    tokio::task::spawn_blocking(move || service.decide(&asker, header, body))
                        .await
                        .map_err(|e| RelayError::Invalid(e.to_string()))?;
                frame::write(&mut send, &reply, &bytes).await
            }
            .await;
        }
        Ok(())
    }
}

/// A running relay.
pub struct Relay {
    router: Router,
    /// The live relay server, while it runs.
    live: Option<iroh_relay::server::Server>,
    /// The live port forwarded on a home router, while it is.
    forwarded: Option<forward::Forwarded>,
    /// The address-discovery port forwarded there too.
    discovery_forwarded: Option<forward::Forwarded>,
    service: Arc<Service>,
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relay").field("id", &self.id()).finish()
    }
}

impl Relay {
    /// Start answering as `key`, keeping items in `dir/relay.db`.
    pub async fn start(
        dir: &Path,
        key: SecretKey,
        config: RelayConfig,
    ) -> Result<Self, RelayError> {
        std::fs::create_dir_all(dir)?;
        let mailroom = Mailroom::open(&dir.join("relay.db"))?;
        let pins = tls::Pins::default();
        let endpoint = bind_with(key, config.network, &pins).await?;
        let service = Arc::new(Service {
            mailroom,
            config: config.clone(),
            live: std::sync::OnceLock::new(),
            open_until: std::sync::Mutex::new(None),
            me: endpoint.id().to_string(),
        });
        let mut forwarded = None;
        let mut discovery_forwarded = None;
        let live = match config.live_port {
            None => None,
            Some(port) => {
                let bind: std::net::SocketAddr = if config.network.is_local() {
                    ([127, 0, 0, 1], 0).into()
                } else {
                    ([0, 0, 0, 0], port).into()
                };
                // TLS with the relay's own certificate (see `tls`); plain
                // HTTP is kept to this machine, where nothing uses it.
                let (cert, key, print) = tls::relay_certificate(dir)?;
                let mut relay = iroh_relay::server::RelayConfig::new(([127, 0, 0, 1], 0));
                relay.tls = Some(iroh_relay::server::TlsConfig::new(
                    bind,
                    iroh_relay::server::CertConfig::Manual {
                        server_config: tls::server_config(cert, key)?,
                    },
                ));
                relay.access = Arc::new(Door(service.clone()));
                if let Some(rate) = std::num::NonZeroU32::new(LIVE_BYTES_PER_SECOND) {
                    relay.limits.client_rx = Some(iroh_relay::server::ClientRateLimit::new(rate));
                }
                let mut server_config = iroh_relay::server::ServerConfig::default();
                server_config.relay = Some(relay);
                if let Some(discovery) = config.discovery_port {
                    let bind: std::net::SocketAddr = if config.network.is_local() {
                        ([127, 0, 0, 1], 0).into()
                    } else {
                        ([0, 0, 0, 0], discovery).into()
                    };
                    // Same certificate as the live port: hubs check it the
                    // same way, by its fingerprint.
                    server_config.quic = Some(iroh_relay::server::QuicConfig::new(bind));
                }
                let server = iroh_relay::server::Server::spawn(server_config)
                    .await
                    .map_err(|e| RelayError::Transport(format!("live relay: {e}")))?;
                let port = server
                    .https_addr()
                    .map(|a| a.port())
                    .ok_or_else(|| RelayError::Transport("live relay has no address".into()))?;
                let mut host = live_host(&endpoint, &config).await;
                // Only a local-network address of its own: ask the router.
                let local_only = host
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| !forward::is_public(ip));
                if config.forward
                    && config.host.is_none()
                    && !config.network.is_local()
                    && local_only
                {
                    if let Some(f) = forward::forward_tcp(port).await {
                        host = match f.public {
                            std::net::IpAddr::V6(v6) => format!("[{v6}]"),
                            ip => ip.to_string(),
                        };
                        forwarded = Some(f);
                    }
                }
                // Outside, the router may have chosen another port.
                let port = forwarded.as_ref().map_or(port, |f| f.port);
                let url = format!("https://{host}:{port}");
                let mut discovery = server.quic_addr().map(|a| a.port());
                if forwarded.is_some() {
                    // The router is forwarding: it is asked for this one too.
                    discovery = match discovery {
                        Some(p) => match forward::forward_udp(p).await {
                            Some(f) => {
                                let outside = f.port;
                                discovery_forwarded = Some(f);
                                Some(outside)
                            }
                            None => None,
                        },
                        None => None,
                    };
                }
                // Its own mailbox is carried through it too, so it vouches
                // for itself.
                pins.pin(host.trim_start_matches('[').trim_end_matches(']'), &print);
                let parsed: iroh::RelayUrl = url
                    .parse()
                    .map_err(|e| RelayError::Transport(format!("live relay {url}: {e}")))?;
                // The relay's own mailbox is reached through it too.
                endpoint
                    .insert_relay(
                        parsed.clone(),
                        // Not asked "where do you see me?": it would be
                        // asking itself.
                        LiveRelay {
                            url: parsed,
                            discovery_port: None,
                        }
                        .config(),
                    )
                    .await;
                let _ = service.live.set((url, print, discovery));
                Some(server)
            }
        };
        let router = Router::builder(endpoint)
            .accept(ALPN, Handler(service.clone()))
            .spawn();
        Ok(Relay {
            router,
            live,
            forwarded,
            discovery_forwarded,
            service,
        })
    }

    /// Where this relay carries live connections, if it does.
    pub fn live_url(&self) -> Option<String> {
        self.service.live.get().map(|(url, _, _)| url.clone())
    }

    /// The router's public address and the port it forwards here, when it
    /// was asked to and did.
    pub fn forwarded(&self) -> Option<(std::net::IpAddr, u16)> {
        self.forwarded.as_ref().map(|f| (f.public, f.port))
    }

    /// The fingerprint of the certificate it carries them with.
    pub fn live_fingerprint(&self) -> Option<String> {
        self.service.live.get().map(|(_, print, _)| print.clone())
    }

    /// How many times hubs have asked "where do you see me?", and how many
    /// of them were answered — a hub that does not trust this relay's
    /// certificate breaks off before it is.
    pub fn discovery_counts(&self) -> (u64, u64) {
        self.live.as_ref().map_or((0, 0), |server| {
            let m = &server.metrics().server;
            (m.qad_incoming.get(), m.qad_connections.get())
        })
    }

    /// The UDP port it answers address discovery on, if it does.
    pub fn discovery_port(&self) -> Option<u16> {
        self.service.live.get().and_then(|(_, _, port)| *port)
    }

    /// The relay's key, hex.
    pub fn id(&self) -> String {
        self.router.endpoint().id().to_string()
    }

    /// Where the relay can be reached right now.
    pub fn addr(&self) -> EndpointAddr {
        self.router.endpoint().addr()
    }

    /// Stop answering.
    pub async fn shutdown(self) {
        let _ = self.router.shutdown().await;
        if let Some(live) = self.live {
            let _ = live.shutdown().await;
        }
        if let Some(forwarded) = self.forwarded {
            forwarded.close();
        }
        if let Some(forwarded) = self.discovery_forwarded {
            forwarded.close();
        }
    }
}

/// A hub's handle on one relay.
///
/// Keeps one connection open and reopens it when it drops, so a publish of a
/// thousand previews is a thousand streams, not a thousand handshakes.
pub struct Mailbox {
    endpoint: Endpoint,
    relay: EndpointAddr,
    connection: tokio::sync::Mutex<Option<Connection>>,
    /// Until when the relay is taken for gone, after it did not answer: a
    /// hub with other relays asks them meanwhile instead of waiting again.
    down_until: std::sync::Mutex<Option<std::time::Instant>>,
    /// Where what the relay vouches for is recorded: its endpoint's pins.
    pins: tls::Pins,
}

impl std::fmt::Debug for Mailbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mailbox")
            .field("relay", &self.relay.id)
            .finish_non_exhaustive()
    }
}

impl Mailbox {
    /// Talk to `relay` from `endpoint` (the hub's own, so the relay sees the
    /// hub's key).
    pub fn new(endpoint: Endpoint, relay: EndpointAddr) -> Self {
        Mailbox {
            endpoint,
            relay,
            connection: tokio::sync::Mutex::new(None),
            down_until: std::sync::Mutex::new(None),
            pins: tls::Pins::default(),
        }
    }

    /// Record what the relay vouches for in `pins` — the endpoint's own.
    pub fn with_pins(mut self, pins: tls::Pins) -> Self {
        self.pins = pins;
        self
    }

    /// This hub's key, hex: the owner half of its own queues' names.
    pub fn me(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// The relay's key, hex.
    pub fn relay_id(&self) -> String {
        self.relay.id.to_string()
    }

    async fn connect(&self) -> Result<Connection, RelayError> {
        let mut slot = self.connection.lock().await;
        if let Some(c) = slot.as_ref() {
            if c.close_reason().is_none() {
                return Ok(c.clone());
            }
        }
        let c = tokio::time::timeout(REACH, self.endpoint.connect(self.relay.clone(), ALPN))
            .await
            .map_err(|_| RelayError::Transport("the relay could not be reached".into()))?
            .map_err(RelayError::transport)?;
        *slot = Some(c.clone());
        Ok(c)
    }

    async fn forget(&self) {
        self.connection.lock().await.take();
    }

    /// One request, one reply; a stale connection is reopened once.
    async fn call(&self, request: &Request, body: &[u8]) -> Result<(Value, Vec<u8>), RelayError> {
        let header =
            serde_json::to_value(request).map_err(|e| RelayError::Invalid(e.to_string()))?;
        if self
            .down_until
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|t| t > std::time::Instant::now())
        {
            return Err(RelayError::Transport(
                "the relay did not answer just now".into(),
            ));
        }
        let mut tries = 0;
        let (reply, bytes) = loop {
            tries += 1;
            let attempt = async {
                let connection = self.connect().await?;
                // A relay that has gone away answers nothing at all: give
                // up on it soon, so a hub's other relays are asked instead.
                let (mut send, mut recv) = tokio::time::timeout(REACH, connection.open_bi())
                    .await
                    .map_err(|_| RelayError::Transport("the relay did not answer".into()))?
                    .map_err(RelayError::transport)?;
                frame::write(&mut send, &header, body).await?;
                frame::read(&mut recv, frame::MAX_BODY).await
            }
            .await;
            match attempt {
                Ok(reply) => break reply,
                Err(RelayError::Transport(_)) if tries < 2 => self.forget().await,
                Err(e) => {
                    self.forget().await;
                    if matches!(e, RelayError::Transport(_)) {
                        *self.down_until.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(std::time::Instant::now() + DOWN_FOR);
                    }
                    return Err(e);
                }
            }
        };
        *self.down_until.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if reply["ok"].as_bool() != Some(true) {
            let message = reply["error"].as_str().unwrap_or("refused").to_string();
            return Err(RelayError::Refused(message));
        }
        Ok((reply, bytes))
    }

    /// Leave `body` under `key` in `owner`'s `queue`. Returns the key it was
    /// filed under (prefixed when the queue is someone else's).
    pub async fn put(
        &self,
        owner: &str,
        queue: &str,
        key: &str,
        body: &[u8],
    ) -> Result<String, RelayError> {
        let request = Request::Put {
            owner: owner.into(),
            queue: queue.into(),
            key: key.into(),
        };
        let (reply, _) = self.call(&request, body).await?;
        Ok(reply["key"].as_str().unwrap_or(key).to_string())
    }

    /// The items in `owner`'s `queue` newer than `after`.
    pub async fn list(
        &self,
        owner: &str,
        queue: &str,
        after: i64,
    ) -> Result<Vec<Item>, RelayError> {
        let request = Request::List {
            owner: owner.into(),
            queue: queue.into(),
            after,
        };
        let (reply, _) = self.call(&request, &[]).await?;
        serde_json::from_value(reply["items"].clone())
            .map_err(|e| RelayError::Invalid(e.to_string()))
    }

    /// One item's bytes.
    pub async fn get(&self, owner: &str, queue: &str, key: &str) -> Result<Vec<u8>, RelayError> {
        let request = Request::Get {
            owner: owner.into(),
            queue: queue.into(),
            key: key.into(),
        };
        Ok(self.call(&request, &[]).await?.1)
    }

    /// Remove an item from one of this hub's queues.
    pub async fn delete(&self, queue: &str, key: &str) -> Result<bool, RelayError> {
        let request = Request::Delete {
            queue: queue.into(),
            key: key.into(),
        };
        Ok(self.call(&request, &[]).await?.0["deleted"].as_bool() == Some(true))
    }

    /// Let `endpoint` read or write one of this hub's queues.
    pub async fn allow(
        &self,
        queue: &str,
        endpoint: &str,
        access: Access,
    ) -> Result<(), RelayError> {
        let request = Request::Allow {
            queue: queue.into(),
            endpoint: endpoint.into(),
            access,
        };
        self.call(&request, &[]).await.map(|_| ())
    }

    /// Take back everything `endpoint` may do on one of this hub's queues.
    pub async fn deny(&self, queue: &str, endpoint: &str) -> Result<(), RelayError> {
        let request = Request::Deny {
            queue: queue.into(),
            endpoint: endpoint.into(),
        };
        self.call(&request, &[]).await.map(|_| ())
    }

    /// Remove one of this hub's queues entirely. Returns how many items went.
    pub async fn drop_queue(&self, queue: &str) -> Result<u64, RelayError> {
        let request = Request::Drop {
            queue: queue.into(),
        };
        Ok(self.call(&request, &[]).await?.0["deleted"]
            .as_u64()
            .unwrap_or(0))
    }

    /// Bytes this hub keeps on the relay, and its quota there.
    pub async fn usage(&self) -> Result<(u64, u64), RelayError> {
        let (reply, _) = self.call(&Request::Usage, &[]).await?;
        Ok((
            reply["used"].as_u64().unwrap_or(0),
            reply["quota"].as_u64().unwrap_or(0),
        ))
    }

    /// Say an invite is open for `minutes`, so a relay kept for named owners
    /// carries the newcomer's connections while they pair. A relay from
    /// before that, which does not know the question, is fine without it.
    pub async fn expect(&self, minutes: u64) -> Result<(), RelayError> {
        match self.call(&Request::Expect { minutes }, &[]).await {
            Ok(_) | Err(RelayError::Refused(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Where the relay carries live connections, if it does — and, the
    /// answer coming over a connection to the relay's own key, its
    /// certificate's fingerprint is vouched for here and now (see `tls`).
    /// A relay from before that, which does not know the question, answers
    /// `None`.
    pub async fn live(&self) -> Result<Option<LiveRelay>, RelayError> {
        let reply = match self.call(&Request::Live, &[]).await {
            Ok((reply, _)) => reply,
            Err(RelayError::Refused(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some(text) = reply["url"].as_str() else {
            return Ok(None);
        };
        let url: iroh::RelayUrl = text
            .parse()
            .map_err(|e| RelayError::Invalid(format!("live relay {text}: {e}")))?;
        if let (Some(host), Some(print)) = (tls::host_of(&url), reply["tls"].as_str()) {
            self.pins.pin(&host, print);
        }
        let discovery_port = reply["discovery_port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok());
        Ok(Some(LiveRelay {
            url,
            discovery_port,
        }))
    }
}

#[cfg(test)]
mod network_tests {
    use super::*;

    #[test]
    fn relays_are_only_the_ones_the_owner_names() {
        let map = parse_relays("https://relay.example.org, https://other.example.net/").unwrap();
        assert_eq!(map.len(), 2);
        assert!(parse_relays("not a url").is_err());
        assert_eq!(parse_relays(" , ").unwrap().len(), 0);
    }
}
