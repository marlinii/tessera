//! A hub on the network: one iroh endpoint, answering peers and asking them.
//!
//! The endpoint's key *is* the hub's identity (spec §9.3). Every connection
//! is mutually authenticated by the transport, so the answering side knows
//! which key is asking before it reads a byte, and the asking side knows it
//! reached the key it dialled. Nothing above this layer ever takes a peer's
//! word for who it is.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, DynProtocolHandler, ProtocolHandler, Router};
use iroh::{EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tessera_core::{ContentLevel, MemoryLevel, Peer, PendingRemoval, Role, Timestamp};

use crate::invite::{hex, secret_hash, Invite};
use crate::policy::{self, Places, ShareLibrary, ALREADY_PAIRED, NOT_PAIRED};
use crate::relay::{self, Mirror, PublishReport, SyncReport};
use crate::wire::{read_frame, write_frame, Question, Request, Size, ALPN, MAX_BODY};
use crate::ShareError;
use tessera_relay::Mailbox;

/// How long to wait for another hub to answer a dial. Long enough for a
/// hole-punch across the internet; short enough that an offline peer falls
/// back to its relay before the person looking gives up.
pub const DIAL_TIMEOUT: Duration = Duration::from_secs(6);

/// How long a hub that did not answer is taken to be offline before it is
/// dialled again.
pub const RETRY_AFTER: Duration = Duration::from_secs(30);

/// How long an invite stays good when nobody says otherwise.
pub const DEFAULT_INVITE_TTL: Duration = Duration::from_secs(10 * 60);

pub use tessera_relay::Network;

/// What a hub is called and where it keeps things.
#[derive(Clone, Debug)]
pub struct HubConfig {
    /// The name peers see.
    pub name: String,
    /// Previews and received photos.
    pub places: Places,
    /// Which network to join.
    pub network: Network,
    /// The IPv4 port to answer on, while it is free — the one it had last
    /// time, so the addresses phones and peers kept still lead here. Any
    /// port when `None` or taken.
    pub port: Option<u16>,
}

/// The hub's secret key, from `path`, made on first use.
///
/// Written owner-read-only. Losing it is losing the hub's identity: every
/// peer would have to pair again, which is the right failure — the
/// alternative is a key that can be recovered by someone else.
pub fn load_or_create_key(path: &Path) -> Result<SecretKey, ShareError> {
    Ok(tessera_relay::load_or_create_key(path)?)
}

/// A hub key from its 32 bytes, as hex — how the library keeps it, inside
/// its encrypted database.
pub fn key_from_hex(hex: &str) -> Result<SecretKey, ShareError> {
    let hex = hex.trim();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ShareError::Invalid("a hub key is 64 hex digits".into()));
    }
    let mut bytes = [0u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
            .map_err(|e| ShareError::Invalid(e.to_string()))?;
    }
    Ok(SecretKey::from_bytes(&bytes))
}

/// A hub key as hex, for the library to keep.
pub fn key_to_hex(key: &SecretKey) -> zeroize::Zeroizing<String> {
    zeroize::Zeroizing::new(key.to_bytes().iter().map(|b| format!("{b:02x}")).collect())
}

/// A new hub key.
pub fn new_key() -> SecretKey {
    SecretKey::generate()
}

/// A share as the receiving side sees it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RemoteShare {
    /// The share's id on the owner's hub.
    pub id: i64,
    /// What the owner called it — all a peer is told of its scope. Read
    /// from `album` too, which is what a share was named by before scopes,
    /// and what a mirror collected then still says.
    #[serde(alias = "album")]
    pub name: Option<String>,
    /// What we may do.
    pub role: Role,
    /// How much of the pixels we get.
    pub content: ContentLevel,
    /// How much of the library's knowledge we get.
    pub memory: MemoryLevel,
    /// How many photos it holds, when listed.
    #[serde(default)]
    pub photos: usize,
    /// Whether our agents may search it (spec §8.7). Absent from what an
    /// older hub says, and then it is no.
    #[serde(default)]
    pub agents: bool,
    /// Whether it is a space — a gallery other members see and add to too.
    #[serde(default)]
    pub space: bool,
    /// In a space, who else is in it besides us and the owner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<Member>,
}

/// Someone else in a space, as its owner tells us.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Member {
    /// The name their hub paired under.
    pub name: String,
    /// What they may do there.
    pub role: Role,
}

/// What a peer's hub answered one of our agents.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Answer {
    /// How many of the share's photos fit — more than `photos` holds when
    /// the answer was cut at its limit.
    pub total: usize,
    /// The photos that fit, as much of each as the share carries.
    pub photos: Vec<RemotePhoto>,
}

/// A photo in a remote share, as much of it as the share carries.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RemotePhoto {
    /// The content hash — the only name a photo has between hubs.
    pub photo: String,
    /// When it was taken.
    pub taken_at: Option<i64>,
    /// Its type.
    pub mime: String,
    /// Pixel width.
    pub width: Option<u32>,
    /// Pixel height.
    pub height: Option<u32>,
    /// The place, when the share carries facts.
    #[serde(default)]
    pub place: Option<String>,
    /// The county/state, when the share carries facts.
    #[serde(default)]
    pub area: Option<String>,
    /// A description, when the share carries rich memory.
    #[serde(default)]
    pub caption: Option<String>,
    /// How good a photograph it is, `0.0..=1.0`, when the share carries
    /// facts and the owner's library has judged it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
    /// In a space, whether we added it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mine: bool,
    /// In a space, which other member added it; neither this nor `mine`
    /// means it is the owner's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Set when the owner's library made the picture rather than took it
    /// in: `"edited"`, or `"generated"` when a trained model made any of
    /// it. Carried at every level of sharing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<String>,
    /// Asked out of the space while its owner was away, and not yet
    /// decided. Ours to say, never the owner's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leaving: bool,
}

