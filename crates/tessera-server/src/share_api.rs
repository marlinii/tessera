//! The owner's side of sharing (spec §9.2–§9.3), over HTTP.
//!
//! Two directions, one screen. **Outgoing:** invite a hub, pair with one,
//! share a scope of photos — albums, places, dates, tags, folders, less
//! exclusions — with a peer on three dials, take it back, read what each
//! peer asked for. **Incoming:** see what a peer shares with this library,
//! look through it, and add a photo to it when the share allows.
//!
//! Every answer about *outgoing* shares is local. Every *incoming* one is a
//! live question to the other hub, decided there by its owner's rules; a
//! refusal comes back in their words, as a 403.
//!
//! **When the other hub is offline,** incoming answers come from what it
//! last left on its relay, collected into this library's mirror — marked
//! `offline` with when it was collected, so the screen never passes an old
//! answer off as a live one. A contribution is left in its inbox instead,
//! and marked `queued`.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{
    AlbumId, AlbumStore, ContentLevel, FaceStore, MemoryLevel, NewAlbum, Peer, PeerId, PhotoId,
    RelayStore, Role, Scope, ShareId, ShareStore, SpaceId, VaultStore,
};
use tessera_share::{Hub, ShareError, Size};
use tessera_store::SqliteStore;

use crate::state::AppState;

/// The sharing routes, merged into the main router.
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/share", get(overview))
        .route("/api/share/invites", post(invite))
        .route("/api/share/invites/code", post(invite_code))
        .route("/api/share/qr", post(qr_make))
        .route("/api/share/qr/read", post(qr_read))
        .route("/api/share/relay", put(set_relay))
        .route("/api/share/relay/sync", post(sync_now))
        .route("/api/share/pair", post(pair))
        .route("/api/share/peers/:id", delete(unpair))
        .route(
            "/api/share/peers/:id/person",
            put(anchor_peer).delete(unanchor_peer),
        )
        .route("/api/share/peers/:id/audit", get(audit))
        .route("/api/share/shares", post(create_share))
        .route("/api/share/preview", post(preview))
        .route("/api/share/shares/:id", delete(revoke))
        .route("/api/share/shares/:id/agents", put(set_agents))
        .route("/api/share/shares/:id/location", put(set_location))
        .route("/api/share/shares/:id/role", put(set_role))
        .route("/api/share/shares/:id/scope", put(edit_scope))
        .route("/api/share/spaces", post(create_space))
        .route("/api/share/spaces/:id", delete(close_space))
        .route("/api/share/spaces/:id/agents", put(set_space_agents))
        .route("/api/share/spaces/:id/location", put(set_space_location))
        .route("/api/share/spaces/:id/members", post(add_member))
        .route("/api/share/spaces/:id/photos", get(space_photos))
        .route(
            "/api/share/spaces/:id/photos/:photo",
            axum::routing::delete(space_take_out),
        )
        .route("/api/share/peers/:id/remote", get(remote_shares))
        .route("/api/share/peers/:id/remote/:share", get(remote_list))
        .route(
            "/api/share/peers/:id/remote/:share/offline",
            put(keep_offline),
        )
        .route(
            "/api/share/peers/:id/remote/:share/photos/:photo",
            get(remote_photo),
        )
        .route(
            "/api/share/peers/:id/remote/:share/contribute",
            post(contribute),
        )
        .route(
            "/api/share/peers/:id/remote/:share/remove",
            post(remote_remove),
        )
        .route(
            "/api/share/peers/:id/remote/:share/pending/:photo",
            delete(forget_removal),
        )
}

/// Why a sharing request failed, as a status the interface can act on.
pub(crate) enum ShareApiError {
    /// Sharing is not running in this daemon.
    Offline,
    /// No such peer, share or photo here.
    NotFound(String),
    /// The request itself was wrong.
    Bad(String),
    /// The other hub said no; the words are theirs.
    Refused(String),
    /// The other hub could not be reached.
    Unreachable(String),
    /// Something failed here.
    Internal(String),
}

impl IntoResponse for ShareApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            ShareApiError::Offline => (
                StatusCode::SERVICE_UNAVAILABLE,
                "sharing is not running on this library".to_string(),
            ),
            ShareApiError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            ShareApiError::Bad(m) => (StatusCode::BAD_REQUEST, m),
            ShareApiError::Refused(m) => (StatusCode::FORBIDDEN, m),
            ShareApiError::Unreachable(m) => (StatusCode::BAD_GATEWAY, m),
            ShareApiError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl From<tessera_core::Error> for ShareApiError {
    fn from(e: tessera_core::Error) -> Self {
        match e {
            tessera_core::Error::NotFound { .. } => ShareApiError::NotFound(e.to_string()),
            tessera_core::Error::InvalidData(m) => ShareApiError::Bad(m),
            other => ShareApiError::Internal(other.to_string()),
        }
    }
}

