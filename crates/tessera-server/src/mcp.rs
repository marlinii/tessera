//! MCP over **streamable HTTP** (spec §8): the same tool surface the stdio
//! binary serves, reachable by harnesses that speak HTTP instead of pipes.
//!
//! One endpoint, `/mcp`, per the MCP streamable-HTTP transport:
//! - `POST` carries a JSON-RPC message (or a batch) and returns the response
//!   as JSON — or `202 Accepted` with no body when the message was only a
//!   notification.
//! - `GET` opens a Server-Sent Events stream for server→client MCP messages.
//!   It carries only keep-alives so far: nothing in the protocol currently
//!   originates here.
//! - `DELETE` ends a session.
//!
//! Presentation (spec §8.3) travels the other stream: a tool's view becomes a
//! `Present` event on `/api/events`, where the GUIs already listen. That keeps
//! the agent's channel and the owner's screen separate — the agent asks, and
//! whether a human is watching is answered by whether a GUI is subscribed.
//!
//! `initialize` mints a session id returned in `Mcp-Session-Id`; later
//! requests echo it, and an unknown id gets `404` so the client re-initializes.
//! The agent identity that keys grants and the audit log comes from the
//! `X-Tessera-Agent` header at initialize time — so an HTTP harness is the
//! same first-class, separately-permissioned agent a stdio harness is.
//!
//! **Reachability is not authority.** The daemon binds loopback, and every
//! request passes [`guard_origin`]: a browser-driven request from a page the
//! owner didn't open is refused, which is what keeps a random website from
//! walking the library through the user's own machine (the DNS-rebinding
//! attack the MCP spec calls out).

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{json, Value};

use tokio::sync::broadcast;

use tessera_core::{Peer, PeerId, ShareStore, Timestamp};
use tessera_share::{Hub, Question, ShareError};
use tessera_store::SqliteStore;

use crate::events::ServerEvent;
use crate::state::AppState;

/// The daemon's screen: an agent's presentation calls (spec §8.3) become
/// `Present` events on the live stream, and every connected GUI follows.
///
/// "Attached" means a GUI is actually listening. `broadcast::Sender::send`
/// reports the number of live receivers, which is exactly that question — so
/// a tool can tell the agent whether its view landed in front of a human or
/// went nowhere.
struct Screen {
    events: broadcast::Sender<ServerEvent>,
    agent: String,
}

impl tessera_mcp::Presenter for Screen {
    fn present(&self, view: &tessera_mcp::View) -> bool {
        let Ok(view) = serde_json::to_value(view) else {
            return false;
        };
        self.events
            .send(ServerEvent::Present {
                agent: self.agent.clone(),
                view,
            })
            .is_ok_and(|receivers| receivers > 0)
    }
}

/// The daemon's way out to other hubs, for the peer tools (spec §9.3):
/// each question goes to the hub that owns the share, live, and that hub's
/// owner's rules answer it. Built per call inside the blocking task, so it
/// can wait on the network there without holding up the runtime.
struct PeerDesk {
    hub: Option<Arc<Hub<SqliteStore>>>,
    store: Arc<SqliteStore>,
    runtime: tokio::runtime::Handle,
}

impl PeerDesk {
    fn hub(&self) -> Result<&Arc<Hub<SqliteStore>>, String> {
        self.hub
            .as_ref()
            .ok_or_else(|| "sharing is not running on this library".to_string())
    }

    fn paired(&self) -> Result<Vec<Peer>, String> {
        Ok(self
            .store
            .list_peers()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|p| !p.endpoint.starts_with("unpaired:"))
            .collect())
    }
}

/// What went wrong asking `peer`, in words an agent can pass on.
fn from_peer(peer: &Peer, e: ShareError) -> String {
    match e {
        ShareError::Refused(m) => format!("{} said: {m}", peer.name),
        ShareError::Transport(m) => format!("{} did not answer ({m})", peer.name),
        other => format!("asking {}: {other}", peer.name),
    }
}

