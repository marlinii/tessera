//! Who may use the API: the owner, signed in (spec §8, "reachability is
//! not authority").
//!
//! The daemon listens on this machine only, but this machine may have other
//! users, and they can reach `127.0.0.1` as well as the owner can. Two
//! locks, then, on everything under `/api` and `/mcp`:
//!
//! - **The same user account.** On Linux every connection is traced, at
//!   accept, to the account that opened it (`/proc/net/tcp`); one from any
//!   other account is refused before a byte of the library is read — the
//!   same line the operating system draws around the owner's files.
//! - **A login.** A random token, kept in `api.token` beside the database
//!   and readable only by the owner, signs a request in: as `Authorization:
//!   Bearer …` from an agent harness or a script, or as a cookie the browser
//!   was given at sign-in. Signing in takes a **one-time code** — the
//!   launcher (`tessera open`) reads it from `login.code` and opens the
//!   browser at `/login#<code>`; used once, it is replaced — so the token
//!   itself never appears on a command line, where other accounts can read
//!   it. The cookie is `HttpOnly` (no script reads it) and `SameSite=Strict`
//!   (no other site's page sends it).
//!
//! The app itself — its HTML, script and styles — is served without either
//! lock: it is the same for every library and holds nothing of this one.
//! `/api/health` says only that the daemon is up; `/api/login` and
//! `/api/logout` sign in and out.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::serve::IncomingStream;
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use zeroize::Zeroizing;

use crate::state::AppState;

/// The login: the token, the current one-time code, and where the code is
/// left for the launcher.
#[derive(Clone)]
pub struct Login(Arc<Inner>);

struct Inner {
    token: Zeroizing<String>,
    code: Mutex<Zeroizing<String>>,
    code_file: Option<PathBuf>,
    cookie: String,
    same_user: bool,
    /// Each agent's sign-in: its token's hash, to the agent it names.
    agents: std::sync::RwLock<HashMap<String, String>>,
}

/// Who a request is signed in as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// The owner: the app in their browser, or the token from `api.token`.
    Owner,
    /// An agent, by its own token: it is this agent, whatever it calls
    /// itself, and it reaches `/mcp` only.
    Agent(String),
}

/// Put on every signed-in request, for the handlers that need to know.
#[derive(Clone, Debug)]
pub struct SignedInAs(pub Who);

/// The hash an agent's token is known by: BLAKE3, hex.
pub fn token_hash(token: &str) -> String {
    tessera_index::hash::content_hash_bytes(token.as_bytes()).to_hex()
}