impl From<ShareError> for ShareApiError {
    fn from(e: ShareError) -> Self {
        match e {
            ShareError::Refused(m) => ShareApiError::Refused(m),
            ShareError::Transport(m) => ShareApiError::Unreachable(m),
            ShareError::Invalid(m) => ShareApiError::Bad(m),
            ShareError::Store(e) => e.into(),
            ShareError::Io(e) => ShareApiError::Internal(e.to_string()),
        }
    }
}

pub(crate) type ApiResult<T> = Result<T, ShareApiError>;

pub(crate) fn hub(st: &AppState) -> ApiResult<Arc<Hub<SqliteStore>>> {
    st.hub.get().cloned().ok_or(ShareApiError::Offline)
}

pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> tessera_core::Result<T> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ShareApiError::Internal(e.to_string()))?
        .map_err(Into::into)
}

/// A paired peer, or 404. An unpaired one no longer counts.
pub(crate) async fn peer(st: &AppState, id: i64) -> ApiResult<Peer> {
    let store = st.store.clone();
    blocking(move || store.get_peer(PeerId(id)))
        .await?
        .filter(|p| !p.endpoint.starts_with("unpaired:"))
        .ok_or_else(|| ShareApiError::NotFound(format!("peer {id}")))
}

/// This hub, its peers, and everything it has shared.
/// For a scope that names people, what the owner should be told beside the
/// count: who each person is now (or that they are no longer known), how
/// many photos of them wait for the owner to confirm, and how many photos
/// the people it leaves out hold back — those showing them, and those not
/// yet checked for faces. `now` is what the scope holds. Nothing for a
/// scope that names nobody; never for a peer.
fn people_note(
    store: &tessera_store::SqliteStore,
    scope: &Scope,
    now: usize,
) -> tessera_core::Result<Value> {
    if scope.people().next().is_none() {
        return Ok(Value::Null);
    }
    let mut people = Vec::new();
    for key in scope.people() {
        let person = store.scope_person(key)?;
        people.push(json!({
            "key": key,
            "known": person.is_some(),
            "name": person.and_then(|p| p.name),
        }));
    }
    let count = |s: &Scope| -> tessera_core::Result<usize> {
        Ok(tessera_share::policy::holds_and_sealed(store, s)?.0.len())
    };
    let waiting = if scope
        .include
        .iter()
        .any(|s| s.person.is_some() && !s.unconfirmed)
    {
        count(&scope.with_unconfirmed())?.saturating_sub(now)
    } else {
        0
    };
    let held_back = if scope.exclude.iter().any(|s| s.person.is_some()) {
        count(&scope.without_people_left_out())?.saturating_sub(now)
    } else {
        0
    };
    Ok(json!({ "people": people, "waiting": waiting, "held_back": held_back }))
}