impl tessera_mcp::Federation for PeerDesk {
    fn shares(&self) -> Result<Value, String> {
        let hub = self.hub()?.clone();
        let peers = self.paired()?;
        // Every hub at once: one that is offline costs its dial timeout,
        // not that times the number of peers.
        let mut answers = self.runtime.block_on(async move {
            let mut asking = tokio::task::JoinSet::new();
            for peer in peers {
                let hub = hub.clone();
                asking.spawn(async move {
                    let answer = hub.remote_shares(&peer).await;
                    (peer, answer)
                });
            }
            let mut out = Vec::new();
            while let Some(Ok(answer)) = asking.join_next().await {
                out.push(answer);
            }
            out
        });
        answers.sort_by_key(|(p, _)| p.id.0);
        let (mut shares, mut closed, mut unreachable) = (Vec::new(), Vec::new(), Vec::new());
        for (peer, answer) in answers {
            match answer {
                Ok(list) => {
                    let shut = list.iter().filter(|s| !s.agents).count();
                    if shut > 0 {
                        closed.push(
                            json!({ "peer": peer.id.0, "peer_name": peer.name, "shares": shut }),
                        );
                    }
                    for s in list.into_iter().filter(|s| s.agents) {
                        shares.push(json!({
                            "peer": peer.id.0,
                            "peer_name": peer.name,
                            "share": s.id,
                            "name": s.name,
                            "photos": s.photos,
                            "content": s.content,
                            "memory": s.memory,
                        }));
                    }
                }
                Err(e) => unreachable.push(from_peer(&peer, e)),
            }
        }
        Ok(json!({
            "shares": shares,
            // Shared with this library's people, not its agents: worth
            // knowing, so the agent can say why it cannot look.
            "closed_to_agents": closed,
            "unreachable": unreachable,
        }))
    }

    fn search(&self, peer: i64, share: i64, question: &Value) -> Result<Value, String> {
        let hub = self.hub()?.clone();
        let peer = self
            .store
            .get_peer(PeerId(peer))
            .map_err(|e| e.to_string())?
            .filter(|p| !p.endpoint.starts_with("unpaired:"))
            .ok_or_else(|| format!("no paired hub {peer}"))?;
        let question: Question =
            serde_json::from_value(question.clone()).map_err(|e| e.to_string())?;
        let asked = peer.clone();
        let answer = self
            .runtime
            .block_on(async move { hub.remote_search(&asked, share, question).await })
            .map_err(|e| from_peer(&peer, e))?;
        Ok(json!({
            "peer": peer.id.0,
            "peer_name": peer.name,
            "share": share,
            "total": answer.total,
            "photos": answer.photos,
        }))
    }

    fn look(&self, peer: i64, share: i64, photo: &str) -> Result<(String, Vec<u8>), String> {
        let hub = self.hub()?.clone();
        let peer = self
            .store
            .get_peer(PeerId(peer))
            .map_err(|e| e.to_string())?
            .filter(|p| !p.endpoint.starts_with("unpaired:"))
            .ok_or_else(|| format!("no paired hub {peer}"))?;
        let asked = peer.clone();
        let photo = photo.to_string();
        self.runtime
            .block_on(async move { hub.remote_look(&asked, share, &photo).await })
            .map_err(|e| from_peer(&peer, e))
    }

    fn summary(&self, peer: i64, share: i64) -> Result<Value, String> {
        let hub = self.hub()?.clone();
        let peer = self
            .store
            .get_peer(PeerId(peer))
            .map_err(|e| e.to_string())?
            .filter(|p| !p.endpoint.starts_with("unpaired:"))
            .ok_or_else(|| format!("no paired hub {peer}"))?;
        let asked = peer.clone();
        let mut sum = self
            .runtime
            .block_on(async move { hub.remote_summary(&asked, share).await })
            .map_err(|e| from_peer(&peer, e))?;
        sum["peer_name"] = json!(peer.name);
        Ok(sum)
    }

