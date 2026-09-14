//! HTTP routes, handlers, and DTOs.

use std::convert::Infallible;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use tower_http::cors::CorsLayer;

use tessera_ai::{
    AppearanceIndex, CaptionIndex, FaceIndex, ObjectIndex, OcrIndex, RollupEngine, SemanticIndex,
};
use tessera_core::{
    Album, AlbumId, AlbumStore, AppearanceStore, BrainStore, CaptionStore, EditStore,
    Event as BrainEvent, EventId, FaceStore, NewAlbum, OcrStore, Photo, PhotoId, PhotoStore,
    PolicyStore, RollupScope, TagStore,
};
use tessera_index::{Indexer, Progress};

use crate::events::ServerEvent;
use crate::state::AppState;

/// Build the application router.
pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/overview", get(overview))
        .route("/api/search", get(search))
        .route("/api/timeline", get(timeline))
        .route("/api/highlights", get(highlights))
        .route("/api/colors", get(colors))
        .route("/api/photos/:id", get(photo_details))
        .route("/api/photos/:id/file", get(photo_file))
        .route("/api/photos/:id/thumb", get(photo_thumb))
        .route("/api/albums", get(list_albums).post(create_album))
        .route("/api/albums/:id", get(get_album))
        .route("/api/albums/:id/photos", post(add_to_album))
        .route("/api/scan", post(scan))
        .route("/api/brain/events", get(list_brain_events))
        .route("/api/brain/events/:id", get(get_brain_event))
        .route("/api/brain/rollups/:scope", get(rollups_by_scope))
        .route("/api/brain/rollups/:scope/:key", get(rollup_by_key))
        .route("/api/brain/rebuild", post(rebuild_brain))
        .route("/api/tags", get(list_tags))
        .route("/api/photos/:id/tags", post(add_photo_tag))
        .route("/api/photos/:id/tags/:tag", delete(remove_photo_tag))
        .route(
            "/api/corrections",
            get(list_corrections).post(record_correction),
        )
        .route("/api/people", get(list_people))
        .route("/api/people/:id", get(get_person))
        .route("/api/people/:id/name", post(name_person))
        .route(
            "/mcp",
            post(crate::mcp::post)
                .get(crate::mcp::stream)
                .delete(crate::mcp::end_session),
        )
        .route("/api/edits/:token", get(edit_draft).delete(discard_edit))
        .route("/api/edits/:token/commit", post(commit_edit))
        .route("/api/mcp/sessions", get(crate::mcp::list_sessions))
        .route("/api/mcp/tools", get(mcp_tools))
        .route("/api/mcp/agents", get(mcp_agents))
        .route(
            "/api/mcp/grants/:agent",
            get(list_mcp_grants).delete(clear_agent_grants),
        )
        .route("/api/mcp/audit", get(mcp_audit))
        .route("/api/mcp/grants", post(set_mcp_grant))
        .route("/api/mcp/grants/:agent/:tool", delete(clear_mcp_grant))
        .route("/api/events", get(event_stream))
        .layer(axum::middleware::from_fn(crate::mcp::guard_origin))
        .layer(CorsLayer::permissive().expose_headers(tower_http::cors::Any))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Error handling
// ---------------------------------------------------------------------------

/// A handler error mapped to an HTTP status + JSON body.
enum ApiError {
    NotFound(String),
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            ApiError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl From<tessera_core::Error> for ApiError {
    fn from(e: tessera_core::Error) -> Self {
        match e {
            tessera_core::Error::NotFound { .. } => ApiError::NotFound(e.to_string()),
            other => ApiError::Internal(other.to_string()),
        }
    }
}

/// Run a blocking store closure on the blocking pool, mapping errors to [`ApiError`].
async fn blocking<T, F>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> tessera_core::Result<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::Internal(format!("task join error: {e}")))?
        .map_err(ApiError::from)
}

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

/// A compact photo record for list/search responses.
#[derive(Serialize)]
struct PhotoSummary {
    id: i64,
    file_path: String,
    taken_at: Option<i64>,
    imported_at: i64,
    width: Option<u32>,
    height: Option<u32>,
    mime: String,
    sensitivity_tier: String,
    vaulted: bool,
    group: Option<String>,
}