async fn overview(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let (peers, shares, spaces, relay, people) = blocking(move || {
        let mut shares = Vec::new();
        for s in store.list_shares()? {
            // How many it holds now, live ones only: a revoked share holds
            // nothing, whatever its scope would select.
            // And how many more go out while the vaults it names are open,
            // so a share of a sealed vault reads as sealed, not empty.
            let (photos, people) = match s.revoked_at {
                None => {
                    let (now, sealed) =
                        tessera_share::policy::holds_and_sealed(store.as_ref(), &s.scope)?;
                    let people = people_note(store.as_ref(), &s.scope, now.len())?;
                    (Some((now.len(), sealed)), people)
                }
                Some(_) => (None, Value::Null),
            };
            let keep = store.keeps_location(s.id)?;
            shares.push((s, photos, people, keep));
        }
        let mut spaces = Vec::new();
        for space in store.list_spaces()? {
            let album = store.get_album(space.album)?;
            let scope = space.scope();
            let (now, _) = tessera_share::policy::holds_and_sealed(store.as_ref(), &scope)?;
            // Which of its photos members added, and who: the rest are
            // the owner's.
            let mut added_by = serde_json::Map::new();
            for photo in store.album_photos(space.album)? {
                if let Some(peer) = store.contributed_by(photo)? {
                    added_by.insert(photo.0.to_string(), json!(peer.0));
                }
            }
            let people = people_note(store.as_ref(), &scope, now.len())?;
            let keep = store.space_keeps_location(space.id)?;
            spaces.push((
                space,
                album.map(|a| a.name),
                now.len(),
                added_by,
                people,
                keep,
            ));
        }
        // Whose each hub is — face-layer data, kept on this computer and
        // shown only while faces are on (Design Law 7).
        let people = if tessera_core::faces_on(store.as_ref())? {
            Some((store.peer_anchors()?, store.named_people()?))
        } else {
            None
        };
        Ok((
            store.list_peers()?,
            shares,
            spaces,
            store.relay_addr()?,
            people,
        ))
    })
    .await?;
    // A space's members are its live shares; each is also in `shares`.
    let spaces: Vec<Value> = spaces
        .into_iter()
        .map(|(space, name, photos, added_by, people, keep)| {
            let members: Vec<Value> = shares
                .iter()
                .filter(|(s, _, _, _)| s.space == Some(space.id) && s.revoked_at.is_none())
                .map(|(s, _, _, _)| json!({ "share": s.id.0, "peer": s.peer.0, "role": s.role }))
                .collect();
            let mut v = serde_json::to_value(&space).unwrap_or(Value::Null);
            v["name"] = json!(name);
            v["photos"] = json!(photos);
            v["members"] = json!(members);
            v["added_by"] = Value::Object(added_by);
            v["people"] = people;
            v["keep_location"] = json!(keep);
            // Whom it is of stays on this side, like every scope: the key
            // is for the owner's screen to name them by.
            v
        })
        .collect();
    let peers: Vec<Value> = peers
        .into_iter()
        .filter(|p| !p.endpoint.starts_with("unpaired:"))
        .map(|p| {
            let mut v = serde_json::to_value(&p).unwrap_or(Value::Null);
            if let Some((anchors, named)) = &people {
                match anchors.iter().find(|a| a.peer == p.id) {
                    Some(a) => {
                        v["anchored"] = json!(true);
                        v["person"] = json!(a.person);
                    }
                    None => {
                        v["anchored"] = json!(false);
                        v["suggested_person"] = json!(suggested_person(&p.name, named));
                    }
                }
            }
            v
        })
        .collect();
    let shares: Vec<Value> = shares
        .into_iter()
        .map(|(s, photos, people, keep)| {
            let mut v = serde_json::to_value(&s).unwrap_or(Value::Null);
            v["photos"] = json!(photos.map(|p| p.0));
            v["sealed"] = json!(photos.map(|p| p.1));
            v["people"] = people;
            v["keep_location"] = json!(keep);
            v
        })
        .collect();
    let hub = st
        .hub
        .get()
        .map(|h| json!({ "id": h.id(), "name": h.name() }));
    let relay = json!({ "addr": relay, "status": st.relay.status() });
    Ok(Json(
        json!({ "hub": hub, "peers": peers, "shares": shares, "spaces": spaces, "relay": relay }),
    ))
}

/// The named person a hub's name says it is, to ask the owner about: their
/// name exactly, or theirs and then a possession ("Laura's laptop"), and
/// only when one person fits.
fn suggested_person(hub: &str, named: &[tessera_core::NamedPerson]) -> Option<Value> {
    let hub = hub.trim().to_lowercase();
    let fits: Vec<&tessera_core::NamedPerson> = named
        .iter()
        .filter(|n| {
            let name = n.name.trim().to_lowercase();
            !name.is_empty()
                && (hub == name
                    || hub.starts_with(&format!("{name}'s "))
                    || hub.starts_with(&format!("{name}\u{2019}s ")))
        })
        .collect();
    match fits.as_slice() {
        [one] => Some(json!({ "key": one.key, "cluster_id": one.cluster_id, "name": one.name })),
        _ => None,
    }
}

#[derive(Deserialize)]
struct AnchorRequest {
    /// The person's key; `null` for "none of the people in my photos".
    person: Option<String>,
}

/// Faces must be on to say whose a hub is. It never leaves this computer,
/// so it needs no agreement beyond that.
async fn faces_on(st: &AppState) -> ApiResult<()> {
    let store = st.store.clone();
    if blocking(move || tessera_core::faces_on(store.as_ref())).await? {
        Ok(())
    } else {
        Err(ShareApiError::Bad(
            "faces are off: whose a hub is belongs to them".into(),
        ))
    }
}

/// Say whose a paired hub is — someone named in the photos, or no one.
/// Kept here, never sent to that hub or any other, never told to an agent.
async fn anchor_peer(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<AnchorRequest>,
) -> ApiResult<Json<Value>> {
    faces_on(&st).await?;
    let known = peer(&st, id).await?;
    let store = st.store.clone();
    let key = req.person.clone();
    blocking(move || store.anchor_peer(known.id, key.as_deref()))
        .await
        .map_err(|e| match e {
            ShareApiError::NotFound(_) => ShareApiError::NotFound("nobody named that".into()),
            other => other,
        })?;
    Ok(Json(json!({ "peer": id, "person": req.person })))
}

/// Forget whose a hub is, so it can be asked again.
async fn unanchor_peer(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    faces_on(&st).await?;
    let known = peer(&st, id).await?;
    let store = st.store.clone();
    blocking(move || store.unanchor_peer(known.id)).await?;
    Ok(Json(json!({ "peer": id, "person": null })))
}

#[derive(Deserialize)]
struct RelayRequest {
    /// The relay's address or key; empty or absent to stop using one.
    addr: Option<String>,
}