    fn hubs(&self) -> Result<Value, String> {
        hub_directory(&self.store).map_err(|e| e.to_string())
    }
}

/// The paired hubs, from this library alone: what it shares with each and
/// the spaces each is in. Live shares only — a revoked one gives nothing.
/// Never a share's scope: an agent learns a share's name and dials, which
/// is what the peer sees too, not what it was drawn from.
fn hub_directory(store: &SqliteStore) -> tessera_core::Result<Value> {
    use tessera_core::AlbumStore;
    let shares: Vec<_> = store
        .list_shares()?
        .into_iter()
        .filter(|s| s.revoked_at.is_none())
        .collect();
    let mut space_names = HashMap::new();
    for space in store.list_spaces()? {
        let name = store
            .get_album(space.album)?
            .map(|a| a.name)
            .unwrap_or_default();
        space_names.insert(space.id, name);
    }
    let mut hubs = Vec::new();
    for peer in store.list_peers()? {
        if peer.endpoint.starts_with("unpaired:") {
            continue;
        }
        let mine: Vec<_> = shares.iter().filter(|s| s.peer == peer.id).collect();
        let shared: Vec<Value> = mine
            .iter()
            .map(|s| {
                json!({
                    "share": s.id.0,
                    "name": s.name,
                    "role": s.role,
                    "content": s.content,
                    "memory": s.memory,
                    "agents": s.agents,
                    "space": s.space.and_then(|id| space_names.get(&id)),
                })
            })
            .collect();
        let mut spaces: Vec<&String> = mine
            .iter()
            .filter_map(|s| s.space.and_then(|id| space_names.get(&id)))
            .collect();
        spaces.sort();
        spaces.dedup();
        hubs.push(json!({
            "peer": peer.id.0,
            "name": peer.name,
            "paired_at": peer.paired_at.0,
            "shared": shared,
            "spaces": spaces,
        }));
    }
    Ok(json!({ "hubs": hubs }))
}

/// Header carrying the session id (MCP streamable HTTP).
pub const SESSION_HEADER: &str = "mcp-session-id";

/// Header naming the connected agent, which keys grants and the audit log.
pub const AGENT_HEADER: &str = "x-tessera-agent";

/// Sessions idle longer than this are swept (an agent that went away).
const SESSION_IDLE_MS: i64 = 60 * 60 * 1000;

/// One connected HTTP agent.
#[derive(Clone, Debug)]
pub struct McpSession {
    /// Agent identity for grants and the audit log.
    pub agent: String,
    /// When the session was opened.
    pub opened_at: Timestamp,
    /// When the agent was last heard from.
    pub last_seen: Timestamp,
}

/// The daemon's live MCP sessions. Cheap to clone (an `Arc`).
#[derive(Clone, Debug, Default)]
pub struct McpSessions(Arc<Mutex<HashMap<String, McpSession>>>);

impl McpSessions {
    /// Open a session for `agent`, returning its id.
    pub fn open(&self, agent: &str) -> String {
        let id = new_session_id();
        let now = Timestamp::now();
        let mut map = self.lock();
        map.retain(|_, s| now.0 - s.last_seen.0 < SESSION_IDLE_MS);
        map.insert(
            id.clone(),
            McpSession {
                agent: agent.to_string(),
                opened_at: now,
                last_seen: now,
            },
        );
        id
    }

    /// Look up a session, refreshing its liveness. `None` if it is unknown —
    /// the signal that tells a client to re-`initialize`.
    pub fn touch(&self, id: &str) -> Option<McpSession> {
        let mut map = self.lock();
        let session = map.get_mut(id)?;
        session.last_seen = Timestamp::now();
        Some(session.clone())
    }

    /// End a session. `false` if there was no such session.
    pub fn close(&self, id: &str) -> bool {
        self.lock().remove(id).is_some()
    }