/// 32 random bytes as hex.
pub(crate) fn random_hex(bytes: usize) -> std::io::Result<Zeroizing<String>> {
    let mut raw = Zeroizing::new(vec![0u8; bytes]);
    getrandom::fill(&mut raw).map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut out = Zeroizing::new(String::with_capacity(bytes * 2));
    for b in raw.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

/// Equal, in time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl Login {
    /// The login of the library in `dir`, for a daemon on `port`: the token
    /// is read from `api.token` — made, owner-only, on first start — and a
    /// fresh one-time code written to `login.code`.
    pub fn open(dir: &Path, port: u16) -> std::io::Result<Login> {
        let path = dir.join("api.token");
        let token = match std::fs::read_to_string(&path) {
            Ok(t) => {
                let t = Zeroizing::new(t.trim().to_string());
                if t.len() != 64 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(std::io::Error::other(format!(
                        "{} is not a Tessera login token; delete it to make a new one",
                        path.display()
                    )));
                }
                // Readable by others, it would be no lock at all.
                crate::keychain::write_private(&path, format!("{}\n", t.as_str()).as_bytes())
                    .map_err(std::io::Error::other)?;
                t
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let t = random_hex(32)?;
                crate::keychain::write_private(&path, format!("{}\n", t.as_str()).as_bytes())
                    .map_err(std::io::Error::other)?;
                t
            }
            Err(e) => return Err(e),
        };
        let login = Login(Arc::new(Inner {
            token,
            code: Mutex::new(Zeroizing::new(String::new())),
            code_file: Some(dir.join("login.code")),
            cookie: format!("tessera_{port}"),
            same_user: same_user_checkable(),
            agents: Default::default(),
        }));
        login.next_code()?;
        Ok(login)
    }

    /// A login with this token and no files, as tests make one. Connections
    /// are not traced to accounts.
    pub fn with_token(token: &str) -> Login {
        Login(Arc::new(Inner {
            token: Zeroizing::new(token.to_string()),
            code: Mutex::new(Zeroizing::new("0".repeat(32))),
            code_file: None,
            cookie: "tessera_test".into(),
            same_user: false,
            agents: Default::default(),
        }))
    }

    /// The same, tracing connections to accounts where this computer can.
    pub fn tracing_accounts(self) -> Login {
        let inner = Inner {
            token: self.0.token.clone(),
            code: Mutex::new(Zeroizing::new(self.code())),
            code_file: self.0.code_file.clone(),
            cookie: self.0.cookie.clone(),
            same_user: same_user_checkable(),
            agents: std::sync::RwLock::new(
                self.0
                    .agents
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
        };
        Login(Arc::new(inner))
    }

    /// The current one-time code.
    pub fn code(&self) -> String {
        self.0
            .code
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .to_string()
    }

    /// Whether connections are refused unless they come from this account.
    pub fn same_user(&self) -> bool {
        self.0.same_user
    }

    /// Replace the one-time code, and leave the new one for the launcher.
    fn next_code(&self) -> std::io::Result<()> {
        let code = random_hex(16)?;
        if let Some(file) = &self.0.code_file {
            crate::keychain::write_private(file, format!("{}\n", code.as_str()).as_bytes())
                .map_err(std::io::Error::other)?;
        }
        *self.0.code.lock().unwrap_or_else(|e| e.into_inner()) = code;
        Ok(())
    }

    /// Spend `code`: true, once, for the current one.
    fn redeem(&self, code: &str) -> bool {
        let ok = {
            let current = self.0.code.lock().unwrap_or_else(|e| e.into_inner());
            same(code, current.as_str())
        };
        if ok {
            let _ = self.next_code();
        }
        ok
    }

    /// Know these agents' sign-ins: `(agent, token hash)`, as the store
    /// keeps them.
    pub fn know_agents(&self, tokens: impl IntoIterator<Item = (String, String)>) {
        let mut agents = self.0.agents.write().unwrap_or_else(|e| e.into_inner());
        agents.clear();
        for (agent, hash) in tokens {
            agents.insert(hash, agent);
        }
    }

    /// A new sign-in for `agent`, replacing any it had: the token, to hand
    /// to its harness once, and its hash, for the store to keep.
    pub fn issue_agent(&self, agent: &str) -> std::io::Result<(Zeroizing<String>, String)> {
        let token = random_hex(32)?;
        let hash = token_hash(&token);
        let mut agents = self.0.agents.write().unwrap_or_else(|e| e.into_inner());
        agents.retain(|_, a| a != agent);
        agents.insert(hash.clone(), agent.to_string());
        Ok((token, hash))
    }

    /// Take `agent`'s sign-in away.
    pub fn revoke_agent(&self, agent: &str) {
        self.0
            .agents
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, a| a != agent);
    }

    /// Who a request is signed in as, by header or cookie — if anyone.
    pub fn who(&self, headers: &HeaderMap) -> Option<Who> {
        let token = self.0.token.as_str();
        let bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim);
        if let Some(b) = bearer {
            if same(b, token) {
                return Some(Who::Owner);
            }
            let agents = self.0.agents.read().unwrap_or_else(|e| e.into_inner());
            if let Some(agent) = agents.get(&token_hash(b)) {
                return Some(Who::Agent(agent.clone()));
            }
        }
        let cookie = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|c| c.trim().split_once('='))
            .any(|(name, value)| name == self.0.cookie && same(value, token));
        cookie.then_some(Who::Owner)
    }

    /// Whether a request carries the owner's token, by header or cookie.
    #[cfg(test)]
    fn signed_in(&self, headers: &HeaderMap) -> bool {
        self.who(headers) == Some(Who::Owner)
    }

    fn cookie(&self, value: &str, max_age: u64) -> String {
        format!(
            "{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}",
            self.0.cookie
        )
    }
}

/// Who opened a connection: the user account, where it can be told.
#[derive(Clone, Copy, Debug)]
pub struct Peer {
    /// The account's id; `None` when it could not be found.
    pub uid: Option<u32>,
}