/// Set the relay this library leaves its shares on while it is offline.
async fn set_relay(
    State(st): State<AppState>,
    Json(req): Json<RelayRequest>,
) -> ApiResult<Json<Value>> {
    let addr = req
        .addr
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    // One relay, or several separated by `;` or new lines: shares are kept
    // on each, and the others stand in when one is down. Each must read.
    if let Some(a) = &addr {
        for one in tessera_relay::relay_list(a) {
            tessera_relay::parse_addr(&one).map_err(|e| ShareApiError::Bad(e.to_string()))?;
        }
    }
    let store = st.store.clone();
    let saved = addr.clone();
    blocking(move || store.set_relay_addr(saved.as_deref())).await?;
    st.relay.nudge();
    Ok(Json(json!({ "addr": addr })))
}

/// Publish and collect now, and say what happened.
async fn sync_now(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    hub(&st)?;
    Ok(Json(crate::relay_sync::turn(&st).await))
}

#[derive(Deserialize)]
struct InviteRequest {
    /// Minutes the invite stays good; ten if not said, an hour at most.
    minutes: Option<u64>,
}

async fn invite(
    State(st): State<AppState>,
    body: Option<Json<InviteRequest>>,
) -> ApiResult<Json<Value>> {
    let hub = hub(&st)?;
    let minutes = body.and_then(|b| b.minutes).unwrap_or(10).clamp(1, 60);
    // Through the relay: it is told an invite is open (so a relay kept for
    // named owners carries the newcomer while they pair), and the invite
    // says where this hub is carried.
    let text = hub
        .invite_carried(std::time::Duration::from_secs(minutes * 60))
        .await?;
    Ok(Json(json!({ "invite": text, "minutes": minutes })))
}

#[derive(Deserialize)]
struct CodeRequest {
    /// The invite the words hand over: one this hub just made.
    invite: String,
    /// Minutes the words stay good — no longer than the invite.
    minutes: Option<u64>,
}

/// Four words in place of the invite, for reading aloud: the same invite,
/// so it still works once, whichever way it is used.
async fn invite_code(
    State(st): State<AppState>,
    Json(req): Json<CodeRequest>,
) -> ApiResult<Json<Value>> {
    let minutes = req.minutes.unwrap_or(10).clamp(1, 60);
    let code = hub(&st)?
        .offer_code(&req.invite, std::time::Duration::from_secs(minutes * 60))
        .await?;
    Ok(Json(json!({ "code": code, "minutes": minutes })))
}

#[derive(Deserialize)]
struct PairRequest {
    /// An invite, or the four words of a pairing code.
    invite: String,
}

async fn pair(State(st): State<AppState>, Json(req): Json<PairRequest>) -> ApiResult<Json<Value>> {
    let hub = hub(&st)?;
    let peer = if tessera_share::code::Code::parse(&req.invite).is_some() {
        hub.accept_code(&req.invite).await?
    } else {
        hub.accept_invite(&req.invite).await?
    };
    Ok(Json(json!({ "peer": peer })))
}

#[derive(Deserialize)]
struct QrRequest {
    text: String,
}

/// An invite as a QR code, drawn here: nothing about it leaves the machine.
async fn qr_make(Json(req): Json<QrRequest>) -> ApiResult<Response> {
    if req.text.len() > 1024 {
        return Err(ShareApiError::Bad("too long for a QR code".into()));
    }
    let code = qrcode::QrCode::with_error_correction_level(req.text.as_bytes(), qrcode::EcLevel::M)
        .map_err(|e| ShareApiError::Bad(e.to_string()))?;
    let svg = code
        .render::<qrcode::render::svg::Color<'_>>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .build();
    Ok((
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        svg,
    )
        .into_response())
}

/// The largest picture read for a QR code, each way.
const QR_MAX_SIDE: u32 = 4096;

/// The text of the QR code in a picture — a camera frame, or a photo of a
/// screen — read here, so the picture goes nowhere.
async fn qr_read(body: axum::body::Bytes) -> ApiResult<Json<Value>> {
    let text = tokio::task::spawn_blocking(move || -> Result<Option<String>, String> {
        let mut reader = image::ImageReader::new(std::io::Cursor::new(&body[..]))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(QR_MAX_SIDE);
        limits.max_image_height = Some(QR_MAX_SIDE);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let gray = reader.decode().map_err(|e| e.to_string())?.to_luma8();
        let mut prepared = rqrr::PreparedImage::prepare(gray);
        Ok(prepared
            .detect_grids()
            .into_iter()
            .find_map(|grid| grid.decode().ok().map(|(_, text)| text)))
    })
    .await
    .map_err(|e| ShareApiError::Bad(e.to_string()))?
    .map_err(|e| ShareApiError::Bad(format!("not a picture that can be read: {e}")))?;
    Ok(Json(json!({ "text": text })))
}