impl From<Photo> for PhotoSummary {
    fn from(p: Photo) -> Self {
        Self {
            id: p.id.0,
            file_path: p.file_path,
            taken_at: p.taken_at.map(|t| t.0),
            imported_at: p.imported_at.0,
            width: p.width,
            height: p.height,
            mime: p.mime,
            sensitivity_tier: p.sensitivity_tier.as_str().to_string(),
            vaulted: p.vaulted,
            group: p.live_photo_pair_id,
        }
    }
}

/// A compact album record.
#[derive(Serialize)]
struct AlbumDto {
    id: i64,
    name: String,
    kind: String,
}

impl From<Album> for AlbumDto {
    fn from(a: Album) -> Self {
        Self {
            id: a.id.0,
            name: a.name,
            kind: a.kind.as_str().to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Read handlers
// ---------------------------------------------------------------------------

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok", "service": "tessera-server" }))
}

async fn overview(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let (photos, albums, entities, events, kinds) = blocking(move || {
        Ok((
            store.count()?,
            store.list_albums()?.len() as u64,
            store.list_entities(None)?.len() as u64,
            store.list_events()?.len() as u64,
            store.kind_counts()?,
        ))
    })
    .await?;
    Ok(Json(json!({
        "photos": photos,
        "albums": albums,
        "entities": entities,
        "events": events,
        "kinds": kinds,
    })))
}

#[derive(Deserialize)]
struct LimitQuery {
    #[serde(default)]
    limit: Option<usize>,
}

/// The best-looking photographs, highest aesthetic score first (spec §6
/// Pass 2). Screenshots, documents, and vaulted photos never appear.
async fn highlights(
    State(st): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<Vec<PhotoSummary>>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(30).min(500);
    let out = blocking(move || {
        let mut v = Vec::new();
        for id in store.best_photos(limit)? {
            if let Some(p) = store.get_photo(id)? {
                v.push(PhotoSummary::from(p));
            }
        }
        Ok(v)
    })
    .await?;
    Ok(Json(out))
}

/// The library's dominant colors with photo counts — the palette browser.
/// Each name is also a plain keyword search.
async fn colors(
    State(st): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(12).min(64);
    let out = blocking(move || store.color_counts(limit)).await?;
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default)]
    limit: Option<usize>,
    /// `"semantic"` for CLIP vector search; otherwise keyword (FTS) search.
    #[serde(default)]
    mode: Option<String>,
}