impl Connected<IncomingStream<'_>> for Peer {
    fn connect_info(target: IncomingStream<'_>) -> Self {
        let remote = target.remote_addr();
        Peer {
            uid: target
                .local_addr()
                .ok()
                .and_then(|local| uid_of(remote, local)),
        }
    }
}

/// This process's account.
#[cfg(target_os = "linux")]
fn own_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").ok().map(|m| m.uid())
}

/// Whether connections can be traced to accounts here.
fn same_user_checkable() -> bool {
    #[cfg(target_os = "linux")]
    {
        own_uid().is_some() && std::fs::metadata("/proc/net/tcp").is_ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The account that owns the client end of a loopback connection: the
/// socket whose local address is the client's and whose remote address is
/// ours, in the kernel's table of TCP sockets.
#[cfg(target_os = "linux")]
fn uid_of(client: std::net::SocketAddr, server: std::net::SocketAddr) -> Option<u32> {
    let table = if client.is_ipv4() {
        "/proc/net/tcp"
    } else {
        "/proc/net/tcp6"
    };
    let text = std::fs::read_to_string(table).ok()?;
    uid_in(&text, client, server)
}

#[cfg(not(target_os = "linux"))]
fn uid_of(_client: std::net::SocketAddr, _server: std::net::SocketAddr) -> Option<u32> {
    None
}

/// The uid column of the row for the socket `local` → `remote`, in the
/// format of `/proc/net/tcp{,6}`: addresses as the kernel's native-endian
/// 32-bit words in hex, ports in hex.
fn uid_in(table: &str, local: std::net::SocketAddr, remote: std::net::SocketAddr) -> Option<u32> {
    let (want_local, want_remote) = (encode(local), encode(remote));
    table.lines().skip(1).find_map(|line| {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() > 7
            && cols[1].eq_ignore_ascii_case(&want_local)
            && cols[2].eq_ignore_ascii_case(&want_remote)
        {
            cols[7].parse().ok()
        } else {
            None
        }
    })
}

fn encode(addr: std::net::SocketAddr) -> String {
    let words = |octets: &[u8]| -> String {
        octets
            .chunks(4)
            .map(|c| format!("{:08X}", u32::from_ne_bytes([c[0], c[1], c[2], c[3]])))
            .collect()
    };
    let ip = match addr.ip() {
        std::net::IpAddr::V4(v4) => words(&v4.octets()),
        std::net::IpAddr::V6(v6) => words(&v6.octets()),
    };
    format!("{ip}:{:04X}", addr.port())
}

/// Whether a path is one the lock covers: the library's, not the app's.
fn guarded(path: &str) -> bool {
    let api = path == "/api" || path.starts_with("/api/");
    let mcp = path == "/mcp" || path.starts_with("/mcp/");
    (api || mcp) && !matches!(path, "/api/health" | "/api/login" | "/api/logout")
}

fn refuse(status: StatusCode, message: &str) -> Response {
    (
        status,
        Json(json!({ "error": message, "signed_out": status == StatusCode::UNAUTHORIZED })),
    )
        .into_response()
}

/// The lock on the API (see the module docs).
pub async fn guard(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let Some(login) = st.login.as_ref() else {
        return next.run(req).await;
    };
    if let Some(refused) = admit(login, &mut req) {
        return refused;
    }
    next.run(req).await
}

/// Let `req` through `login`'s lock — `None` — or say why not.
pub(crate) fn admit(login: &Login, req: &mut Request) -> Option<Response> {
    if login.same_user() {
        let peer = req.extensions().get::<ConnectInfo<Peer>>().map(|c| c.0);
        #[cfg(target_os = "linux")]
        let mine = peer
            .and_then(|p| p.uid)
            .is_some_and(|uid| Some(uid) == own_uid());
        #[cfg(not(target_os = "linux"))]
        let mine = peer.is_some();
        if !mine {
            return Some(refuse(
                StatusCode::FORBIDDEN,
                "this library belongs to another account on this computer",
            ));
        }
    }
    let path = req.uri().path();
    if guarded(path) {
        let mcp = path == "/mcp" || path.starts_with("/mcp/");
        match login.who(req.headers()) {
            None => {
                return Some(refuse(
                    StatusCode::UNAUTHORIZED,
                    "sign in: open Tessera from its menu, or run `tessera open`",
                ))
            }
            // The rest of the API is the owner's own screen, with no
            // grants of its own: an agent's way in is MCP, where every
            // grant holds.
            Some(Who::Agent(_)) if !mcp => {
                return Some(refuse(
                    StatusCode::FORBIDDEN,
                    "an agent's sign-in opens /mcp only",
                ));
            }
            Some(who) => {
                req.extensions_mut().insert(SignedInAs(who));
            }
        }
    }
    None
}

#[derive(Deserialize)]
pub(crate) struct SignIn {
    /// A one-time code, as the launcher's link carries it.
    #[serde(default)]
    code: Option<String>,
    /// Or the token itself, pasted by the owner from `api.token`.
    #[serde(default)]
    token: Option<String>,
}

/// Sign the browser in: a one-time code, or the token, for a cookie.
pub(crate) async fn sign_in(State(st): State<AppState>, Json(req): Json<SignIn>) -> Response {
    match st.login.as_ref() {
        Some(login) => sign_in_with(login, req),
        None => Json(json!({ "signed_in": true })).into_response(),
    }
}

/// Sign the browser in to `login`.
pub(crate) fn sign_in_with(login: &Login, req: SignIn) -> Response {
    let ok = match (&req.code, &req.token) {
        (Some(code), _) => login.redeem(code.trim()),
        (None, Some(token)) => same(token.trim(), &login.0.token),
        (None, None) => false,
    };
    if !ok {
        return refuse(
            StatusCode::UNAUTHORIZED,
            "that sign-in link was used already, or is not this library's — run `tessera open` again",
        );
    }
    (
        [(
            header::SET_COOKIE,
            login.cookie(&login.0.token, 365 * 24 * 3600),
        )],
        Json(json!({ "signed_in": true })),
    )
        .into_response()
}

/// Sign the browser out.
pub(crate) async fn sign_out(State(st): State<AppState>) -> Response {
    match st.login.as_ref() {
        Some(login) => (
            [(header::SET_COOKIE, login.cookie("", 0))],
            Json(json!({ "signed_in": false })),
        )
            .into_response(),
        None => Json(json!({ "signed_in": false })).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_is_traced_to_its_account() {
        // Two rows of /proc/net/tcp: the daemon's listening socket, and a
        // client's connection to it from port 0xA1B2, owned by uid 1001.
        let client: std::net::SocketAddr = "127.0.0.1:41394".parse().unwrap();
        let server: std::net::SocketAddr = "127.0.0.1:4321".parse().unwrap();
        let table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
             0: {s}:10E1 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1\n\
             1: {c} {sv} 01 00000000:00000000 00:00000000 00000000  1001        0 2 1\n\
             2: {sv} {c} 01 00000000:00000000 00:00000000 00000000  1000        0 3 1\n",
            s = &encode(server)[..8],
            c = encode(client),
            sv = encode(server),
        );
        assert_eq!(
            uid_in(&table, client, server),
            Some(1001),
            "the client's end"
        );
        let stranger: std::net::SocketAddr = "127.0.0.1:5555".parse().unwrap();
        assert_eq!(uid_in(&table, stranger, server), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_loopback_connection_is_ours() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap();
        let stream = std::net::TcpStream::connect(server).unwrap();
        let client = stream.local_addr().unwrap();
        let _accepted = listener.accept().unwrap();
        assert_eq!(uid_of(client, server), own_uid());
    }

    #[test]
    fn codes_are_spent_once_and_tokens_compared_whole() {
        let login = Login::with_token(&"ab".repeat(32));
        let code = login.code();
        assert!(login.redeem(&code));
        assert!(!login.redeem(&code), "spent");
        assert!(login.redeem(&login.code()), "the next one");
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {}", "ab".repeat(32)).parse().unwrap(),
        );
        assert!(login.signed_in(&headers));
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {}", "ab".repeat(31)).parse().unwrap(),
        );
        assert!(!login.signed_in(&headers));
        let mut cookies = HeaderMap::new();
        cookies.insert(
            header::COOKIE,
            format!("other=1; tessera_test={}", "ab".repeat(32))
                .parse()
                .unwrap(),
        );
        assert!(login.signed_in(&cookies));
        assert!(guarded("/api/people") && guarded("/mcp") && !guarded("/api/login"));
        assert!(!guarded("/") && !guarded("/static/index.js") && !guarded("/api/health"));
        assert!(guarded("/api/") && !guarded("/apixyz"));
    }
}