async fn unpair(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let known = peer(&st, id).await?;
    let store = st.store.clone();
    if !blocking(move || store.unpair_peer(PeerId(id))).await? {
        return Err(ShareApiError::NotFound(format!("peer {id}")));
    }
    // What they shared with us goes too: a peer we no longer know is not one
    // whose albums we keep.
    if let Some(hub) = st.hub.get() {
        hub.mirror().forget(&known)?;
    }
    st.relay.nudge();
    Ok(Json(json!({ "status": "unpaired" })))
}

async fn audit(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let entries = blocking(move || store.peer_audit(PeerId(id), 200)).await?;
    Ok(Json(json!({ "entries": entries })))
}

#[derive(Deserialize)]
struct NewShare {
    peer: i64,
    /// Which photos. Or `album`, which is shorthand for a scope of one.
    scope: Option<Scope>,
    album: Option<i64>,
    /// What the peer sees it called; made up from the scope if absent.
    name: Option<String>,
    /// Where contributions land; the first album taken in, if absent.
    landing: Option<i64>,
    role: Role,
    content: ContentLevel,
    memory: MemoryLevel,
    /// Whether their agents may search it; no, unless said.
    #[serde(default)]
    agents: bool,
    /// Whether originals go with where they were taken; no, unless said.
    #[serde(default)]
    keep_location: bool,
}

fn scope_of(scope: Option<Scope>, album: Option<i64>) -> ApiResult<Scope> {
    match (scope, album) {
        (Some(s), None) => Ok(s),
        (None, Some(a)) => Ok(Scope::album(AlbumId(a))),
        _ => Err(ShareApiError::Bad(
            "say which photos: a scope, or an album".into(),
        )),
    }
}

async fn create_share(
    State(st): State<AppState>,
    Json(req): Json<NewShare>,
) -> ApiResult<Json<Value>> {
    let peer = peer(&st, req.peer).await?;
    let scope = scope_of(req.scope, req.album)?;
    let store = st.store.clone();
    let id = blocking(move || {
        tessera_share::grant(
            store.as_ref(),
            tessera_share::Grant {
                name: req.name,
                scope,
                landing: req.landing.map(AlbumId),
                peer: peer.id,
                role: req.role,
                content: req.content,
                memory: req.memory,
                agents: req.agents,
            },
        )
        .and_then(|id| {
            if req.keep_location {
                store.set_keep_location(id, true)?;
            }
            Ok(id)
        })
    })
    .await?;
    st.relay.nudge();
    Ok(Json(json!({ "share": id.0 })))
}

#[derive(Deserialize)]
struct PreviewRequest {
    scope: Scope,
    /// A live share this scope would replace: then the preview also says
    /// what its peer would gain and lose.
    #[serde(default)]
    share: Option<i64>,
}

#[derive(Deserialize)]
struct EditScope {
    scope: Scope,
    /// What the peer sees it called; unchanged if absent.
    #[serde(default)]
    name: Option<String>,
}

/// Change what a live share holds, and what it is called (spec §9.2). The
/// peer gains what it gains and stops being able to fetch what it loses;
/// what it already received stays with it.
async fn edit_scope(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<EditScope>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let change = blocking(move || {
        tessera_share::policy::edit(store.as_ref(), ShareId(id), &req.scope, req.name.as_deref())
    })
    .await?;
    st.relay.nudge();
    Ok(Json(json!({ "share": id, "change": change })))
}

/// What a scope would share right now, before it is granted: how many
/// photos — after everything held back from sharing is taken out — a few of
/// them to look at, and the name the peer would see if the owner gives none.
async fn preview(
    State(st): State<AppState>,
    Json(req): Json<PreviewRequest>,
) -> ApiResult<Json<Value>> {
    let scope = req.scope.normalised().map_err(ShareApiError::Bad)?;
    let store = st.store.clone();
    let replacing = req.share;
    let (photos, sealed, name, people, held, change) = blocking(move || {
        let (photos, sealed) = tessera_share::policy::holds_and_sealed(store.as_ref(), &scope)?;
        let name = tessera_share::policy::default_name(store.as_ref(), &scope)?;
        let people = people_note(store.as_ref(), &scope, photos.len())?;
        let held = tessera_share::policy::sensitive_held(store.as_ref(), &scope)?;
        let change = replacing
            .map(|s| tessera_share::policy::change(store.as_ref(), ShareId(s), &scope))
            .transpose()?;
        Ok((photos, sealed, name, people, held, change))
    })
    .await?;
    let sample: Vec<i64> = photos.iter().rev().take(12).map(|p| p.id.0).collect();
    Ok(Json(json!({
        "photos": photos.len(),
        "sealed": sealed,
        "sample": sample,
        "name": name,
        "people": people,
        // Sensitive photos it takes in and holds back — the owner's to
        // send anyway, one by one (spec §9.1).
        "sensitive_held": held.iter().map(|p| p.id.0).collect::<Vec<_>>(),
        // Against the share it would replace, when it would.
        "change": change,
    })))
}