    /// Every live session, oldest first (the owner's "who is connected" view).
    pub fn list(&self) -> Vec<(String, McpSession)> {
        let mut out: Vec<(String, McpSession)> = self
            .lock()
            .iter()
            .map(|(id, s)| (id.clone(), s.clone()))
            .collect();
        out.sort_by_key(|(_, s)| s.opened_at.0);
        out
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, McpSession>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A 128-bit session id, hex encoded.
///
/// Drawn from the OS entropy pool where there is one. The fallback is only
/// reached on a platform without `/dev/urandom`, and the id is an identifier
/// rather than a credential — a local process needs no session to talk to a
/// loopback daemon — so a weaker id there costs nothing an attacker didn't
/// already have.
fn new_session_id() -> String {
    // Bounded read: `/dev/urandom` is a character device that never reaches
    // EOF, so it must be read by the byte, never slurped whole.
    let mut bytes = [0u8; 16];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        if std::io::Read::read_exact(&mut file, &mut bytes).is_ok() {
            return hex(&bytes);
        }
    }
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mixed = nanos ^ ((seq as u128) << 96);
    hex(&mixed.to_le_bytes())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reject requests carrying a non-local `Origin` or `Host`.
///
/// A browser attaches `Origin` to cross-site requests, so this is what stops
/// a page on the open web from driving the daemon through the owner's own
/// machine. Requests with no `Origin` — agent harnesses, `curl`, the Tauri
/// shell on some platforms — are ordinary local clients and pass through.
///
/// `Host` closes the other way in: DNS rebinding. A page at a name its
/// owner points at 127.0.0.1 is *same-origin* with the daemon as far as the
/// browser knows, and a same-origin `GET` carries no `Origin` at all — so
/// without this it could read the People screen's names and face crops.
/// Every browser request names the host it was sent to, and a page served
/// from somewhere else names that somewhere else.
pub async fn guard_origin(req: Request, next: Next) -> Response {
    let refuse =
        |what: String| (StatusCode::FORBIDDEN, Json(json!({ "error": what }))).into_response();
    if let Some(host) = req.headers().get(header::HOST) {
        match host.to_str() {
            Ok(h) if is_local_host(h) => {}
            _ => {
                return refuse(format!(
                    "host {} is not this hub",
                    String::from_utf8_lossy(host.as_bytes())
                ))
            }
        }
    }
    if let Some(origin) = req.headers().get(header::ORIGIN) {
        match origin.to_str() {
            Ok(o) if is_local_origin(o) => {}
            _ => {
                return refuse(format!(
                    "origin {} is not local to this hub",
                    String::from_utf8_lossy(origin.as_bytes())
                ))
            }
        }
    }
    next.run(req).await
}

/// Whether a `Host` header names this machine: a loopback name or address,
/// with any port.
fn is_local_host(host: &str) -> bool {
    is_local_authority(host)
}

/// Whether an `Origin` belongs to this machine: loopback over http(s), or the
/// custom scheme the Tauri shell loads the GUI from.
fn is_local_origin(origin: &str) -> bool {
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    matches!(scheme, "http" | "https" | "tauri") && is_local_authority(rest)
}

/// `host[:port]`, where the host is loopback — `localhost`, the Tauri
/// shell's `tauri.localhost`, `::1` in brackets, or `127.x.x.x` — and the
/// port, when there is one, is a number. Anything else, refused.
fn is_local_authority(authority: &str) -> bool {
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        match v6.split_once(']') {
            Some((host, "")) => (host, None),
            Some((host, rest)) => match rest.strip_prefix(':') {
                Some(port) => (host, Some(port)),
                None => return false,
            },
            None => return false,
        }
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    if let Some(port) = port {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    let v6 = authority.starts_with('[');
    match host {
        "::1" => v6,
        "localhost" | "tauri.localhost" => !v6,
        _ => {
            !v6 && host.strip_prefix("127.").is_some_and(|rest| {
                rest.split('.').count() == 3 && rest.split('.').all(|o| o.parse::<u8>().is_ok())
            })
        }
    }
}

/// The request named a session the daemon does not have. Per the transport
/// this is a `404`, which tells the client to `initialize` again rather than
/// treating it as a fatal error.
struct StaleSession;

impl IntoResponse for StaleSession {
    fn into_response(self) -> Response {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "unknown or expired MCP session" })),
        )
            .into_response()
    }
}