async fn search(
    State(st): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Vec<PhotoSummary>>, ApiError> {
    let store = st.store.clone();
    let embedder = st.embedder.clone();
    let limit = query.limit.unwrap_or(50).min(500);
    let semantic = query.mode.as_deref() == Some("semantic");
    let out = blocking(move || {
        let ids = if semantic {
            SemanticIndex::new(embedder.as_ref(), store.as_ref()).search(&query.q, limit)?
        } else {
            store.search(&query.q, limit)?
        };
        let mut v = Vec::new();
        for id in ids {
            if let Some(p) = store.get_photo(id)? {
                v.push(PhotoSummary::from(p));
            }
        }
        Ok(v)
    })
    .await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct TimelineQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn timeline(
    State(st): State<AppState>,
    Query(query): Query<TimelineQuery>,
) -> Result<Json<Vec<PhotoSummary>>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(200).min(2000);
    let out = blocking(move || {
        let mut photos = store.list_active_by_time()?;
        photos.truncate(limit);
        Ok(photos
            .into_iter()
            .map(PhotoSummary::from)
            .collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(out))
}

async fn photo_details(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let detail = blocking(move || {
        let pid = PhotoId(id);
        let Some(photo) = store.get_photo(pid)? else {
            return Ok(None);
        };
        Ok(Some((
            photo,
            store.get_location(pid)?,
            store.list_exif(pid)?,
            store.captions_for(pid)?,
            store.ocr_for(pid)?,
            store.tags_for(pid)?,
            store.appearance_for(pid)?,
            store.derivation_of(pid)?,
        )))
    })
    .await?;

    match detail {
        None => Err(ApiError::NotFound(format!("photo {id}"))),
        Some((photo, location, exif, captions, ocr, tags, appearance, derivation)) => {
            Ok(Json(json!({
                "photo": PhotoSummary::from(photo),
                "location": location,
                "exif": exif,
                "captions": captions
                    .into_iter()
                    .map(|c| json!({ "model": c.model, "pass_version": c.pass_version, "text": c.text }))
                    .collect::<Vec<_>>(),
                "ocr": ocr
                    .into_iter()
                    .map(|r| json!({ "text": r.text, "confidence": r.confidence }))
                    .collect::<Vec<_>>(),
                "tags": tags,
                "appearance": appearance,
                "derived_from": derivation,
            })))
        }
    }
}

/// Serve a draft edit's bytes, so the owner can see what is being proposed
/// before any of it is kept (spec §8.3).
async fn edit_draft(
    State(st): State<AppState>,
    Path(token): Path<String>,
) -> Result<Response, ApiError> {
    let workshop = st.workshop.clone();
    let path = tokio::task::spawn_blocking(move || workshop.draft_path(&token))
        .await
        .map_err(|e| ApiError::Internal(format!("task join error: {e}")))?
        .ok_or_else(|| ApiError::NotFound("draft".into()))?;
    let mime = if path.extension().and_then(|e| e.to_str()) == Some("png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| ApiError::Internal(format!("read draft: {e}")))?;
    Ok(([(axum::http::header::CONTENT_TYPE, mime)], bytes).into_response())
}

/// The owner keeps a draft. This is the human half of the draft-and-confirm
/// loop: an agent proposes an edit, and the person whose library it is decides
/// whether it becomes a photo. Authorship is recorded as `owner`.
async fn commit_edit(
    State(st): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let workshop = st.workshop.clone();
    let committed = blocking(move || workshop.keep(&token, "owner")).await?;
    Ok(Json(json!({
        "photo_id": committed.photo_id,
        "file_path": committed.file_path,
    })))
}

/// The owner throws a draft away.
async fn discard_edit(State(st): State<AppState>, Path(token): Path<String>) -> Json<Value> {
    let workshop = st.workshop.clone();
    let dropped = tokio::task::spawn_blocking(move || workshop.drop_draft(&token))
        .await
        .unwrap_or(false);
    Json(json!({ "discarded": dropped }))
}

/// Serve a photo's original bytes. Vaulted photos are invisible (Design Law 6).
async fn photo_file(State(st): State<AppState>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let store = st.store.clone();
    let photo = blocking(move || store.get_photo(PhotoId(id))).await?;
    let photo = match photo {
        Some(p) if !p.vaulted => p,
        _ => return Err(ApiError::NotFound(format!("photo {id}"))),
    };
    let bytes = tokio::fs::read(&photo.file_path)
        .await
        .map_err(|e| ApiError::Internal(format!("read {}: {e}", photo.file_path)))?;
    Ok(([(axum::http::header::CONTENT_TYPE, photo.mime)], bytes).into_response())
}

/// Serve a cached thumbnail, generating it on first request. Falls back to the
/// original bytes if the image cannot be thumbnailed. Vaulted photos are hidden.
async fn photo_thumb(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let store = st.store.clone();
    let thumbs = st.thumbs.clone();
    let served = blocking(move || {
        let Some(photo) = store.get_photo(PhotoId(id))? else {
            return Ok(None);
        };
        if photo.vaulted {
            return Ok(None);
        }
        let original = std::path::Path::new(&photo.file_path);
        let result = match thumbs.ensure_from_file(&photo.content_hash, original) {
            Ok(thumb) => (std::fs::read(&thumb)?, "image/jpeg".to_string()),
            Err(_) => (std::fs::read(original)?, photo.mime),
        };
        Ok(Some(result))
    })
    .await?;

    match served {
        None => Err(ApiError::NotFound(format!("photo {id}"))),
        Some((bytes, mime)) => {
            Ok(([(axum::http::header::CONTENT_TYPE, mime)], bytes).into_response())
        }
    }
}

async fn list_albums(State(st): State<AppState>) -> Result<Json<Vec<AlbumDto>>, ApiError> {
    let store = st.store.clone();
    let albums = blocking(move || store.list_albums()).await?;
    Ok(Json(albums.into_iter().map(AlbumDto::from).collect()))
}

async fn get_album(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let out = blocking(move || {
        let aid = AlbumId(id);
        let Some(album) = store.get_album(aid)? else {
            return Ok(None);
        };
        Ok(Some((album, store.album_photos(aid)?)))
    })
    .await?;

    match out {
        None => Err(ApiError::NotFound(format!("album {id}"))),
        Some((album, photos)) => Ok(Json(json!({
            "album": AlbumDto::from(album),
            "photo_ids": photos.into_iter().map(|p| p.0).collect::<Vec<_>>(),
        }))),
    }
}

// ---------------------------------------------------------------------------
// Brain reads (spec §7.2 Tier 1): events and pre-written rollups
// ---------------------------------------------------------------------------

async fn list_brain_events(State(st): State<AppState>) -> Result<Json<Vec<BrainEvent>>, ApiError> {
    let store = st.store.clone();
    let events = blocking(move || store.list_events()).await?;
    Ok(Json(events))
}

/// An event plus its rollup and member photos. Membership is derived from the
/// event's time range (spec §7.1 has no event↔photo join table); vaulted
/// photos stay invisible (Design Law 6).
async fn get_brain_event(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let out = blocking(move || {
        let Some(event) = store.get_event(EventId(id))? else {
            return Ok(None);
        };
        let rollup = store.get_rollup(RollupScope::Event, &id.to_string())?;
        let photo_ids: Vec<i64> = store
            .list_active_by_time()?
            .into_iter()
            .filter(|p| !p.vaulted)
            .filter(|p| {
                p.taken_at
                    .is_some_and(|t| t.0 >= event.time_start.0 && t.0 <= event.time_end.0)
            })
            .map(|p| p.id.0)
            .collect();
        Ok(Some((event, rollup, photo_ids)))
    })
    .await?;

    match out {
        None => Err(ApiError::NotFound(format!("event {id}"))),
        Some((event, rollup, photo_ids)) => Ok(Json(json!({
            "event": event,
            "rollup": rollup,
            "photo_ids": photo_ids,
        }))),
    }
}

fn parse_scope(scope: &str) -> Result<RollupScope, ApiError> {
    RollupScope::parse(scope).map_err(|_| ApiError::NotFound(format!("rollup scope {scope}")))
}

async fn rollups_by_scope(
    State(st): State<AppState>,
    Path(scope): Path<String>,
) -> Result<Json<Vec<tessera_core::Rollup>>, ApiError> {
    let scope = parse_scope(&scope)?;
    let store = st.store.clone();
    let rollups = blocking(move || store.list_rollups(scope)).await?;
    Ok(Json(rollups))
}

async fn rollup_by_key(
    State(st): State<AppState>,
    Path((scope, key)): Path<(String, String)>,
) -> Result<Json<tessera_core::Rollup>, ApiError> {
    let scope = parse_scope(&scope)?;
    let store = st.store.clone();
    let k = key.clone();
    let rollup = blocking(move || store.get_rollup(scope, &k)).await?;
    rollup
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("rollup {}/{key}", scope.as_str())))
}

/// Rebuild the BRAIN layer on demand (Pass 4 is idempotent wipe-and-rebuild).
async fn rebuild_brain(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let report = blocking(move || RollupEngine::new(store.as_ref()).run()).await?;
    let _ = st.events.send(ServerEvent::BrainUpdated {
        entities: report.entities,
        events: report.events,
        rollups: report.rollups,
    });
    Ok(Json(json!({
        "entities": report.entities,
        "events": report.events,
        "rollups": report.rollups,
    })))
}

// ---------------------------------------------------------------------------
// People (spec §6 Pass 2 faces — opt-in, local-only, Design Law 7)
// ---------------------------------------------------------------------------

async fn list_people(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let people = blocking(move || store.list_people()).await?;
    Ok(Json(json!({ "people": people })))
}

async fn get_person(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let out = blocking(move || {
        let Some(person) = store
            .list_people()?
            .into_iter()
            .find(|p| p.cluster_id == id)
        else {
            return Ok(None);
        };
        Ok(Some((person, store.person_photos(id)?)))
    })
    .await?;
    match out {
        None => Err(ApiError::NotFound(format!("person {id}"))),
        Some((person, photos)) => Ok(Json(json!({
            "person": person,
            "photo_ids": photos.into_iter().map(|p| p.0).collect::<Vec<_>>(),
        }))),
    }
}

#[derive(Deserialize)]
struct NamePerson {
    name: String,
}

/// One-tap labeling: the anonymous cluster gets a name (local-only). The
/// label is also recorded as a correction — user signal for Design Law 10.
async fn name_person(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<NamePerson>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    blocking(move || {
        let before = store
            .list_people()?
            .into_iter()
            .find(|p| p.cluster_id == id)
            .and_then(|p| p.display_name);
        store.name_person(id, &req.name)?;
        store.record_correction(
            &format!("person:{id}"),
            before.map(|n| json!({ "name": n }).to_string()).as_deref(),
            Some(&json!({ "name": req.name }).to_string()),
            Some("owner"),
        )?;
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "status": "ok" })))
}