async fn revoke(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    if !blocking(move || store.revoke_share(ShareId(id))).await? {
        return Err(ShareApiError::NotFound(format!("live share {id}")));
    }
    // Taken back here at once; on the relay at the next turn, which this
    // asks for now.
    st.relay.nudge();
    Ok(Json(json!({ "status": "revoked" })))
}

#[derive(Deserialize)]
struct AgentsRequest {
    allowed: bool,
}

/// Let a share's peer's agents search it, or stop them — in place, since it
/// changes who on their side may ask, not what is shared. Takes effect with
/// the next question: nothing about it is on the relay, which agents are
/// never answered from.
async fn set_agents(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<AgentsRequest>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    if !blocking(move || store.set_share_agents(ShareId(id), req.allowed)).await? {
        return Err(ShareApiError::NotFound(format!("live share {id}")));
    }
    Ok(Json(json!({ "agents": req.allowed })))
}

#[derive(Deserialize)]
struct LocationRequest {
    keep: bool,
}

/// Let a share's originals go with where they were taken, or not. The
/// originals already on the relay are replaced at the next publish; what a
/// peer has already taken away is theirs.
async fn set_location(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<LocationRequest>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    if !blocking(move || store.set_keep_location(ShareId(id), req.keep)).await? {
        return Err(ShareApiError::NotFound(format!("live share {id}")));
    }
    st.relay.nudge();
    Ok(Json(json!({ "keep_location": req.keep })))
}

/// The same, for a space and every member's share in it.
async fn set_space_location(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<LocationRequest>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    if !blocking(move || store.set_space_keep_location(SpaceId(id), req.keep)).await? {
        return Err(ShareApiError::NotFound(format!("open space {id}")));
    }
    st.relay.nudge();
    Ok(Json(json!({ "keep_location": req.keep })))
}

#[derive(Deserialize)]
struct RoleRequest {
    role: Role,
}

/// Change what a space's member may do — view, add, or add and take out.
async fn set_role(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<RoleRequest>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    blocking(move || tessera_share::policy::set_member_role(store.as_ref(), ShareId(id), req.role))
        .await?;
    Ok(Json(json!({ "role": req.role })))
}

#[derive(Deserialize)]
struct NewSpace {
    /// The album to make a space of; or `name`, for a new, empty one.
    album: Option<i64>,
    name: Option<String>,
    /// Whom it is of, by sharing key: the space then also holds every
    /// photo the owner has confirmed shows them.
    #[serde(default)]
    person: Option<String>,
    content: ContentLevel,
    memory: MemoryLevel,
    #[serde(default)]
    agents: bool,
    /// Whether originals go with where they were taken; no, unless said.
    #[serde(default)]
    keep_location: bool,
}

/// Make a space: of an album the owner already has, or of a new one.
async fn create_space(
    State(st): State<AppState>,
    Json(req): Json<NewSpace>,
) -> ApiResult<Json<Value>> {
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    let store = st.store.clone();
    let (space, album) = blocking(move || {
        let (album, made) = match (req.album, name) {
            (Some(a), None) => (AlbumId(a), false),
            (None, Some(n)) => (store.create_album(&NewAlbum::manual(n))?, true),
            _ => {
                return Err(tessera_core::Error::InvalidData(
                    "say which album, or name a new one".into(),
                ))
            }
        };
        let space = match tessera_share::policy::open_space(
            store.as_ref(),
            album,
            req.person.as_deref(),
            req.content,
            req.memory,
            req.agents,
        )
        .and_then(|space| {
            if req.keep_location {
                store.set_space_keep_location(space, true)?;
            }
            Ok(space)
        }) {
            Ok(space) => space,
            Err(e) => {
                // A refused space leaves no album behind it.
                if made {
                    use tessera_core::suggest::SuggestStore;
                    let _ = store.delete_album_if_empty(album);
                }
                return Err(e);
            }
        };
        Ok((space, album))
    })
    .await?;
    Ok(Json(json!({ "space": space.0, "album": album.0 })))
}

fn open_space_of(
    store: &tessera_store::SqliteStore,
    id: i64,
) -> tessera_core::Result<tessera_core::Space> {
    store
        .get_space(SpaceId(id))?
        .filter(|s| s.closed_at.is_none())
        .ok_or_else(|| tessera_core::Error::not_found("open space", id))
}

