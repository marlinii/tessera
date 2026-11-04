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

pub mod frame;
mod mailroom;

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
    /// The internet, with nobody's server in the middle. A hub is found by
    /// its key through the BitTorrent Mainline DHT — millions of nodes, run
    /// by no one — and, on the same local network, by mDNS; it is dialled
    /// directly, the router opening a port where it will (UPnP, NAT-PMP,
    /// PCP). A relay that carries a connection two routers will not let
    /// through is used only when the owner names one, in
    /// `TESSERA_NAT_RELAYS`: their own, or one they chose. Tessera ships
    /// with none, and no company's servers are asked anything.
    Internet,
    /// This machine only, no relays, no lookup: for tests and for several
    /// hubs on one box. Everyone must be dialled by an address they gave.
    Loopback,
}

/// An iroh endpoint for `key` on `network`, not yet answering anything.
pub async fn bind(key: SecretKey, network: Network) -> Result<Endpoint, RelayError> {
    match network {
        Network::Internet => {
            let mut builder = Endpoint::builder(presets::Minimal)
                .secret_key(key)
                .address_lookup(iroh_mainline_address_lookup::DhtAddressLookup::builder())
                .address_lookup(iroh_mdns_address_lookup::MdnsAddressLookup::builder());
            if let Some(relays) = nat_relays()? {
                builder = builder.relay_mode(iroh::RelayMode::Custom(relays));
            }
            builder.bind().await
        }
        Network::Loopback => {
            Endpoint::builder(presets::Minimal)
                .secret_key(key)
                .bind_addr("127.0.0.1:0")
                .map_err(RelayError::transport)?
                .bind()
                .await
        }
    }
    .map_err(RelayError::transport)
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
    let text = text.trim();
    if let Ok(addr) = serde_json::from_str::<EndpointAddr>(text) {
        return Ok(addr);
    }
    let id: EndpointId = text
        .parse()
        .map_err(|_| RelayError::Invalid(format!("{text:?} is not an address or a key")))?;
    Ok(EndpointAddr::new(id))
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
}

impl Default for RelayConfig {
    fn default() -> Self {
        RelayConfig {
            quota_bytes: 10 * 1024 * 1024 * 1024,
            owners: None,
            network: Network::Internet,
        }
    }
}

/// The one refusal for a queue the asker may not use: missing and forbidden
/// read the same, so a relay is not an oracle for whose queues exist.
pub const NO_SUCH_QUEUE: &str = "no such queue";

struct Service {
    mailroom: Mailroom,
    config: RelayConfig,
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
        }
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
        let endpoint = bind(key, config.network).await?;
        let service = Arc::new(Service { mailroom, config });
        let router = Router::builder(endpoint)
            .accept(ALPN, Handler(service))
            .spawn();
        Ok(Relay { router })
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
        }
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
        let c = self
            .endpoint
            .connect(self.relay.clone(), ALPN)
            .await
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
        let mut tries = 0;
        let (reply, bytes) = loop {
            tries += 1;
            let attempt = async {
                let connection = self.connect().await?;
                let (mut send, mut recv) =
                    connection.open_bi().await.map_err(RelayError::transport)?;
                frame::write(&mut send, &header, body).await?;
                frame::read(&mut recv, frame::MAX_BODY).await
            }
            .await;
            match attempt {
                Ok(reply) => break reply,
                Err(RelayError::Transport(_)) if tries < 2 => self.forget().await,
                Err(e) => {
                    self.forget().await;
                    return Err(e);
                }
            }
        };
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