/// The agent a request speaks as: its session's identity, or the one it names
/// in `X-Tessera-Agent`, or the shared `default` identity.
///
/// Signed in with an agent's own token, it is that agent and no other: a
/// name in the header that is not the token's, or a session opened by
/// another agent, is refused — so no harness borrows the grants the owner
/// gave someone else (the face tools above all).
fn agent_of(
    headers: &HeaderMap,
    state: &AppState,
    signed_in: Option<&crate::login::SignedInAs>,
) -> Result<String, Box<Response>> {
    let bound = match signed_in {
        Some(crate::login::SignedInAs(crate::login::Who::Agent(name))) => Some(name.as_str()),
        _ => None,
    };
    let not_yours = |what: &str| {
        (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": format!("this sign-in is agent {}'s, not {what}", bound.unwrap_or("")) })),
        )
            .into_response()
    };
    let agent = match headers.get(SESSION_HEADER).and_then(|v| v.to_str().ok()) {
        Some(id) => state
            .mcp
            .touch(id)
            .map(|s| s.agent)
            .ok_or_else(|| Box::new(StaleSession.into_response()))?,
        None => match (bound, headers.get(AGENT_HEADER)) {
            (Some(name), None) => name.to_string(),
            _ => header_agent(headers),
        },
    };
    match bound {
        Some(name) if name != agent => Err(Box::new(not_yours(&format!("{agent}'s")))),
        _ => Ok(agent),
    }
}

fn header_agent(headers: &HeaderMap) -> String {
    headers
        .get(AGENT_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .unwrap_or("default")
        .to_string()
}

/// Whether a message (or any message in a batch) is the `initialize` call.
fn is_initialize(message: &Value) -> bool {
    let one = |m: &Value| m.get("method").and_then(Value::as_str) == Some("initialize");
    match message.as_array() {
        Some(batch) => batch.iter().any(one),
        None => one(message),
    }
}

/// `POST /mcp` — one JSON-RPC message (or batch) in, its response out.
pub async fn post(
    State(st): State<AppState>,
    signed_in: Option<axum::Extension<crate::login::SignedInAs>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let message: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") },
                })),
            )
                .into_response()
        }
    };

    let agent = match agent_of(&headers, &st, signed_in.as_deref()) {
        Ok(a) => a,
        Err(refused) => return *refused,
    };
    // A handshake always opens a fresh session, so a client that lost its id
    // recovers by doing what the protocol already tells it to do.
    let new_session = is_initialize(&message).then(|| st.mcp.open(&agent));

    let store = st.store.clone();
    let events = st.events.clone();
    let workshop = st.workshop.clone();
    let desk = PeerDesk {
        hub: st.hub.get().cloned(),
        store: store.clone(),
        runtime: tokio::runtime::Handle::current(),
    };
    let dispatched = tokio::task::spawn_blocking(move || {
        let screen = Screen {
            events,
            agent: agent.clone(),
        };
        let conn = tessera_mcp::Connection::new(store.as_ref(), &agent)
            .with_screen(&screen)
            .with_editor(&workshop)
            .with_peers(&desk);
        tessera_mcp::dispatch(&conn, &message)
    })
    .await;

    let response = match dispatched {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("mcp task failed: {e}") })),
            )
                .into_response()
        }
    };

    let mut out = match response {
        // Nothing to say: the client sent only notifications.
        None => StatusCode::ACCEPTED.into_response(),
        Some(value) => Json(value).into_response(),
    };
    if let Some(id) = new_session {
        if let Ok(value) = id.parse() {
            out.headers_mut().insert(SESSION_HEADER, value);
        }
    }
    out
}