/// The answering side.
struct Service<S> {
    store: Arc<S>,
    places: Places,
    name: String,
    key: SecretKey,
    /// The relay certificates this hub was told to trust (see
    /// `tessera_relay::tls`).
    pins: tessera_relay::tls::Pins,
    /// Pairing codes given out and not yet used up (see `code`).
    codes: std::sync::Mutex<Vec<Offered>>,
}

/// A pairing code given out: the invite it hands over, until when, and the
/// tries it has left.
struct Offered {
    code: crate::code::Code,
    invite: String,
    secret: String,
    until: Instant,
    tries: u8,
    /// Dropped with the code — used, out of tries, or out of time — which
    /// takes its record out of the DHT (see [`Hub::offer_code`]).
    _forget: tokio::sync::oneshot::Sender<()>,
}

impl<S> std::fmt::Debug for Service<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl<S: ShareLibrary + Send + Sync + 'static> Service<S> {
    /// Answer one stream: one request in, one reply out, audited either way.
    async fn serve(
        self: Arc<Self>,
        endpoint: String,
        mut send: iroh::endpoint::SendStream,
        mut recv: iroh::endpoint::RecvStream,
    ) -> Result<(), ShareError> {
        let (header, body) = read_frame(&mut recv, MAX_BODY).await?;
        let service = self.clone();
        let reply = tokio::task::spawn_blocking(move || service.decide(&endpoint, header, body))
            .await
            .map_err(|e| ShareError::Invalid(e.to_string()))??;
        write_frame(&mut send, &reply.header, &reply.body).await
    }

    /// Everything that touches the store, in one blocking call.
    fn decide(
        &self,
        endpoint: &str,
        header: Value,
        body: Vec<u8>,
    ) -> Result<policy::Reply, ShareError> {
        let store = self.store.as_ref();
        let request: Request = match serde_json::from_value(header) {
            Ok(r) => r,
            Err(e) => {
                store.record_peer_audit(
                    None,
                    endpoint,
                    "malformed",
                    None,
                    false,
                    &e.to_string(),
                )?;
                return Ok(refusal("that request is not understood"));
            }
        };
        let known = store.peer_by_endpoint(endpoint)?;
        // A pairing code's exchange: anyone may try, a few times a code.
        if let Request::Code { place, msg } = &request {
            let reply = self.answer_code(place, msg);
            store.record_peer_audit(
                known.map(|p| p.id),
                endpoint,
                request.name(),
                None,
                reply.allowed,
                &reply.detail,
            )?;
            return Ok(reply);
        }
        let (peer, reply) = match (&request, known) {
            (
                Request::Pair {
                    secret, name, addr, ..
                },
                None,
            ) => policy::pair(store, endpoint, secret, name, addr.as_deref(), &self.name)?,
            (_, None) => (None, refusal(NOT_PAIRED)),
            (_, Some(peer)) => {
                let reply = policy::answer(store, &self.places, &peer, &request, body)?;
                (Some(peer), reply)
            }
        };
        // An invite used is a code used up.
        if let (Some(_), Request::Pair { secret, .. }) = (&peer, &request) {
            self.lock_codes().retain(|o| &o.secret != secret);
        }
        // A hub that paired — by a valid invite, or as a peer already —
        // vouches for its own relay, and only that (see `tls::Pin`).
        if let (
            Some(_),
            Request::Pair {
                addr: Some(addr),
                relay_tls: Some(pin),
                ..
            },
        ) = (&peer, &request)
        {
            if let Ok(addr) = serde_json::from_str::<EndpointAddr>(addr) {
                if addr.id.to_string() == endpoint {
                    pin.vouch_for(&addr, &self.pins);
                }
            }
        }
        store.record_peer_audit(
            peer.map(|p| p.id),
            endpoint,
            request.name(),
            request.share().map(tessera_core::ShareId),
            reply.allowed,
            &reply.detail,
        )?;
        Ok(reply)
    }
}

impl<S> Service<S> {
    fn lock_codes(&self) -> std::sync::MutexGuard<'_, Vec<Offered>> {
        self.codes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One try at a pairing code: SPAKE2 with its words, and the invite
    /// sealed under the key that gives. A wrong guess gets a key that opens
    /// nothing, and costs the code a try; the last try spends it.
    fn answer_code(&self, place: &str, msg: &str) -> policy::Reply {
        let mut codes = self.lock_codes();
        codes.retain(|o| o.until > Instant::now() && o.tries > 0);
        let Some(offered) = codes.iter_mut().find(|o| o.code.place() == place) else {
            return refusal("no pairing code here starts with those words");
        };
        offered.tries -= 1;
        let reply = Self::try_code(offered, msg);
        codes.retain(|o| o.tries > 0);
        reply
    }

    fn try_code(offered: &Offered, msg: &str) -> policy::Reply {
        let theirs = match data_encoding::HEXLOWER.decode(msg.as_bytes()) {
            Ok(m) => m,
            Err(_) => return refusal("that is not a pairing message"),
        };
        let (state, mine) = offered.code.start();
        let sealed = match state
            .finish(&theirs)
            .map_err(|e| ShareError::Invalid(format!("{e:?}")))
            .and_then(|key| crate::code::seal_invite(&key, &offered.invite))
        {
            Ok(s) => s,
            Err(_) => return refusal("that is not a pairing message"),
        };
        let left = offered.tries;
        policy::Reply {
            header: json!({
                "ok": true,
                "msg": data_encoding::HEXLOWER.encode(&mine),
                "sealed": data_encoding::HEXLOWER.encode(&sealed),
            }),
            body: Vec::new(),
            detail: format!("a try at a pairing code; {left} left"),
            allowed: true,
        }
    }
}