/// What a space's members see, for its owner: the album, and in a space of
/// someone the photos confirmed to show them, less what was taken out — and
/// nothing a vault or the sensitive tier holds back from every share.
async fn space_photos(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let ids = blocking(move || {
        let space = open_space_of(store.as_ref(), id)?;
        let (now, _) = tessera_share::policy::holds_and_sealed(store.as_ref(), &space.scope())?;
        Ok(now.into_iter().map(|p| p.id.0).collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(json!({ "photo_ids": ids })))
}

/// The owner takes a photo out of a space: out of its album, and out of the
/// space when it is there because it shows the person the space is of.
/// The photo stays in the library.
async fn space_take_out(
    State(st): State<AppState>,
    Path((id, photo)): Path<(i64, i64)>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    blocking(move || {
        let space = open_space_of(store.as_ref(), id)?;
        tessera_share::policy::take_out_of_space(
            store.as_ref(),
            Some(space.id),
            space.album,
            PhotoId(photo),
        )
    })
    .await?;
    st.relay.nudge();
    Ok(Json(json!({ "status": "taken out" })))
}

/// Close a space: every member loses it at once. The album stays.
async fn close_space(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    if !blocking(move || store.close_space(SpaceId(id))).await? {
        return Err(ShareApiError::NotFound(format!("open space {id}")));
    }
    st.relay.nudge();
    Ok(Json(json!({ "status": "closed" })))
}

/// Let every member's agents search a space, or none of them.
async fn set_space_agents(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<AgentsRequest>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    if !blocking(move || store.set_space_agents(SpaceId(id), req.allowed)).await? {
        return Err(ShareApiError::NotFound(format!("open space {id}")));
    }
    Ok(Json(json!({ "agents": req.allowed })))
}

#[derive(Deserialize)]
struct NewMember {
    peer: i64,
    role: Role,
}

/// Add a paired peer to a space.
async fn add_member(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<NewMember>,
) -> ApiResult<Json<Value>> {
    let peer = peer(&st, req.peer).await?;
    let store = st.store.clone();
    let share = blocking(move || {
        tessera_share::policy::add_member(store.as_ref(), SpaceId(id), peer.id, req.role)
    })
    .await?;
    st.relay.nudge();
    Ok(Json(json!({ "share": share.0 })))
}

/// Whether to answer from the mirror: only when the other hub could not be
/// reached. A refusal is its owner's answer and stands.
pub(crate) fn offline(e: &ShareError) -> bool {
    matches!(e, ShareError::Transport(_))
}

/// What each share of a peer's keeps here, by share id.
fn kept_here(
    hub: &tessera_share::Hub<tessera_store::SqliteStore>,
    peer: &tessera_core::Peer,
    shares: &[tessera_share::RemoteShare],
) -> Value {
    let mirror = hub.mirror();
    let mut out = serde_json::Map::new();
    for s in shares {
        if let Ok(kept) = mirror.kept(peer, s.id) {
            out.insert(s.id.to_string(), json!(kept));
        }
    }
    Value::Object(out)
}

#[derive(Deserialize)]
struct KeepOffline {
    keep: bool,
}

/// Keep a peer's share here to look through offline — its originals
/// collected ahead from the peer's relay, not only when one is opened — or
/// stop, which takes away the originals only it kept.
async fn keep_offline(
    State(st): State<AppState>,
    Path((id, share)): Path<(i64, i64)>,
    Json(req): Json<KeepOffline>,
) -> ApiResult<Json<Value>> {
    let peer = peer(&st, id).await?;
    if peer.relay_hint.is_none() {
        return Err(ShareApiError::Bad(format!(
            "{} has no relay to collect from; their photos come only while they are online",
            peer.name
        )));
    }
    let hub = hub(&st)?;
    let mirror = hub.mirror();
    mirror.keep_originals(&peer, share, req.keep)?;
    if req.keep {
        // Collected at the next turn — asked for now.
        st.relay.nudge();
    }
    Ok(Json(
        json!({ "share": share, "kept": mirror.kept(&peer, share)? }),
    ))
}

async fn remote_shares(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let peer = peer(&st, id).await?;
    let hub = hub(&st)?;
    match hub.remote_shares(&peer).await {
        Ok(shares) => {
            let kept = kept_here(&hub, &peer, &shares);
            Ok(Json(
                json!({ "peer": peer, "shares": shares, "offline": false, "kept": kept }),
            ))
        }
        Err(e) if offline(&e) => {
            let mirror = hub.mirror();
            let synced_at = mirror.synced_at(&peer).ok_or(e)?;
            let shares: Vec<_> = mirror
                .manifests(&peer)?
                .into_iter()
                .map(|m| m.share)
                .collect();
            let kept = kept_here(&hub, &peer, &shares);
            Ok(Json(json!({
                "peer": peer,
                "shares": shares,
                "offline": true,
                "synced_at": synced_at,
                "kept": kept,
            })))
        }
        Err(e) => Err(e.into()),
    }
}

async fn remote_list(
    State(st): State<AppState>,
    Path((id, share)): Path<(i64, i64)>,
) -> ApiResult<Json<Value>> {
    let peer = peer(&st, id).await?;
    let hub = hub(&st)?;
    // What we asked out while the owner was away is settled against what
    // the share holds now; refusals are said until they are read.
    match hub.remote_list(&peer, share).await {
        Ok(mut photos) => {
            let not_removed = hub.settle_removals(&peer, share, &mut photos, true).await?;
            Ok(Json(json!({
                "photos": photos,
                "offline": false,
                "not_removed": not_removed,
            })))
        }
        Err(e) if offline(&e) => {
            let mirror = hub.mirror();
            let synced_at = mirror.synced_at(&peer).ok_or(e)?;
            let manifest = mirror
                .manifest(&peer, share)?
                .ok_or_else(|| ShareApiError::Refused("no such share".into()))?;
            let mut photos: Vec<_> = manifest.photos.into_iter().map(|p| p.photo).collect();
            let not_removed = hub
                .settle_removals(&peer, share, &mut photos, false)
                .await?;
            Ok(Json(json!({
                "photos": photos,
                "offline": true,
                "synced_at": synced_at,
                "not_removed": not_removed,
            })))
        }
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize)]
struct PhotoQuery {
    size: Option<Size>,
}

/// A photo from a peer's share, streamed through — never stored here, unless
/// it came from the peer's relay, when it is kept in the mirror with the
/// rest of what was collected.
async fn remote_photo(
    State(st): State<AppState>,
    Path((id, share, photo)): Path<(i64, i64, String)>,
    Query(q): Query<PhotoQuery>,
) -> ApiResult<Response> {
    let peer = peer(&st, id).await?;
    let size = q.size.unwrap_or(Size::Thumb);
    let hub = hub(&st)?;
    let bytes = match hub.fetch(&peer, share, &photo, size).await {
        Err(e) if offline(&e) => hub.mirrored_fetch(&peer, share, &photo, size).await?,
        other => other?,
    };
    let mime = match size {
        Size::Thumb => "image/jpeg",
        // The bytes say what they are; the browser sniffs originals.
        Size::Full => "application/octet-stream",
    };
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "private, max-age=300"),
        ],
        Body::from(bytes),
    )
        .into_response())
}