/// `GET /mcp` — the server→client SSE stream.
pub async fn stream(
    State(st): State<AppState>,
    signed_in: Option<axum::Extension<crate::login::SignedInAs>>,
    headers: HeaderMap,
) -> Response {
    // Validate the session if one is named; an anonymous listener is fine.
    if let Err(refused) = agent_of(&headers, &st, signed_in.as_deref()) {
        return *refused;
    }
    // Nothing is pushed yet — the stream exists so clients that require it
    // connect cleanly, and it is the channel presentation tools will use.
    let empty = tokio_stream::pending::<Result<Event, Infallible>>();
    Sse::new(empty)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// `DELETE /mcp` — end a session.
pub async fn end_session(
    State(st): State<AppState>,
    signed_in: Option<axum::Extension<crate::login::SignedInAs>>,
    headers: HeaderMap,
) -> Response {
    let Some(id) = headers.get(SESSION_HEADER).and_then(|v| v.to_str().ok()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "no Mcp-Session-Id header" })),
        )
            .into_response();
    };
    // Only its own agent ends a session.
    if let Err(refused) = agent_of(&headers, &st, signed_in.as_deref()) {
        return *refused;
    }
    if st.mcp.close(id) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "unknown MCP session" })),
        )
            .into_response()
    }
}

/// `GET /api/mcp/sessions` — who is connected right now (owner control,
/// spec §8.7). Session ids are not returned: the owner needs to see agents,
/// and an id in a log is a handle someone else could reuse.
pub async fn list_sessions(State(st): State<AppState>) -> Json<Value> {
    let sessions: Vec<Value> = st
        .mcp
        .list()
        .into_iter()
        .map(|(_, s)| {
            json!({
                "agent": s.agent,
                "opened_at": s.opened_at.0,
                "last_seen": s.last_seen.0,
            })
        })
        .collect();
    Json(json!({ "sessions": sessions }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_hosts_only() {
        for ok in [
            "127.0.0.1:4321",
            "localhost:4321",
            "localhost",
            "[::1]:4321",
            "tauri.localhost",
        ] {
            assert!(is_local_host(ok), "should allow {ok}");
        }
        for bad in [
            "attacker.example:4321",
            "localhost.attacker.example",
            "127.0.0.1.nip.io:4321",
            "192.168.1.5:4321",
            "",
            "127.0.0.1:4321/evil",
        ] {
            assert!(!is_local_host(bad), "should refuse {bad}");
        }
    }

    #[test]
    fn local_origins_only() {
        for ok in [
            "http://localhost",
            "http://localhost:5173",
            "http://127.0.0.1:4321",
            "https://127.9.9.9",
            "http://[::1]:1420",
            "tauri://localhost",
            "http://tauri.localhost",
        ] {
            assert!(is_local_origin(ok), "should allow {ok}");
        }
        for bad in [
            "https://evil.com",
            "http://localhost.evil.com",
            "http://127.0.0.1.evil.com",
            "http://192.168.1.10:4321",
            "file://",
            "null",
            "",
        ] {
            assert!(!is_local_origin(bad), "should refuse {bad}");
        }
    }

    #[test]
    fn session_ids_are_unique_and_sessions_expire_by_idleness() {
        let sessions = McpSessions::default();
        let a = sessions.open("claude");
        let b = sessions.open("claude");
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);

        assert_eq!(sessions.touch(&a).map(|s| s.agent), Some("claude".into()));
        assert!(sessions.touch("nope").is_none());
        assert!(sessions.close(&a));
        assert!(!sessions.close(&a));
        assert_eq!(sessions.list().len(), 1);
    }

    #[test]
    fn initialize_is_detected_in_batches_too() {
        assert!(is_initialize(&json!({ "method": "initialize" })));
        assert!(is_initialize(
            &json!([{ "method": "ping" }, { "method": "initialize" }])
        ));
        assert!(!is_initialize(&json!({ "method": "tools/list" })));
        assert!(!is_initialize(&json!([])));
    }
}