/// One request and its reply on `connection`, which is then closed. A
/// refusal comes back as [`ShareError::Refused`] with the owner's words.
async fn exchange(
    connection: &Connection,
    request: &Request,
    body: &[u8],
) -> Result<(Value, Vec<u8>), ShareError> {
    let (mut send, mut recv) = connection.open_bi().await.map_err(ShareError::transport)?;
    let header = serde_json::to_value(request).map_err(|e| ShareError::Invalid(e.to_string()))?;
    write_frame(&mut send, &header, body).await?;
    let (reply, bytes) = read_frame(&mut recv, MAX_BODY).await?;
    connection.close(0u32.into(), b"done");
    if reply["ok"].as_bool() != Some(true) {
        let message = reply["error"].as_str().unwrap_or("refused").to_string();
        return Err(ShareError::Refused(message));
    }
    Ok((reply, bytes))
}

fn refusal(message: &str) -> policy::Reply {
    policy::Reply {
        header: json!({ "ok": false, "error": message }),
        body: Vec::new(),
        detail: message.to_string(),
        allowed: false,
    }
}

/// The transport's view of a service: every connection, every stream.
struct Handler<S>(Arc<Service<S>>);

impl<S> std::fmt::Debug for Handler<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<S: ShareLibrary + Send + Sync + 'static> ProtocolHandler for Handler<S> {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let endpoint = connection.remote_id().to_string();
        // A peer may ask several things over one connection; each is its own
        // stream, answered in turn until it hangs up.
        while let Ok((send, recv)) = connection.accept_bi().await {
            // A failed stream is that request's problem, not the connection's.
            let _ = self.0.clone().serve(endpoint.clone(), send, recv).await;
        }
        Ok(())
    }
}

/// A running hub.
pub struct Hub<S> {
    router: Router,
    service: Arc<Service<S>>,
    /// One handle per relay this hub talks to: its own, and its peers'.
    mailboxes: std::sync::Mutex<HashMap<String, Arc<Mailbox>>>,
    /// Hubs that recently did not answer, and when.
    unreachable: std::sync::Mutex<HashMap<EndpointId, Instant>>,
    /// Which network it joined.
    network: Network,
    /// The live relay it carries its connections through, once its own
    /// relay offered one (see [`Hub::carry_through_relay`]).
    carried: tokio::sync::Mutex<Vec<tessera_relay::LiveRelay>>,
    /// The DHT, joined when the first pairing code is given or used.
    rendezvous: tokio::sync::OnceCell<crate::code::Rendezvous>,
    /// Nodes to join it through instead of the public ones.
    dht_bootstrap: std::sync::Mutex<Option<Vec<String>>>,
}

impl<S> std::fmt::Debug for Hub<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub")
            .field("name", &self.service.name)
            .finish_non_exhaustive()
    }
}