// ---------------------------------------------------------------------------
// Tags (spec §7.1): AI object labels + the owner's own keywords
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct TagsQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn list_tags(
    State(st): State<AppState>,
    Query(query): Query<TagsQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(100).min(1000);
    let tags = blocking(move || store.tag_counts(limit)).await?;
    Ok(Json(json!({ "tags": tags })))
}

#[derive(Deserialize)]
struct AddTag {
    tag: String,
}

async fn add_photo_tag(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<AddTag>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    blocking(move || {
        if store.get_photo(PhotoId(id))?.is_none() {
            return Err(tessera_core::Error::not_found("photo", id));
        }
        store.add_user_tag(PhotoId(id), &req.tag)
    })
    .await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn remove_photo_tag(
    State(st): State<AppState>,
    Path((id, tag)): Path<(i64, String)>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    blocking(move || store.remove_user_tag(PhotoId(id), &tag)).await?;
    Ok(Json(json!({ "status": "ok" })))
}

// ---------------------------------------------------------------------------
// Corrections (Design Law 10): user signal the passes fold back in
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct CorrectionsQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn list_corrections(
    State(st): State<AppState>,
    Query(query): Query<CorrectionsQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(100).min(1000);
    let corrections = blocking(move || store.list_corrections(limit)).await?;
    Ok(Json(json!({ "corrections": corrections })))
}

#[derive(Deserialize)]
struct NewCorrection {
    target: String,
    #[serde(default)]
    before: Option<Value>,
    after: Value,
}

/// Record a correction, then rebuild the brain so it applies immediately
/// (Design Law 10's first leg). The rebuild's result streams as BrainUpdated.
async fn record_correction(
    State(st): State<AppState>,
    Json(req): Json<NewCorrection>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let report = blocking(move || {
        store.record_correction(
            &req.target,
            req.before.map(|v| v.to_string()).as_deref(),
            Some(&req.after.to_string()),
            Some("owner"),
        )?;
        RollupEngine::new(store.as_ref()).run()
    })
    .await?;
    let _ = st.events.send(ServerEvent::BrainUpdated {
        entities: report.entities,
        events: report.events,
        rollups: report.rollups,
    });
    Ok(Json(json!({
        "status": "ok",
        "entities": report.entities,
        "events": report.events,
        "rollups": report.rollups,
    })))
}

// ---------------------------------------------------------------------------
// Agent policy (spec §8): the owner's view of grants and the audit trail
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct AuditQuery {
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn mcp_audit(
    State(st): State<AppState>,
    Query(query): Query<AuditQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(100).min(1000);
    let entries = blocking(move || match query.agent {
        Some(agent) => store.audit_for(&agent, limit),
        None => store.recent_audit(limit),
    })
    .await?;
    Ok(Json(json!({ "entries": entries })))
}

/// Every tool the MCP server ships, with its category and its default.
///
/// The control surface is built from this, so a tool cannot be added without
/// appearing somewhere the owner can allow or refuse it.
async fn mcp_tools() -> Json<Value> {
    Json(json!({ "tools": tessera_mcp::catalog() }))
}

/// Who has been talking to this library, and whether they are connected now.
async fn mcp_agents(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let mut agents = blocking(move || store.list_agents()).await?;
    let live: std::collections::HashSet<String> = st
        .mcp
        .list()
        .into_iter()
        .map(|(_, session)| session.agent)
        .collect();

    // An agent connected right now but with nothing recorded yet still
    // belongs in the list: the owner should see it while it is there.
    for agent in &live {
        if !agents.iter().any(|a| &a.agent == agent) {
            agents.push(tessera_core::AgentSummary {
                agent: agent.clone(),
                calls: 0,
                denied: 0,
                last_seen: None,
                rules: 0,
            });
        }
    }

    let out: Vec<Value> = agents
        .into_iter()
        .map(|a| {
            json!({
                "agent": a.agent,
                "calls": a.calls,
                "denied": a.denied,
                "last_seen": a.last_seen.map(|t| t.0),
                "rules": a.rules,
                "connected": live.contains(&a.agent),
            })
        })
        .collect();
    Ok(Json(json!({ "agents": out })))
}

/// Drop every rule the owner set for an agent, returning it to the defaults.
async fn clear_agent_grants(
    State(st): State<AppState>,
    Path(agent): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let removed = blocking(move || store.clear_agent_grants(&agent)).await?;
    Ok(Json(json!({ "cleared": removed })))
}

async fn list_mcp_grants(
    State(st): State<AppState>,
    Path(agent): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let grants = blocking(move || store.list_grants(&agent)).await?;
    Ok(Json(json!({ "grants": grants })))
}

#[derive(Deserialize)]
struct SetGrant {
    agent: String,
    tool: String,
    allowed: bool,
}

async fn set_mcp_grant(
    State(st): State<AppState>,
    Json(req): Json<SetGrant>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    blocking(move || store.set_grant(&req.agent, &req.tool, req.allowed)).await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn clear_mcp_grant(
    State(st): State<AppState>,
    Path((agent, tool)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    blocking(move || store.clear_grant(&agent, &tool)).await?;
    Ok(Json(json!({ "status": "ok" })))
}

// ---------------------------------------------------------------------------
// Write / action handlers
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct CreateAlbum {
    name: String,
}

async fn create_album(
    State(st): State<AppState>,
    Json(req): Json<CreateAlbum>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let id = blocking(move || store.create_album(&NewAlbum::manual(req.name))).await?;
    Ok(Json(json!({ "id": id.0 })))
}

#[derive(Deserialize)]
struct AddToAlbum {
    photo_id: i64,
}

async fn add_to_album(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<AddToAlbum>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    blocking(move || store.add_photo_to_album(AlbumId(id), PhotoId(req.photo_id), None)).await?;
    Ok(Json(json!({ "status": "ok" })))
}

#[derive(Deserialize)]
struct ScanRequest {
    path: String,
}

/// Kick off a background scan. Returns immediately; progress arrives over `/api/events`.
async fn scan(State(st): State<AppState>, Json(req): Json<ScanRequest>) -> Json<Value> {
    let store = st.store.clone();
    let ocr_store = st.store.clone();
    let appearance_store = st.store.clone();
    let object_store = st.store.clone();
    let face_store = st.store.clone();
    let caption_store = st.store.clone();
    let brain_store = st.store.clone();
    let events = st.events.clone();
    let thumbs = st.thumbs.clone();
    let embedder = st.embedder.clone();
    let captioner = st.captioner.clone();
    let ocr = st.ocr.clone();
    let appearance = st.appearance.clone();
    let objects = st.objects.clone();
    let faces = st.faces.clone();
    let root = req.path;

    tokio::spawn(async move {
        let _ = events.send(ServerEvent::ScanStarted { root: root.clone() });
        let ev = events.clone();
        let root_for_task = root.clone();

        let joined = tokio::task::spawn_blocking(move || {
            let indexer = Indexer::new(store.as_ref()).with_thumbnails(thumbs);
            let stats = indexer.scan_with(&root_for_task, |p| {
                let _ = ev.send(progress_to_event(p));
            })?;
            // Embed newly ingested photos for semantic search (best-effort).
            let _ = SemanticIndex::new(embedder.as_ref(), store.as_ref()).index_pending(usize::MAX);
            Ok::<_, tessera_core::Error>(stats)
        })
        .await;

        let final_event = match joined {
            Ok(Ok(stats)) => ServerEvent::ScanComplete {
                imported: stats.imported,
                skipped: stats.skipped,
                failed: stats.failed,
            },
            Ok(Err(e)) => ServerEvent::PhotoFailed {
                path: root.clone(),
                error: e.to_string(),
            },
            Err(e) => ServerEvent::PhotoFailed {
                path: root.clone(),
                error: format!("scan task panicked: {e}"),
            },
        };
        let _ = events.send(final_event);

        // The OCR pass (spec §6 Pass 2) runs right after the scan: it's fast
        // (~250ms/photo on CPU), makes tags/signs/documents searchable, and
        // applies sensitivity auto-tiering before anything else reads the
        // library (best-effort).
        let ev = events.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let pass = OcrIndex::new(ocr.as_ref(), ocr_store.as_ref());
            let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
            if pending == 0 {
                return;
            }
            let _ = ev.send(ServerEvent::OcrStarted { pending });
            let report = pass
                .index_pending_with(usize::MAX, |id, regions| {
                    let text = regions
                        .iter()
                        .map(|r| r.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let _ = ev.send(ServerEvent::PhotoTextFound { id: id.0, text });
                })
                .unwrap_or_default();
            let _ = ev.send(ServerEvent::OcrComplete {
                scanned: report.scanned,
                with_text: report.with_text,
                tiered_sensitive: report.tiered_sensitive,
            });
        })
        .await;

        // The appearance pass (spec §6 Pass 2) runs next: it is pure pixel
        // arithmetic (milliseconds per photo), it reads the OCR facts the
        // previous pass just wrote to tell a document from a landscape, and
        // it finishes the sensitivity auto-tiering story before the slow
        // passes start.
        let ev = events.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let pass = AppearanceIndex::new(appearance.as_ref(), appearance_store.as_ref());
            let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
            if pending == 0 {
                return;
            }
            let _ = ev.send(ServerEvent::AppearanceStarted { pending });
            let report = pass.index_pending(usize::MAX).unwrap_or_default();
            let _ = ev.send(ServerEvent::AppearanceComplete {
                analyzed: report.analyzed,
                screenshots: report.screenshots,
                documents: report.documents,
                tiered_sensitive: report.tiered_sensitive,
            });
        })
        .await;

        // The object pass (spec §6 Pass 2): labels land as searchable tags.
        let ev = events.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let pass = ObjectIndex::new(objects.as_ref(), object_store.as_ref());
            let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
            if pending == 0 {
                return;
            }
            let _ = ev.send(ServerEvent::ObjectsStarted { pending });
            let report = pass.index_pending(usize::MAX).unwrap_or_default();
            let _ = ev.send(ServerEvent::ObjectsComplete {
                scanned: report.scanned,
                tagged: report.tagged,
                labels: report.labels,
            });
        })
        .await;

        // The face pass (spec §6 Pass 2) is OPT-IN and off by default
        // (Design Law 7): it only runs when the owner supplied a detector.
        // Detections cluster into anonymous people, locally, never synced.
        if let Some(detector) = faces {
            let ev = events.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let pass = FaceIndex::new(detector.as_ref(), face_store.as_ref());
                let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
                if pending == 0 {
                    return;
                }
                let _ = ev.send(ServerEvent::FacesStarted { pending });
                let report = pass.index_pending(usize::MAX).unwrap_or_default();
                let _ = ev.send(ServerEvent::FacesComplete {
                    scanned: report.scanned,
                    faces: report.faces,
                    clusters: report.clusters,
                });
            })
            .await;
        }

        // The caption pass (spec §6 Pass 3) runs *after* the scan completes:
        // VLM captioning is slow, so the library becomes browsable first and
        // descriptions trickle in over the event stream (best-effort).
        let ev = events.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let pass = CaptionIndex::new(captioner.as_ref(), caption_store.as_ref());
            let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
            if pending == 0 {
                return;
            }
            let _ = ev.send(ServerEvent::CaptionStarted { pending });
            let captioned = pass
                .index_pending_with(usize::MAX, |id, caption| {
                    let _ = ev.send(ServerEvent::PhotoCaptioned {
                        id: id.0,
                        caption: caption.to_string(),
                    });
                })
                .unwrap_or(0);
            let _ = ev.send(ServerEvent::CaptionComplete {
                captioned: captioned as u64,
            });
        })
        .await;

        // Pass 4: rebuild the brain over the enriched library (best-effort).
        // Idempotent wipe-and-rebuild, so re-running after every scan is safe.
        let ev = events.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(report) = RollupEngine::new(brain_store.as_ref()).run() {
                let _ = ev.send(ServerEvent::BrainUpdated {
                    entities: report.entities,
                    events: report.events,
                    rollups: report.rollups,
                });
            }
        })
        .await;
    });

    Json(json!({ "status": "started" }))
}

fn progress_to_event(p: Progress) -> ServerEvent {
    match p {
        Progress::Imported { id, path } => ServerEvent::PhotoImported { id: id.0, path },
        Progress::Skipped { path } => ServerEvent::PhotoSkipped { path },
        Progress::Failed { path, error } => ServerEvent::PhotoFailed { path, error },
    }
}

/// Server-Sent Events stream of [`ServerEvent`]s.
async fn event_stream(
    State(st): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(st.events.subscribe()).filter_map(|msg| {
        let event = msg.ok()?;
        Some(Ok(Event::default().json_data(event).unwrap_or_else(|_| {
            Event::default().comment("serialization error")
        })))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}