#[derive(Deserialize)]
struct Contribution {
    photo: i64,
    /// Whether the photo goes with where it was taken; no, unless said.
    #[serde(default)]
    keep_location: bool,
}

#[derive(Deserialize)]
struct Removal {
    /// The photo's content hash, as the share listed it.
    photo: String,
}

/// Take a photo out of a peer's space. When the owner is away the request
/// waits in their inbox, and their hub decides it — by its rules then —
/// when it is next online.
async fn remote_remove(
    State(st): State<AppState>,
    Path((id, share)): Path<(i64, i64)>,
    Json(req): Json<Removal>,
) -> ApiResult<Json<Value>> {
    let peer = peer(&st, id).await?;
    let hub = hub(&st)?;
    match hub.remove(&peer, share, &req.photo).await {
        Ok(()) => Ok(Json(json!({ "status": "removed", "queued": false }))),
        Err(e) if offline(&e) && peer.relay_hint.is_some() => {
            hub.queue_removal(&peer, share, &req.photo).await?;
            Ok(Json(json!({ "status": "queued", "queued": true })))
        }
        Err(e) => Err(e.into()),
    }
}

/// Put away a refusal of a removal asked while the owner was away.
async fn forget_removal(
    State(st): State<AppState>,
    Path((id, share, photo)): Path<(i64, i64, String)>,
) -> ApiResult<Json<Value>> {
    let peer = peer(&st, id).await?;
    let gone = hub(&st)?.forget_removal(&peer, share, &photo).await?;
    Ok(Json(json!({ "forgotten": gone })))
}

/// Send one of this library's photos into a peer's share.
async fn contribute(
    State(st): State<AppState>,
    Path((id, share)): Path<(i64, i64)>,
    Json(req): Json<Contribution>,
) -> ApiResult<Json<Value>> {
    let peer = peer(&st, id).await?;
    let store = st.store.clone();
    // Only what the owner can see right now: a photo in a locked vault is not
    // something to send anywhere.
    let (name, bytes) = blocking(move || {
        let photo = store
            .get_visible_photo(PhotoId(req.photo))?
            .ok_or_else(|| tessera_core::Error::not_found("photo", req.photo))?;
        let path = std::path::PathBuf::from(&photo.file_path);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "photo".into());
        // Without where it was taken, unless the owner keeps it.
        let bytes = tessera_share::policy::original_to_send(&path, req.keep_location)?
            .map_err(tessera_core::Error::InvalidData)?;
        Ok((name, bytes))
    })
    .await?;
    let hub = hub(&st)?;
    match hub.contribute(&peer, share, &name, &bytes).await {
        Ok(hash) => Ok(Json(json!({ "photo": hash, "queued": false }))),
        // The owner is away: leave it in their inbox, for them to import —
        // under their rules — when they are next online.
        Err(e) if offline(&e) && peer.relay_hint.is_some() => {
            let hash = hub.queue_contribution(&peer, share, &name, &bytes).await?;
            Ok(Json(json!({ "photo": hash, "queued": true })))
        }
        Err(e) => Err(e.into()),
    }
}