impl<S: ShareLibrary + Send + Sync + 'static> Hub<S> {
    /// Join the network as `key`, answering peers from `store`.
    pub async fn start(
        store: Arc<S>,
        key: SecretKey,
        config: HubConfig,
    ) -> Result<Self, ShareError> {
        Self::start_with(store, key, config, Vec::new()).await
    }

    /// [`Hub::start`], with the same endpoint — the same key, the same
    /// addresses — also answering other protocols: the owner's phones
    /// (`tessera-sync`) are not peers, and speak their own ALPN.
    pub async fn start_with(
        store: Arc<S>,
        key: SecretKey,
        config: HubConfig,
        protocols: Vec<(&'static [u8], Box<dyn DynProtocolHandler>)>,
    ) -> Result<Self, ShareError> {
        let network = config.network;
        let pins = tessera_relay::tls::Pins::default();
        let endpoint = tessera_relay::bind_on(key.clone(), network, &pins, config.port).await?;
        let service = Arc::new(Service {
            store,
            places: config.places,
            name: config.name,
            key,
            pins,
            codes: std::sync::Mutex::new(Vec::new()),
        });
        let mut router = Router::builder(endpoint).accept(ALPN, Handler(service.clone()));
        for (alpn, handler) in protocols {
            router = router.accept(alpn, handler);
        }
        let router = router.spawn();
        Ok(Hub {
            router,
            service,
            mailboxes: std::sync::Mutex::new(HashMap::new()),
            unreachable: std::sync::Mutex::new(HashMap::new()),
            network,
            carried: tokio::sync::Mutex::new(Vec::new()),
            rendezvous: tokio::sync::OnceCell::new(),
            dht_bootstrap: std::sync::Mutex::new(None),
        })
    }

    /// The IPv4 port this hub answers on: to be asked for again next time
    /// ([`HubConfig::port`]).
    pub fn port(&self) -> Option<u16> {
        tessera_relay::ipv4_port(self.router.endpoint())
    }

    /// Find each other in a DHT reached through `bootstrap` instead of the
    /// public one — a test network, or a private one. Before the first
    /// pairing code.
    pub fn use_dht(&self, bootstrap: Vec<String>) {
        *self.dht_bootstrap.lock().unwrap_or_else(|e| e.into_inner()) = Some(bootstrap);
    }

    async fn rendezvous(&self) -> Result<&crate::code::Rendezvous, ShareError> {
        self.rendezvous
            .get_or_try_init(|| async {
                let bootstrap = self
                    .dht_bootstrap
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if bootstrap.is_none() && self.network == Network::Loopback {
                    return Err(ShareError::Invalid(
                        "pairing codes need the internet: where to find this hub is left in the DHT"
                            .into(),
                    ));
                }
                crate::code::Rendezvous::join(bootstrap.as_deref())
            })
            .await
    }

    /// Four words that hand over `invite` — one of this hub's own — to
    /// whoever says them back, in place of the invite itself (see `code`).
    /// Good for as long as the invite, and [`code::TRIES`] tries; once it is
    /// used, out of tries or out of time, its record in the DHT is written
    /// over with nothing.
    ///
    /// [`code::TRIES`]: crate::code::TRIES
    pub async fn offer_code(&self, invite: &str, ttl: Duration) -> Result<String, ShareError> {
        let decoded = Invite::decode(invite)?;
        if decoded.addr.id != self.router.endpoint().id() {
            return Err(ShareError::Invalid("that invite is not this hub's".into()));
        }
        let rendezvous = self.rendezvous().await?;
        let code = crate::code::Code::generate()?;
        let (addr, relay_tls) = self.reach();
        let seq = rendezvous.leave(&code, &addr, relay_tls.as_ref()).await?;
        let (forget, spent) = tokio::sync::oneshot::channel::<()>();
        {
            let (rendezvous, code) = (rendezvous.clone(), code.clone());
            tokio::spawn(async move {
                tokio::select! {
                    _ = tokio::time::sleep(ttl) => {}
                    _ = spent => {}
                }
                // As best it can: a record not taken back is dropped by the
                // DHT's nodes in about two hours anyway.
                let _ = rendezvous.forget(&code, seq).await;
            });
        }
        let mut codes = self.service.lock_codes();
        codes.retain(|o| o.until > Instant::now() && o.tries > 0);
        codes.push(Offered {
            code: code.clone(),
            invite: invite.to_string(),
            secret: hex(&decoded.secret),
            until: Instant::now() + ttl,
            tries: crate::code::TRIES,
            _forget: forget,
        });
        Ok(code.to_string())
    }

    /// Pair by the four words another hub gave: find it, agree on a key
    /// with the words, and redeem the invite it seals under that key.
    pub async fn accept_code(&self, text: &str) -> Result<Peer, ShareError> {
        let code = crate::code::Code::parse(text).ok_or_else(|| {
            ShareError::Invalid("a pairing code is four words from the list".into())
        })?;
        let found = self.rendezvous().await?.find(&code).await?.ok_or_else(|| {
            ShareError::Refused(
                "no hub is waiting with that code — check the first two words, or ask for a new one"
                    .into(),
            )
        })?;
        let addr = found.addr.clone();
        if addr.id == self.router.endpoint().id() {
            return Err(ShareError::Invalid("that code is this hub's own".into()));
        }
        let (state, mine) = code.start();
        let reply = self
            .ask_by_code(
                &found,
                &Request::Code {
                    place: code.place(),
                    msg: data_encoding::HEXLOWER.encode(&mine),
                },
            )
            .await?;
        let field = |name: &str| {
            reply[name]
                .as_str()
                .and_then(|h| data_encoding::HEXLOWER.decode(h.as_bytes()).ok())
                .ok_or_else(|| ShareError::Invalid(format!("the other hub sent no {name}")))
        };
        let (theirs, sealed) = (field("msg")?, field("sealed")?);
        let key = state
            .finish(&theirs)
            .map_err(|e| ShareError::Invalid(format!("{e:?}")))?;
        let invite = crate::code::open_invite(&key, &sealed).map_err(|_| {
            ShareError::Refused(
                "those are not the words that hub gave — check the last two, or ask for a new code"
                    .into(),
            )
        })?;
        // The invite must be the hub that answered's own.
        if Invite::decode(&invite)?.addr.id != addr.id {
            return Err(ShareError::Invalid(
                "the other hub sent someone else's invite".into(),
            ));
        }
        self.accept_invite(&invite).await
    }

    /// Carry this hub's live connections through its own relay, when that
    /// relay does so: asked of the relay, checked to be reachable from here,
    /// and made this hub's home relay. A peer that cannot reach the hub
    /// directly then reaches it there — it learns where from the hub's
    /// address, in an invite or the DHT — with nothing set on either side.
    /// `None` when there is no relay, or it carries no live connections.
    pub async fn carry_through_relay(&self) -> Result<Option<iroh::RelayUrl>, ShareError> {
        if self.network == Network::Loopback {
            // Direct on this machine, and no relays spoken at all.
            return Ok(None);
        }
        // Through every relay that carries live connections and can be
        // reached from here; iroh keeps one as home and moves to another
        // when it goes down.
        let mut offered = Vec::new();
        let mut unreachable = None;
        for mailbox in self.own_relays().await? {
            let Ok(Some(live)) = mailbox.live().await else {
                continue;
            };
            if reachable(&live.url).await {
                offered.push(live);
            } else {
                unreachable.get_or_insert(live.url);
            }
        }
        if offered.is_empty() {
            return match unreachable {
                Some(url) => Err(ShareError::Transport(format!(
                    "the relay carries live connections at {url}, which this computer cannot reach"
                ))),
                None => Ok(None),
            };
        }
        let mut carried = self.carried.lock().await;
        let endpoint = self.router.endpoint();
        for old in carried.iter().filter(|c| !offered.contains(c)) {
            endpoint.remove_relay(&old.url).await;
        }
        // Each also answers "where do you see me?" when it can: what lets
        // this hub and a peer behind another router meet directly.
        for live in offered.iter().filter(|o| !carried.contains(o)) {
            endpoint.insert_relay(live.url.clone(), live.config()).await;
        }
        *carried = offered.clone();
        Ok(offered.into_iter().next().map(|l| l.url))
    }

    /// An invite, after telling this hub's relays one is open — so a relay
    /// kept for named owners carries the newcomer while they pair through
    /// it — and once this hub is reachable through a relay, if one carries
    /// live connections, so the invite says where. What the app makes.
    pub async fn invite_carried(&self, ttl: Duration) -> Result<String, ShareError> {
        self.open_for(ttl).await;
        self.invite(ttl)
    }

    /// Get ready for a newcomer in the next `ttl`: tell this hub's relays one
    /// is coming — so a relay kept for named owners carries them while they
    /// pair through it — and wait, briefly, to be reachable through a relay
    /// if one carries live connections, so an invite made now says where.
    pub async fn open_for(&self, ttl: Duration) {
        if self.network != Network::Loopback {
            let minutes = ttl.as_secs().div_ceil(60).max(1);
            for mailbox in self.own_relays().await.unwrap_or_default() {
                let _ = mailbox.expect(minutes).await;
            }
            if !self.carried.lock().await.is_empty() {
                self.wait_for_home_relay(Duration::from_secs(5)).await;
            }
        }
    }

    /// Where this hub can be reached right now, and the certificate of the
    /// relay it is reachable through, when it is — what any invite of its
    /// carries.
    pub fn reach(&self) -> (EndpointAddr, Option<tessera_relay::tls::Pin>) {
        let pin = self
            .home_relay()
            .and_then(|url| self.service.pins.pin_of(&url));
        (self.addr(), pin)
    }

    /// The relay this hub is reachable through right now, if any.
    pub fn home_relay(&self) -> Option<iroh::RelayUrl> {
        self.router.endpoint().addr().relay_urls().next().cloned()
    }

    /// Wait, up to `limit`, for this hub to be reachable through a relay —
    /// so an invite made now says where.
    pub async fn wait_for_home_relay(&self, limit: Duration) -> Option<iroh::RelayUrl> {
        let until = Instant::now() + limit;
        loop {
            if let Some(url) = self.home_relay() {
                return Some(url);
            }
            if Instant::now() >= until {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// This hub's public key, hex: its identity to every peer.
    pub fn id(&self) -> String {
        self.router.endpoint().id().to_string()
    }

    /// Where this hub can be reached right now.
    pub fn addr(&self) -> EndpointAddr {
        self.router.endpoint().addr()
    }

    /// What this hub calls itself.
    pub fn name(&self) -> &str {
        &self.service.name
    }

    /// Make a one-time invite, good for `ttl`.
    pub fn invite(&self, ttl: Duration) -> Result<String, ShareError> {
        let (addr, relay_tls) = self.reach();
        let mut invite = Invite::new(addr, &self.service.name)?;
        invite.relay_tls = relay_tls;
        let expires = Timestamp(Timestamp::now().0 + ttl.as_millis() as i64);
        self.service
            .store
            .create_invite(&secret_hash(&invite.secret), expires)?;
        Ok(invite.encode())
    }

    /// Redeem someone else's invite, pinning them as a peer here and us as
    /// one there.
    pub async fn accept_invite(&self, text: &str) -> Result<Peer, ShareError> {
        let invite = Invite::decode(text)?;
        if invite.addr.id == self.router.endpoint().id() {
            return Err(ShareError::Invalid("that invite is this hub's own".into()));
        }
        // The invite vouches for the relay its hub is reachable through.
        if let Some(pin) = &invite.relay_tls {
            pin.vouch_for(&invite.addr, &self.service.pins);
        }
        let my_addr = serde_json::to_string(&self.addr()).ok();
        let my_relay = self
            .home_relay()
            .and_then(|url| self.service.pins.pin_of(&url));
        // A fresh invite is fresh news of where that hub is: dial it even if
        // its old address just failed.
        self.lock_unreachable().remove(&invite.addr.id);
        let asked = self
            .ask(
                invite.addr.clone(),
                &Request::Pair {
                    secret: hex(&invite.secret),
                    name: self.service.name.clone(),
                    addr: my_addr,
                    relay_tls: my_relay,
                },
                &[],
            )
            .await;
        let hint = serde_json::to_string(&invite.addr).ok();
        let endpoint = invite.addr.id.to_string();
        let header = match asked {
            Ok((header, _)) => header,
            // Already paired with us: the invite still says where it is
            // now — the one thing a restarted hub on a network with no
            // address lookup cannot otherwise tell its peers.
            Err(ShareError::Refused(m)) if m == ALREADY_PAIRED => {
                let store = self.service.store.clone();
                return blocking(move || {
                    let known = store
                        .peer_by_endpoint(&endpoint)?
                        .ok_or_else(|| ShareError::Refused(ALREADY_PAIRED.into()))?;
                    store.pin_peer(&endpoint, &known.name, hint.as_deref())?;
                    store
                        .get_peer(known.id)?
                        .ok_or_else(|| ShareError::Invalid("the peer vanished".into()))
                })
                .await;
            }
            Err(e) => return Err(e),
        };
        let name = header["name"].as_str().unwrap_or(&invite.name).to_string();
        let relay = header["relay"].as_str().map(str::to_string);
        let store = self.service.store.clone();
        blocking(move || {
            let id = store.pin_peer(&endpoint, &name, hint.as_deref())?;
            store.set_peer_relay(id, relay.as_deref())?;
            store
                .get_peer(id)?
                .ok_or_else(|| ShareError::Invalid("the peer vanished".into()))
        })
        .await
    }

    /// What `peer` shares with us.
    ///
    /// Also notes the relay it says it uses while offline, so there is
    /// somewhere to collect from when it is.
    pub async fn remote_shares(&self, peer: &Peer) -> Result<Vec<RemoteShare>, ShareError> {
        let (header, _) = self.ask(dial(peer)?, &Request::Shares, &[]).await?;
        let relay = header["relay"].as_str().map(str::to_string);
        if relay != peer.relay_hint {
            let (store, id) = (self.service.store.clone(), peer.id);
            blocking(move || Ok(store.set_peer_relay(id, relay.as_deref())?)).await?;
        }
        serde_json::from_value(header["shares"].clone())
            .map_err(|e| ShareError::Invalid(e.to_string()))
    }

    /// What one of `peer`'s shares holds.
    pub async fn remote_list(
        &self,
        peer: &Peer,
        share: i64,
    ) -> Result<Vec<RemotePhoto>, ShareError> {
        let (header, _) = self.ask(dial(peer)?, &Request::List { share }, &[]).await?;
        serde_json::from_value(header["photos"].clone())
            .map_err(|e| ShareError::Invalid(e.to_string()))
    }

    /// Ask one of `peer`'s shares a question on behalf of one of our
    /// agents. Answered — and recorded — by `peer`, by its owner's rules;
    /// refused unless that owner let agents into the share.
    pub async fn remote_search(
        &self,
        peer: &Peer,
        share: i64,
        question: Question,
    ) -> Result<Answer, ShareError> {
        let (header, _) = self
            .ask(dial(peer)?, &Request::Ask { share, question }, &[])
            .await?;
        serde_json::from_value(header).map_err(|e| ShareError::Invalid(e.to_string()))
    }

    /// Ask one of `peer`'s shares, for one of our agents, what it holds in
    /// sum: its count, span and photos a month, and its places and busiest
    /// days when it carries facts. Answered — and recorded — by `peer`;
    /// refused unless its owner let agents into the share.
    pub async fn remote_summary(&self, peer: &Peer, share: i64) -> Result<Value, ShareError> {
        let (mut header, _) = self
            .ask(dial(peer)?, &Request::Summary { share }, &[])
            .await?;
        if let Some(h) = header.as_object_mut() {
            h.remove("ok");
        }
        Ok(header)
    }

    /// Let one of our agents look at a photo in one of `peer`'s shares: its
    /// preview and type, as `peer`'s owner allows — refused unless they let
    /// agents into that share and it carries pictures — and recorded there.
    pub async fn remote_look(
        &self,
        peer: &Peer,
        share: i64,
        photo: &str,
    ) -> Result<(String, Vec<u8>), ShareError> {
        let request = Request::Look {
            share,
            photo: photo.to_string(),
        };
        let (header, body) = self.ask(dial(peer)?, &request, &[]).await?;
        let mime = header["mime"].as_str().unwrap_or("image/jpeg").to_string();
        Ok((mime, body))
    }

    /// One photo from one of `peer`'s shares.
    pub async fn fetch(
        &self,
        peer: &Peer,
        share: i64,
        photo: &str,
        size: Size,
    ) -> Result<Vec<u8>, ShareError> {
        let request = Request::Fetch {
            share,
            photo: photo.to_string(),
            size,
        };
        Ok(self.ask(dial(peer)?, &request, &[]).await?.1)
    }

    /// Send a photo into one of `peer`'s shares. Returns its content hash.
    pub async fn contribute(
        &self,
        peer: &Peer,
        share: i64,
        filename: &str,
        bytes: &[u8],
    ) -> Result<String, ShareError> {
        let request = Request::Contribute {
            share,
            filename: filename.to_string(),
        };
        let (header, _) = self.ask(dial(peer)?, &request, bytes).await?;
        Ok(header["photo"].as_str().unwrap_or_default().to_string())
    }

    /// Take a photo out of a space of `peer`'s that we may take photos out
    /// of. It leaves the space; `peer` keeps it.
    pub async fn remove(&self, peer: &Peer, share: i64, photo: &str) -> Result<(), ShareError> {
        let request = Request::Remove {
            share,
            photo: photo.to_string(),
        };
        self.ask(dial(peer)?, &request, &[]).await.map(|_| ())
    }

    /// A pairing code's exchange, from an endpoint of its own under a key
    /// of its own, there and gone. Whoever heard the first two words can
    /// write the record that says where the other hub is, so the relay
    /// certificate it names is trusted for this exchange alone — never by
    /// the hub itself, which trusts a relay only on its hub's own word (the
    /// invite the words open).
    async fn ask_by_code(
        &self,
        found: &crate::code::Whereabouts,
        request: &Request,
    ) -> Result<Value, ShareError> {
        let pins = tessera_relay::tls::Pins::default();
        if let Some(pin) = &found.relay_tls {
            pin.vouch_for(&found.addr, &pins);
        }
        let endpoint =
            tessera_relay::bind_dialler(SecretKey::generate(), self.network, &pins).await?;
        let asked = async {
            let connection =
                tokio::time::timeout(DIAL_TIMEOUT, endpoint.connect(found.addr.clone(), ALPN))
                    .await
                    .map_err(|_| ShareError::Transport("the other hub did not answer".into()))?
                    .map_err(ShareError::transport)?;
            exchange(&connection, request, &[]).await
        }
        .await;
        endpoint.close().await;
        asked.map(|(reply, _)| reply)
    }

    /// One request, one reply. A refusal comes back as [`ShareError::Refused`]
    /// with the owner's words.
    async fn ask(
        &self,
        addr: EndpointAddr,
        request: &Request,
        body: &[u8],
    ) -> Result<(Value, Vec<u8>), ShareError> {
        let id = addr.id;
        // A hub that just failed to answer is not dialled again at once: the
        // caller falls back to its relay straight away instead of paying the
        // dial timeout once per photo in a grid.
        if let Some(when) = self.unreachable_since(&id) {
            return Err(ShareError::Transport(format!(
                "the other hub did not answer {} s ago",
                when.elapsed().as_secs()
            )));
        }
        let dialled =
            tokio::time::timeout(DIAL_TIMEOUT, self.router.endpoint().connect(addr, ALPN))
                .await
                .map_err(|_| ShareError::Transport("the other hub did not answer".into()))
                .and_then(|r| r.map_err(ShareError::transport));
        let connection = match dialled {
            Ok(c) => {
                self.lock_unreachable().remove(&id);
                c
            }
            Err(e) => {
                self.lock_unreachable().insert(id, Instant::now());
                return Err(e);
            }
        };
        exchange(&connection, request, body).await
    }

    fn lock_unreachable(&self) -> std::sync::MutexGuard<'_, HashMap<EndpointId, Instant>> {
        self.unreachable.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// When a hub last failed to answer, if that was within [`RETRY_AFTER`].
    fn unreachable_since(&self, id: &EndpointId) -> Option<Instant> {
        let mut map = self.lock_unreachable();
        match map.get(id) {
            Some(when) if when.elapsed() < RETRY_AFTER => Some(*when),
            Some(_) => {
                map.remove(id);
                None
            }
            None => None,
        }
    }

    /// A handle on the relay at `addr`, kept for reuse.
    pub fn mailbox(&self, addr: &str) -> Result<Arc<Mailbox>, ShareError> {
        let mut boxes = self.mailboxes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = boxes.get(addr) {
            return Ok(m.clone());
        }
        let mailbox = Arc::new(
            Mailbox::new(
                self.router.endpoint().clone(),
                tessera_relay::parse_addr(addr)?,
            )
            .with_pins(self.service.pins.clone()),
        );
        boxes.insert(addr.to_string(), mailbox.clone());
        Ok(mailbox)
    }

    /// The relay this hub leaves things on, if the owner set one. The
    /// fingerprint its address carries, the owner gave this hub themselves:
    /// that relay's certificate is trusted wherever it is met.
    pub async fn own_relay(&self) -> Result<Option<Arc<Mailbox>>, ShareError> {
        Ok(self.own_relays().await?.into_iter().next())
    }

    /// Every relay this hub leaves things on, in the owner's order: shares
    /// are kept on each, so any one of them can serve them while the hub is
    /// away, and the others stand in when one is down.
    pub async fn own_relays(&self) -> Result<Vec<Arc<Mailbox>>, ShareError> {
        let store = self.service.store.clone();
        let addr = blocking(move || Ok(store.relay_addr()?)).await?;
        let mut out = Vec::new();
        for one in addr
            .as_deref()
            .map(tessera_relay::relay_list)
            .unwrap_or_default()
        {
            if let Some(print) = tessera_relay::relay_fingerprint(&one) {
                self.service.pins.trust_anywhere(&print);
            }
            out.push(self.mailbox(&one)?);
        }
        Ok(out)
    }

    /// A peer's relays, in the order it gave them.
    fn peer_relays(&self, peer: &Peer) -> Result<Vec<Arc<Mailbox>>, ShareError> {
        peer.relay_hint
            .as_deref()
            .map(tessera_relay::relay_list)
            .unwrap_or_default()
            .iter()
            .map(|a| self.mailbox(a))
            .collect()
    }

    /// Leave everything currently shared on this hub's relay, take down what
    /// is not, and import what contributors left. `None` when no relay is
    /// set. See [`relay::publish`].
    pub async fn publish(&self) -> Result<Option<PublishReport>, ShareError> {
        let relays = self.own_relays().await?;
        let Some(first) = relays.first() else {
            return Ok(None);
        };
        // What was recorded before a hub could use more than one relay was
        // its first relay's.
        let (store, id) = (self.service.store.clone(), first.relay_id());
        blocking(move || Ok(store.adopt_relay_records(&id)?)).await?;
        let (mut kept, mut contributions, mut unreachable, mut first_error) =
            (None, 0, Vec::new(), None);
        for mailbox in &relays {
            match relay::publish(
                self.service.store.clone(),
                self.service.places.clone(),
                self.service.key.clone(),
                mailbox,
            )
            .await
            {
                Ok(report) => {
                    contributions += report.contributions;
                    kept.get_or_insert(report);
                }
                Err(e) => {
                    unreachable.push(format!("relay {}…: {e}", &mailbox.relay_id()[..12]));
                    first_error.get_or_insert(e);
                }
            }
        }
        match (kept, first_error) {
            (Some(mut report), _) => {
                report.contributions = contributions;
                report.unreachable = unreachable;
                Ok(Some(report))
            }
            (None, Some(e)) => Err(e),
            (None, None) => Ok(None),
        }
    }

    /// What `peer` shares with us, kept from its relay.
    pub fn mirror(&self) -> Mirror {
        Mirror::new(self.service.places.mirror.clone())
    }

    /// Collect what `peer` left for us on its relay. `None` when it has not
    /// said it uses one.
    pub async fn sync(&self, peer: &Peer) -> Result<Option<SyncReport>, ShareError> {
        let relays = self.peer_relays(peer)?;
        if relays.is_empty() {
            return Ok(None);
        }
        // Each of the peer's relays holds all it shares; the first that
        // answers is enough.
        let mut last = None;
        for mailbox in relays {
            // Asked of the peer's relay by its key: where it carries live
            // connections, and the certificate it does so with (see `tls`).
            let _ = mailbox.live().await;
            match relay::sync(&self.service.key, &mailbox, &self.mirror(), peer).await {
                Ok(report) => return Ok(Some(report)),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| ShareError::Transport("no relay answered".into())))
    }

    /// One photo from a share kept from `peer`'s relay — from here if it was
    /// collected, from the relay if not.
    pub async fn mirrored_fetch(
        &self,
        peer: &Peer,
        share: i64,
        photo: &str,
        size: Size,
    ) -> Result<Vec<u8>, ShareError> {
        let relays = self.peer_relays(peer)?;
        if relays.is_empty() {
            return relay::mirrored_photo(None, &self.mirror(), peer, share, photo, size).await;
        }
        let mut last = None;
        for mailbox in relays {
            match relay::mirrored_photo(Some(&mailbox), &self.mirror(), peer, share, photo, size)
                .await
            {
                Ok(bytes) => return Ok(bytes),
                // Not there, or not this share's to give: no other relay
                // would say otherwise.
                Err(e @ (ShareError::Refused(_) | ShareError::Invalid(_))) => return Err(e),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| ShareError::Transport("no relay answered".into())))
    }

    /// Leave a photo in `peer`'s inbox on its relay, for it to import when
    /// it is next online. Returns its content hash.
    pub async fn queue_contribution(
        &self,
        peer: &Peer,
        share: i64,
        filename: &str,
        bytes: &[u8],
    ) -> Result<String, ShareError> {
        let mut last = None;
        for mailbox in self.peer_relays(peer)? {
            match relay::queue_contribution(
                &self.service.key,
                &mailbox,
                peer,
                share,
                filename,
                bytes,
            )
            .await
            {
                Ok(hash) => return Ok(hash),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| {
            ShareError::Transport(format!("{} is offline and has no relay", peer.name))
        }))
    }

    /// Ask `peer` — offline — to take a photo out of a space when it is
    /// next online, by leaving the request in its inbox. Whether it may is
    /// decided then, by the rules as they are then.
    pub async fn queue_removal(
        &self,
        peer: &Peer,
        share: i64,
        photo: &str,
    ) -> Result<(), ShareError> {
        let mut queued = Err(ShareError::Transport(format!(
            "{} is offline and has no relay",
            peer.name
        )));
        for mailbox in self.peer_relays(peer)? {
            queued = relay::queue_removal(&self.service.key, &mailbox, peer, share, photo).await;
            if queued.is_ok() {
                break;
            }
        }
        queued?;
        let (store, id, photo) = (self.service.store.clone(), peer.id, photo.to_string());
        blocking(move || Ok(store.add_pending_removal(id, share, &photo)?)).await
    }

    /// Settle what we asked out of one of `peer`'s spaces while it was away,
    /// against `photos` — what the share holds as we were just told it.
    ///
    /// A photo no longer there is out: done. One still there is asked out
    /// again, now, when `live` — the owner answers as it would have from its
    /// inbox, and whichever arrives second finds it already gone. From a
    /// relay copy it stays, marked `leaving`. Returns the refusals not yet
    /// read, which stay until [`Hub::forget_removal`].
    pub async fn settle_removals(
        &self,
        peer: &Peer,
        share: i64,
        photos: &mut Vec<RemotePhoto>,
        live: bool,
    ) -> Result<Vec<PendingRemoval>, ShareError> {
        let (store, id) = (self.service.store.clone(), peer.id);
        let pending = blocking(move || Ok(store.pending_removals(id, share)?)).await?;
        let mut refused = Vec::new();
        for p in pending {
            if p.refused.is_some() {
                refused.push(p);
                continue;
            }
            let held = photos.iter().any(|h| h.photo == p.photo);
            let outcome = match (held, live) {
                (false, _) => Some(None),
                (true, true) => match self.remove(peer, share, &p.photo).await {
                    Ok(()) => Some(None),
                    Err(ShareError::Refused(why)) => Some(Some(why)),
                    Err(_) => None,
                },
                (true, false) => None,
            };
            let store = self.service.store.clone();
            match outcome {
                Some(None) => {
                    photos.retain(|h| h.photo != p.photo);
                    let photo = p.photo.clone();
                    blocking(move || Ok(store.clear_pending_removal(id, share, &photo)?)).await?;
                }
                Some(Some(why)) => {
                    let (photo, reason) = (p.photo.clone(), why.clone());
                    blocking(move || Ok(store.refuse_pending_removal(id, share, &photo, &reason)?))
                        .await?;
                    refused.push(PendingRemoval {
                        refused: Some(why),
                        ..p
                    });
                }
                None => {
                    for h in photos.iter_mut().filter(|h| h.photo == p.photo) {
                        h.leaving = true;
                    }
                }
            }
        }
        Ok(refused)
    }

    /// Forget a pending removal — a refusal, once it has been read.
    pub async fn forget_removal(
        &self,
        peer: &Peer,
        share: i64,
        photo: &str,
    ) -> Result<bool, ShareError> {
        let (store, id, photo) = (self.service.store.clone(), peer.id, photo.to_string());
        blocking(move || Ok(store.clear_pending_removal(id, share, &photo)?)).await
    }

    /// Leave the network, letting open connections close cleanly. Peers
    /// then find this hub offline, and fall back to its relay.
    pub async fn shutdown(&self) {
        let _ = self.router.shutdown().await;
    }
}

/// Where to reach a pinned peer: the address it last gave, or — on the
/// internet — just its key, for address lookup to resolve.
fn dial(peer: &Peer) -> Result<EndpointAddr, ShareError> {
    if let Some(addr) = peer
        .addr_hint
        .as_deref()
        .and_then(|h| serde_json::from_str::<EndpointAddr>(h).ok())
    {
        return Ok(addr);
    }
    let id: EndpointId = peer
        .endpoint
        .parse()
        .map_err(|_| ShareError::Invalid(format!("peer {} has no key", peer.name)))?;
    Ok(EndpointAddr::new(id))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ShareError> + Send + 'static,
) -> Result<T, ShareError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ShareError::Invalid(e.to_string()))?
}

/// Whether a live relay's port answers from here — a TCP connection is
/// enough to know a hub could keep one open to it.
async fn reachable(url: &iroh::RelayUrl) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = url.port_or_known_default().unwrap_or(80);
    tokio::time::timeout(
        Duration::from_secs(4),
        tokio::net::TcpStream::connect((host.as_str(), port)),
    )
    .await
    .is_ok_and(|r| r.is_ok())
}
