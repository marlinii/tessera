//! HTTP routes, handlers, and DTOs.

use std::convert::Infallible;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use tower_http::cors::CorsLayer;

use tessera_ai::{RollupEngine, SemanticIndex};
use tessera_core::{
    Album, AlbumId, AlbumStore, AppearanceStore, BrainStore, CaptionStore, EditStore,
    Event as BrainEvent, EventId, FaceStore, InsightStore, NewAlbum, OcrStore, Photo, PhotoId,
    PhotoStore, PolicyStore, RollupScope, SourceStore, TagStore, Timestamp, VaultStore,
};
use tessera_index::{Indexer, Progress};

use crate::events::ServerEvent;
use crate::state::AppState;

/// Build the application router, optionally serving the built GUI at `/`.
///
/// One process, one address: the owner opens the daemon's own URL and the app
/// is there. The API lives under `/api` and `/mcp`, so everything else falls
/// through to the single-page app — including deep links, which is why
/// unknown paths return `index.html` rather than a 404.
pub fn app_with_ui(state: AppState, ui_dir: Option<std::path::PathBuf>) -> Router {
    let router = app(state);
    match ui_dir {
        Some(dir) => {
            let index = dir.join("index.html");
            router.fallback_service(
                tower_http::services::ServeDir::new(dir)
                    .fallback(tower_http::services::ServeFile::new(index)),
            )
        }
        None => router,
    }
}

/// Build the application router (API only).
pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/login", post(crate::login::sign_in))
        .route("/api/logout", post(crate::login::sign_out))
        .route("/api/session", get(session))
        .route("/api/overview", get(overview))
        .route("/api/search", get(search))
        .route("/api/timeline", get(timeline))
        .route("/api/highlights", get(highlights))
        .route("/api/on-this-day", get(on_this_day))
        .route("/api/forgotten-gems", get(forgotten_gems))
        .route("/api/photos/:id/viewed", post(photo_viewed))
        .route("/api/photos/:id/sensitivity", put(set_photo_sensitivity))
        .route("/api/colors", get(colors))
        .route("/api/groups/:group", get(group_photos))
        .route("/api/photos/:id", get(photo_details))
        .route("/api/photos/:id/file", get(photo_file))
        .route("/api/photos/:id/thumb", get(photo_thumb))
        .route("/api/albums", get(list_albums).post(create_album))
        .route("/api/albums/:id", get(get_album))
        .route("/api/albums/:id/photos", post(add_to_album))
        .route("/api/albums/:id/photos/:photo", delete(remove_from_album))
        .route("/api/scan", post(scan))
        .route("/api/enrichment", get(enrichment_status))
        .route("/api/unreadable", get(unreadable_files))
        .route("/api/sources", get(list_sources).post(add_source))
        .route("/api/sources/:path", delete(remove_source))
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
        .route("/api/corrections/:id", delete(undo_correction))
        .route("/api/vaults", get(list_vaults).post(create_vault))
        .route("/api/vaults/lock", post(lock_all_vaults))
        .route(
            "/api/vaults/:id",
            get(get_vault).patch(update_vault).delete(delete_vault),
        )
        .route("/api/vaults/:id/lock", post(lock_vault))
        .route("/api/vaults/:id/unlock", post(unlock_vault))
        .route("/api/vaults/:id/photos", post(add_to_vault))
        .route("/api/vaults/:id/photos/:photo", delete(take_out_of_vault))
        .route("/api/entities", get(list_entities))
        .route("/api/entities/:id", get(get_entity))
        .route("/api/people", get(list_people))
        .route("/api/people/:id", get(get_person))
        .route("/api/people/:id/name", post(name_person))
        .route("/api/people/:a/with/:b", get(people_together))
        .route("/api/circles", get(circles))
        .route("/api/you", get(you))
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
        .route("/api/mcp/tokens", get(agent_tokens).post(issue_agent_token))
        .route("/api/mcp/tokens/:agent", delete(revoke_agent_token))
        .route("/api/mcp/grants", post(set_mcp_grant))
        .route("/api/mcp/grants/:agent/:tool", delete(clear_mcp_grant))
        .route("/api/events", get(event_stream))
        .merge(crate::share_api::routes())
        .merge(crate::phones::routes())
        .merge(crate::stories::routes())
        .merge(crate::faces::routes())
        .merge(crate::security::routes())
        .merge(crate::people::routes())
        .merge(crate::rescue::routes())
        .merge(crate::exports::routes())
        .merge(crate::studio::routes())
        .merge(crate::brains::routes())
        .merge(crate::suggestions::routes())
        .layer(axum::middleware::from_fn(no_store))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::login::guard,
        ))
        .layer(axum::middleware::from_fn(crate::mcp::guard_origin))
        .layer(CorsLayer::permissive().expose_headers(tower_http::cors::Any))
        .with_state(state)
}

/// Keep what the API says out of the browser's cache.
///
/// Its answers name people, list who is in which photo, and — the face
/// crops — show their faces; a browser (or the app's web view) would
/// otherwise keep copies on disk, outside the library, where turning faces
/// off cannot reach them (Design Law 7). Every JSON answer, and every face
/// crop, is marked `no-store`; photos and their thumbnails, which say
/// nothing about who is in them, keep whatever caching their routes set.
async fn no_store(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let face = req.uri().path().starts_with("/api/faces/");
    let mut resp = next.run(req).await;
    let json = resp
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.starts_with("application/json") || t.starts_with("text/event-stream"));
    if face || json {
        resp.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
    }
    resp
}

// ---------------------------------------------------------------------------
// Error handling
// ---------------------------------------------------------------------------

/// A handler error mapped to an HTTP status + JSON body.
enum ApiError {
    NotFound(String),
    BadRequest(String),
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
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
    /// The vault this photo is in, when the owner is looking at an open one.
    #[serde(skip_serializing_if = "Option::is_none")]
    vault: Option<i64>,
    group: Option<String>,
    /// How many frames the burst has in total — not how many are on this page.
    #[serde(skip_serializing_if = "Option::is_none")]
    group_size: Option<usize>,
    /// Whether this is the frame the library would keep out of that burst.
    #[serde(skip_serializing_if = "Option::is_none")]
    group_best: Option<bool>,
    /// Set on a picture the library made rather than took in: `"edited"`,
    /// or `"generated"` when a trained model made any of it (Design Law 8).
    #[serde(skip_serializing_if = "Option::is_none")]
    made: Option<&'static str>,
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
            vault: p.vault.map(|v| v.0),
            group: p.live_photo_pair_id,
            group_size: None,
            group_best: None,
            made: None,
        }
    }
}

/// Tell each summary what burst it belongs to, so a client can show one frame
/// for five shots of the same pole instead of five tiles.
///
/// The size comes from the store rather than from the page, because a burst
/// straddles a page boundary often enough that counting the frames in hand
/// would quietly under-report it. One query per distinct burst, so a page with
/// no bursts costs nothing.
fn resolve_groups(
    store: &(impl PhotoStore + tessera_core::EditStore),
    summaries: &mut [PhotoSummary],
) -> tessera_core::Result<()> {
    // And which of them the library made: a made picture is badged
    // wherever it is listed, never only where someone thinks to look.
    let ids: Vec<PhotoId> = summaries.iter().map(|s| PhotoId(s.id)).collect();
    for (id, generated) in store.made_among(&ids)? {
        for s in summaries.iter_mut().filter(|s| s.id == id.0) {
            s.made = Some(if generated { "generated" } else { "edited" });
        }
    }
    let groups: std::collections::BTreeSet<String> =
        summaries.iter().filter_map(|s| s.group.clone()).collect();
    for group in groups {
        let size = store.photos_in_group(&group)?.len();
        let best = store.best_in_group(&group)?.map(|b| b.0);
        for s in summaries
            .iter_mut()
            .filter(|s| s.group.as_deref() == Some(group.as_str()))
        {
            s.group_size = Some(size);
            s.group_best = Some(Some(s.id) == best);
        }
    }
    Ok(())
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

/// Whether this request is signed in — answered only when it is (see
/// `login`): the app asks before it shows anything.
async fn session() -> Json<Value> {
    Json(json!({ "signed_in": true }))
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok", "service": "tessera-server" }))
}

async fn overview(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let (photos, albums, entities, events, kinds) = blocking(move || {
        Ok((
            // `count_active`, so the number over the timeline is the number
            // of photos in it: a header reading 1,204 above 1,198 tiles is
            // the vault showing through as arithmetic.
            store.count_active()?,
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

#[derive(Deserialize)]
struct DayQuery {
    /// `YYYY-MM-DD`: the viewer's today. Years before it are searched.
    date: String,
    #[serde(default)]
    per_year: Option<usize>,
}

/// Photographs taken on this calendar day in earlier years (spec §10.4),
/// grouped by year, newest first. The date comes from the screen, because
/// "today" is the viewer's today, not the daemon's UTC one.
async fn on_this_day(
    State(st): State<AppState>,
    Query(query): Query<DayQuery>,
) -> Result<Json<Value>, ApiError> {
    let mut parts = query.date.splitn(3, '-').map(str::parse::<i64>);
    let (Some(Ok(year)), Some(Ok(month)), Some(Ok(day))) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(ApiError::BadRequest("date should be YYYY-MM-DD".into()));
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(ApiError::BadRequest("date should be YYYY-MM-DD".into()));
    }
    let per_year = query.per_year.unwrap_or(12).clamp(1, 60);
    let store = st.store.clone();
    let years = blocking(move || {
        let mut years: Vec<(i32, Vec<PhotoSummary>)> = Vec::new();
        for (y, id) in store.on_this_day(month as u32, day as u32, year as i32, per_year)? {
            let Some(p) = store.get_photo(id)? else {
                continue;
            };
            match years.last_mut() {
                Some((last, list)) if *last == y => list.push(PhotoSummary::from(p)),
                _ => years.push((y, vec![PhotoSummary::from(p)])),
            }
        }
        let mut out = Vec::new();
        for (y, mut photos) in years {
            resolve_groups(&*store, &mut photos)?;
            out.push(json!({ "year": y, "photos": photos }));
        }
        Ok(out)
    })
    .await?;
    Ok(Json(json!({ "years": years })))
}

#[derive(Deserialize)]
struct GemQuery {
    /// `YYYY-MM-DD`: the viewer's today. Gems were taken a year before it.
    date: String,
    #[serde(default)]
    limit: Option<usize>,
}

/// Forgotten gems (spec §10.4): good photographs from more than a year ago
/// the owner has never opened here, memories first — each with what makes
/// it one.
async fn forgotten_gems(
    State(st): State<AppState>,
    Query(query): Query<GemQuery>,
) -> Result<Json<Value>, ApiError> {
    let (year, month, day) = tessera_mcp::tools::which_day(Some(&query.date))
        .map_err(|_| ApiError::BadRequest("date should be YYYY-MM-DD".into()))?;
    let limit = query.limit.unwrap_or(12).clamp(1, 60);
    let store = st.store.clone();
    let gems = blocking(move || {
        let mut out = Vec::new();
        for gem in
            store.forgotten_gems(tessera_mcp::tools::a_year_before(year, month, day), limit)?
        {
            let Some(p) = store.get_visible_photo(gem.photo)? else {
                continue;
            };
            out.push(json!({
                "photo": PhotoSummary::from(p),
                "occasion": gem.occasion,
                "people": gem.people,
            }));
        }
        Ok(out)
    })
    .await?;
    Ok(Json(json!({ "gems": gems })))
}

#[derive(Deserialize)]
struct SetSensitivity {
    /// `public-ish`, `personal` or `sensitive`. A vault is its own thing.
    tier: String,
}

/// The owner's word on a photo's tier (spec §9.1: automatic, overridable).
/// A correction, so it is undone from the Corrections screen; and kept, so
/// no pass marks sensitive what the owner said is not.
async fn set_photo_sensitivity(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<SetSensitivity>,
) -> Result<Json<Value>, ApiError> {
    let tier = tessera_core::SensitivityTier::parse(req.tier.trim())
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    if tier == tessera_core::SensitivityTier::Vaulted {
        return Err(ApiError::BadRequest(
            "a vault is chosen on the Vaults screen, not as a tier".into(),
        ));
    }
    let store = st.store.clone();
    let changed = blocking(move || {
        let Some(photo) = store.get_photo(PhotoId(id))? else {
            return Ok(None);
        };
        if photo.vault.is_some() || photo.sensitivity_tier == tessera_core::SensitivityTier::Vaulted
        {
            return Ok(Some(Err(())));
        }
        let before = photo.sensitivity_tier;
        if before != tier {
            store.set_sensitivity(photo.id, tier)?;
        }
        store.record_correction(
            &tessera_core::sensitivity_target(photo.id),
            Some(&json!({ "tier": before.as_str() }).to_string()),
            Some(&json!({ "tier": tier.as_str() }).to_string()),
            Some("owner"),
        )?;
        Ok(Some(Ok(before != tier)))
    })
    .await?;
    match changed {
        None => Err(ApiError::NotFound(format!("photo {id}"))),
        Some(Err(())) => Err(ApiError::BadRequest(
            "a photo in a vault keeps the vault's rules".into(),
        )),
        Some(Ok(changed)) => {
            // What a share holds may have just changed.
            if changed {
                st.relay.nudge();
            }
            Ok(Json(json!({ "tier": req.tier.trim(), "changed": changed })))
        }
    }
}

/// The owner opened a photo: it is no longer forgotten.
async fn photo_viewed(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let seen = blocking(move || {
        if store.get_visible_photo(PhotoId(id))?.is_none() {
            return Ok(false);
        }
        store.record_view(PhotoId(id), tessera_core::Timestamp::now())?;
        Ok(true)
    })
    .await?;
    if !seen {
        return Err(ApiError::NotFound(format!("photo {id}")));
    }
    Ok(Json(json!({ "viewed": id })))
}

/// Every frame of one burst, in capture order, with the keeper marked.
///
/// The timeline shows a burst as a single tile; this is what it opens into.
/// Nothing was hidden — the frames were always there, and this is the route
/// back to them.
async fn group_photos(
    State(st): State<AppState>,
    Path(group): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let out = blocking(move || {
        let mut v = Vec::new();
        for id in store.photos_in_group(&group)? {
            if let Some(p) = store.get_photo(id)? {
                v.push(PhotoSummary::from(p));
            }
        }
        resolve_groups(&*store, &mut v)?;
        Ok(v)
    })
    .await?;
    if out.is_empty() {
        return Err(ApiError::NotFound("burst".to_string()));
    }
    Ok(Json(json!({ "photos": out })))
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
    let embedder = st.embedder.get();
    let words = st.words.get();
    let limit = query.limit.unwrap_or(50).min(500);
    let semantic = query.mode.as_deref() == Some("semantic");
    if semantic && embedder.is_none() && words.is_none() {
        return Err(ApiError::BadRequest(
            "Search by meaning needs a brain — add one on the Brains screen. Searching by words \
             works without one."
                .into(),
        ));
    }
    let out = blocking(move || {
        let ids = if let (true, Some(embedder)) = (semantic, embedder) {
            SemanticIndex::new(embedder.as_ref(), store.as_ref()).search(&query.q, limit)?
        } else if let (true, Some(words)) = (semantic, words) {
            // No picture model: over what the library knows of each photo.
            tessera_ai::WordsIndex::new(words.as_ref(), store.as_ref()).search(&query.q, limit)?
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
    /// Keyset cursor: the `sort_key` of the last photo of the previous page.
    #[serde(default)]
    before_ts: Option<i64>,
    /// Keyset cursor: that photo's id, to break ties inside a burst.
    #[serde(default)]
    before_id: Option<i64>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn timeline(
    State(st): State<AppState>,
    Query(query): Query<TimelineQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(200).min(2000);
    let cursor = match (query.before_ts, query.before_id) {
        (Some(ts), Some(id)) => Some((Timestamp(ts), PhotoId(id))),
        _ => None,
    };
    let (summaries, next, total) = blocking(move || {
        let page = store.timeline_page(cursor, limit)?;
        // The cursor for the next page travels with this one, so a client
        // never has to know how the ordering works. A short page is the end of
        // the timeline: offering a cursor there just makes clients chase an
        // empty read.
        let next = (page.len() == limit)
            .then(|| page.last())
            .flatten()
            .map(|p| json!({ "before_ts": p.sort_key().0, "before_id": p.id.0 }));
        let mut summaries: Vec<PhotoSummary> = page.into_iter().map(PhotoSummary::from).collect();
        resolve_groups(&*store, &mut summaries)?;
        Ok((summaries, next, store.count_active()?))
    })
    .await?;

    Ok(Json(json!({
        "photos": summaries,
        "next": next,
        "total": total,
    })))
}

/// One photo's facts, gathered in a single blocking hop.
struct Details {
    photo: Photo,
    location: Option<tessera_core::Location>,
    exif: Vec<tessera_core::ExifEntry>,
    captions: Vec<tessera_core::Caption>,
    ocr: Vec<tessera_core::OcrRegion>,
    tags: Vec<tessera_core::Tag>,
    appearance: Option<tessera_core::Appearance>,
    derived_from: Option<tessera_core::Derivation>,
    /// Every time this photo was sent off this computer to a brain.
    sent: Vec<tessera_core::Sent>,
    group: Option<Burst>,
    /// What the library thinks this photo is a photo of.
    entities: Vec<tessera_core::Entity>,
}

/// The burst or Live Photo a frame belongs to, and which frame is the keeper
/// (spec §6 Pass 1 quality).
#[derive(Serialize)]
struct Burst {
    id: String,
    size: usize,
    best_id: Option<i64>,
}

async fn photo_details(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let detail = blocking(move || {
        let pid = PhotoId(id);
        // `get_visible_photo`, not `get_photo`: everything below is what the
        // library *learned* about this photo — where it was, what text is in
        // it, what it was described as. Serving that for a photo the owner
        // has sealed away, while refusing its pixels, was the vault hiding
        // the picture and not the facts.
        let Some(photo) = store.get_visible_photo(pid)? else {
            return Ok(None);
        };
        // What this photo is one frame of, if it is one of several.
        let group = match photo.live_photo_pair_id.as_deref() {
            Some(group) => Some(Burst {
                id: group.to_string(),
                size: store.photos_in_group(group)?.len(),
                best_id: store.best_in_group(group)?.map(|b| b.0),
            }),
            None => None,
        };
        Ok(Some(Details {
            entities: store.photo_entities(pid)?,
            location: store.get_location(pid)?,
            exif: store.list_exif(pid)?,
            captions: store.captions_for(pid)?,
            ocr: store.ocr_for(pid)?,
            tags: store.tags_for(pid)?,
            appearance: store.appearance_for(pid)?,
            derived_from: store.derivation_of(pid)?,
            sent: tessera_core::AiBrainStore::sends_of(store.as_ref(), pid)?,
            group,
            photo,
        }))
    })
    .await?;

    let Some(d) = detail else {
        return Err(ApiError::NotFound(format!("photo {id}")));
    };
    let quality = d.photo.quality;
    Ok(Json(json!({
        "photo": PhotoSummary::from(d.photo),
        "quality": quality,
        "entities": d.entities
            .into_iter()
            .map(|e| json!({ "id": e.id.0, "kind": e.kind.as_str(), "label": e.label }))
            .collect::<Vec<_>>(),
        "location": d.location,
        "exif": d.exif,
        "captions": d.captions
            .into_iter()
            .map(|c| json!({ "model": c.model, "pass_version": c.pass_version, "text": c.text }))
            .collect::<Vec<_>>(),
        "ocr": d.ocr
            .into_iter()
            .map(|r| json!({ "text": r.text, "confidence": r.confidence }))
            .collect::<Vec<_>>(),
        "tags": d.tags,
        "appearance": d.appearance,
        "derived_from": d.derived_from,
        "sent": d.sent,
        "group": d.group,
    })))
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
    let bytes = tokio::task::spawn_blocking(move || tessera_core::sealed::read(&path))
        .await
        .map_err(|e| ApiError::Internal(format!("task join error: {e}")))?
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
        Some(p) if st.store.can_see(&p).unwrap_or(false) => p,
        _ => return Err(ApiError::NotFound(format!("photo {id}"))),
    };
    let path = photo.file_path.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        tessera_core::sealed::read(std::path::Path::new(&path))
    })
    .await
    .map_err(|e| ApiError::Internal(format!("task join error: {e}")))?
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
        if !st.store.can_see(&photo).unwrap_or(false) {
            return Ok(None);
        }
        let original = std::path::Path::new(&photo.file_path);
        let result = match thumbs.jpeg_from_file(&photo.content_hash, original) {
            Ok(thumb) => (thumb, "image/jpeg".to_string()),
            Err(_) => (tessera_core::sealed::read(original)?, photo.mime),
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
            .filter(|p| store.can_see(p).unwrap_or(false))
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
// Entities (spec §6 Pass 4): the things the library learned it has photos of
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct EntityQuery {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Everything the library knows it has photos of, most-photographed first.
///
/// Agents have been able to ask this since the brain existed (`find_entity`);
/// until now the owner could not. An entity with no visible photos is left
/// out: it is a thing the library cannot show, and listing it would be a
/// promise it cannot keep.
async fn list_entities(
    State(st): State<AppState>,
    Query(query): Query<EntityQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(200).min(2000);
    let needle = query
        .q
        .map(|q| q.trim().to_string())
        .filter(|q| !q.is_empty());
    let kind = query.kind.as_deref().and_then(entity_kind);
    let out = blocking(move || {
        let rows = store.entity_photo_counts(kind, needle.as_deref(), limit)?;
        Ok(rows
            .into_iter()
            .map(|t| {
                json!({
                    "id": t.entity.id.0,
                    "kind": t.entity.kind.as_str(),
                    "label": t.entity.label,
                    "photos": t.photos,
                    // Where and when it was last seen: what a list of four
                    // hundred poles needs to be anything but four hundred
                    // rows that look alike.
                    "last_seen": t.last_seen.map(|t| t.0),
                    "place": t.place,
                })
            })
            .collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(json!({ "entities": out })))
}

/// One thing, and every photo of it.
async fn get_entity(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let entity_id = tessera_core::EntityId(id);
    let out = blocking(move || {
        let Some(entity) = store
            .list_entities(None)?
            .into_iter()
            .find(|e| e.id == entity_id)
        else {
            return Ok(None);
        };
        let mut photos = Vec::new();
        for photo_id in store.entity_photos(entity_id)? {
            match store.get_photo(photo_id)? {
                // The vault is invisible, here as everywhere (Design Law 6).
                Some(p) if store.can_see(&p).unwrap_or(false) => photos.push(PhotoSummary::from(p)),
                _ => {}
            }
        }
        resolve_groups(&*store, &mut photos)?;
        Ok(Some((entity, photos)))
    })
    .await?;
    match out {
        None => Err(ApiError::NotFound(format!("entity {id}"))),
        Some((entity, photos)) => Ok(Json(json!({
            "entity": {
                "id": entity.id.0,
                "kind": entity.kind.as_str(),
                "label": entity.label,
            },
            "photos": photos,
        }))),
    }
}

/// Parse a `kind=` filter, ignoring one that names no kind.
fn entity_kind(name: &str) -> Option<tessera_core::EntityKind> {
    use tessera_core::EntityKind::*;
    match name {
        "person" => Some(Person),
        "pet" => Some(Pet),
        "vehicle" => Some(Vehicle),
        "place" => Some(Place),
        "object" => Some(Object),
        "org" => Some(Org),
        _ => None,
    }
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
        // The paired hubs the owner said are theirs, while faces are on.
        let mut hubs = Vec::new();
        if tessera_core::faces_on(store.as_ref())? {
            for anchor in store.peer_anchors()? {
                if anchor.person.as_ref().is_some_and(|p| p.cluster_id == id) {
                    if let Some(peer) =
                        tessera_core::ShareStore::get_peer(store.as_ref(), anchor.peer)?
                    {
                        if !peer.endpoint.starts_with("unpaired:") {
                            hubs.push(json!({ "id": peer.id.0, "name": peer.name }));
                        }
                    }
                }
            }
        }
        Ok(Some((person, store.person_photos(id)?, hubs)))
    })
    .await?;
    match out {
        None => Err(ApiError::NotFound(format!("person {id}"))),
        Some((person, photos, hubs)) => Ok(Json(json!({
            "person": person,
            "photo_ids": photos.into_iter().map(|p| p.0).collect::<Vec<_>>(),
            "hubs": hubs,
        }))),
    }
}

#[derive(Deserialize)]
struct CirclesQuery {
    limit: Option<usize>,
    min_photos: Option<u64>,
}

/// The circles (spec §10.3): people, who appears with whom, and both year by
/// year for the time scrubber. The owner's own screen only — like the rest of
/// the face layer, nothing here is shared or offered to an agent.
///
/// Across hubs ("federated mode extends the graph across linked hubs"): the
/// paired hubs, each with the person the owner said it is, and the spaces
/// that join them. Drawn from what this hub already knows — nothing is asked
/// of another hub, and no one's people cross the wire (Design Law 7). Whose
/// a hub is comes from the face layer, so it is here only while faces are on.
async fn circles(
    State(st): State<AppState>,
    Query(query): Query<CirclesQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(40).clamp(1, 200);
    let min_photos = query.min_photos.unwrap_or(2);
    let out = blocking(move || {
        use tessera_core::ShareStore;
        let circles = store.circles(limit, min_photos)?;
        let anchors = if tessera_core::faces_on(store.as_ref())? {
            store.peer_anchors()?
        } else {
            Vec::new()
        };
        let shares: Vec<_> = store
            .list_shares()?
            .into_iter()
            .filter(|s| s.revoked_at.is_none())
            .collect();
        let mut spaces = Vec::new();
        for space in store.list_spaces()? {
            let mut members: Vec<i64> = shares
                .iter()
                .filter(|s| s.space == Some(space.id))
                .map(|s| s.peer.0)
                .collect();
            members.sort_unstable();
            members.dedup();
            if members.is_empty() {
                continue;
            }
            let name = store.get_album(space.album)?.map(|a| a.name);
            spaces.push(json!({ "id": space.id.0, "name": name, "members": members }));
        }
        let mut hubs = Vec::new();
        for peer in store.list_peers()? {
            if peer.endpoint.starts_with("unpaired:") {
                continue;
            }
            let mut hub = json!({
                "id": peer.id.0,
                "name": peer.name,
                "paired_at": peer.paired_at.0,
                "shares": shares.iter().filter(|s| s.peer == peer.id).count(),
            });
            // Absent: not said. Null: the owner said it is no one here.
            if let Some(a) = anchors.iter().find(|a| a.peer == peer.id) {
                hub["person"] = json!(a.person.as_ref().map(|p| p.cluster_id));
            }
            hubs.push(hub);
        }
        Ok((circles, hubs, spaces))
    })
    .await?;
    let (circles, hubs, spaces) = out;
    let mut v = json!(circles);
    v["hubs"] = json!(hubs);
    v["spaces"] = json!(spaces);
    Ok(Json(v))
}

/// The "you" dashboard (spec §10.6): photos a month, the places returned to,
/// the cameras carried, where the owner has been — and, from the opt-in face
/// layer, who they photograph most. Counts only, for the owner's own screen.
async fn you(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let (stats, people) = blocking(move || {
        let stats = store.you_stats(10)?;
        let mut people = store.list_people()?;
        people.truncate(8);
        Ok((stats, people))
    })
    .await?;
    let mut out = json!(stats);
    out["people"] = json!(people);
    Ok(Json(out))
}

/// Clicking a tie: the photos with both people in them.
async fn people_together(
    State(st): State<AppState>,
    Path((a, b)): Path<(i64, i64)>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let photos = blocking(move || store.photos_together(a, b)).await?;
    Ok(Json(json!({
        "photo_ids": photos.into_iter().map(|p| p.0).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct NamePerson {
    name: String,
    /// When someone else already has this name: `true`, they are the same
    /// person — merge; `false`, two people of one name. Absent, the owner
    /// is asked, because guessing either way files someone wrongly.
    #[serde(default)]
    merge: Option<bool>,
}

/// One-tap labeling: the anonymous cluster gets a name (local-only). The
/// label is also recorded as a correction — user signal for Design Law 10.
async fn name_person(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<NamePerson>,
) -> Result<Json<Value>, ApiError> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("a name cannot be empty".into()));
    }
    let store = st.store.clone();
    let out = blocking(move || {
        let people = store.list_people()?;
        let Some(this) = people.iter().find(|p| p.cluster_id == id) else {
            return Ok(None);
        };
        let before = this.display_name.clone();
        let other = store.person_named(&name, id)?;
        match (other, req.merge) {
            // Someone already has this name, and nobody has said whether
            // that is the same person. Ask; change nothing.
            (Some(other), None) => {
                let theirs = people.iter().find(|p| p.cluster_id == other);
                Ok(Some(json!({
                    "status": "same_name",
                    "other": {
                        "cluster_id": other,
                        "name": theirs.and_then(|p| p.display_name.clone()),
                        "photos": theirs.map(|p| p.photos),
                    },
                })))
            }
            // The same person: fold this one into them. A share that named
            // either now names both; the record keeps what moved.
            (Some(other), Some(true)) => {
                let merged = store.merge_people(id, other)?;
                store.record_correction(
                    &format!("person:{id}"),
                    before.map(|n| json!({ "name": n }).to_string()).as_deref(),
                    Some(
                        &json!({
                            "name": name,
                            "merged_into": other,
                            "faces": merged.faces,
                            "keys": merged.keys,
                        })
                        .to_string(),
                    ),
                    Some("owner"),
                )?;
                Ok(Some(json!({ "status": "merged", "into": other })))
            }
            // Two people, one name — or nobody else has it.
            _ => {
                store.name_person(id, &name)?;
                store.record_correction(
                    &format!("person:{id}"),
                    before.map(|n| json!({ "name": n }).to_string()).as_deref(),
                    Some(&json!({ "name": name }).to_string()),
                    Some("owner"),
                )?;
                Ok(Some(json!({ "status": "ok" })))
            }
        }
    })
    .await?;
    match out {
        None => Err(ApiError::NotFound(format!("person {id}"))),
        Some(v) => {
            st.relay.nudge();
            Ok(Json(v))
        }
    }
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
    // These are recorded by the routes that make them, which also do what
    // they say; written here, their undo would act on something nobody
    // asked for (see `OWNER_ONLY_CORRECTIONS`).
    if tessera_core::owner_only_correction(&req.target) {
        return Err(ApiError::BadRequest(format!(
            "{} is recorded by the screen that makes it, not here",
            req.target
        )));
    }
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

/// Take back a correction, then rebuild so the library forgets it at once.
///
/// The corrections are folded from scratch on every rebuild, so removing one
/// leaves exactly what the library would have believed without it — the
/// reading it made for itself. That is what makes this an undo rather than a
/// second correction arguing with the first.
///
/// Owner-only, deliberately: agents reach corrections through
/// `record_correction` and have no way to withdraw one, theirs or anyone
/// else's (spec §8, "agents propose; you decide").
async fn undo_correction(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let (gone, report) = blocking(move || {
        // Naming a face is the one correction that also writes outside the
        // corrections table, so undoing it has to put the label right too.
        // Everything else the owner can say is derived by the fold below and
        // returns on its own.
        let naming = store
            .corrections_for("person:")?
            .into_iter()
            .find(|c| c.id == id);
        let cluster = naming
            .as_ref()
            .and_then(|c| c.target.strip_prefix("person:")?.parse::<i64>().ok());
        // The face layer's other corrections — confirming faces, and "not
        // them" — are undone by putting the faces back as they were.
        let confirming = store
            .corrections_for("faces:")?
            .into_iter()
            .find(|c| c.id == id);
        let rejecting = store
            .corrections_for("face:")?
            .into_iter()
            .find(|c| c.id == id);
        // A rescue: offered again, and what was kept goes to the trash.
        let rescuing = store
            .corrections_for("rescue:")?
            .into_iter()
            .find(|c| c.id == id);
        // A tier the owner set: back to the tier before it.
        let tiering = store
            .corrections_for("sensitivity:")?
            .into_iter()
            .find(|c| c.id == id);
        // A suggestion answered yes: its photos leave the album it made.
        let suggested = store
            .corrections_for(tessera_core::suggest::ANSWER)?
            .into_iter()
            .find(|c| c.id == id);
        if !store.delete_correction(id)? {
            return Ok((false, Default::default()));
        }
        if let Some(cluster) = cluster {
            // A merge: the faces and keys that moved go back first, so the
            // name settles on a cluster that has its faces again.
            let after: Value = naming
                .as_ref()
                .and_then(|c| serde_json::from_str(c.after_json.as_deref()?).ok())
                .unwrap_or(Value::Null);
            if let Some(into) = after["merged_into"].as_i64() {
                let merged: tessera_core::Merged =
                    serde_json::from_value(after.clone()).unwrap_or_default();
                store.unmerge_people(&merged, into, cluster)?;
            }
            settle_person_name(store.as_ref(), cluster)?;
        }
        if let Some(c) = confirming {
            let after: Value = c
                .after_json
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok())
                .unwrap_or(Value::Null);
            let faces: Vec<tessera_core::FaceId> = after["confirmed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .map(tessera_core::FaceId)
                .collect();
            store.unconfirm_faces(&faces)?;
        }
        if let Some(c) = rejecting {
            let before: Value = c
                .before_json
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok())
                .unwrap_or(Value::Null);
            let face = c
                .target
                .strip_prefix("face:")
                .and_then(|f| f.parse::<i64>().ok());
            if let (Some(face), Some(back)) = (face, before["cluster"].as_i64()) {
                let confirmed = before["confirmed"].as_bool().unwrap_or(false);
                // The face may be gone since — faces turned off; then
                // there is nothing to put back.
                if store.get_face(tessera_core::FaceId(face))?.is_some() {
                    store.move_face(tessera_core::FaceId(face), Some(back), confirmed)?;
                }
            }
        }
        if let Some(c) = rescuing {
            crate::rescue::undo(store.as_ref(), &c.target, c.after_json.as_deref())?;
        }
        if let Some(c) = suggested {
            tessera_core::suggest::undo(store.as_ref(), c.after_json.as_deref())?;
        }
        if let Some(c) = tiering {
            undo_sensitivity(store.as_ref(), &c)?;
        }
        Ok((true, RollupEngine::new(store.as_ref()).run()?))
    })
    .await?;
    if !gone {
        return Err(ApiError::NotFound("correction".to_string()));
    }
    // Undoing a confirmation or a merge can change what a share by person
    // holds.
    st.relay.nudge();
    let _ = st.events.send(ServerEvent::BrainUpdated {
        entities: report.entities,
        events: report.events,
        rollups: report.rollups,
    });
    Ok(Json(json!({
        "status": "undone",
        "entities": report.entities,
        "events": report.events,
        "rollups": report.rollups,
    })))
}

/// Put a photo's tier back to what it was before the undone word — unless a
/// later word of the owner's on it still stands, which then holds.
fn undo_sensitivity<S: PhotoStore + BrainStore>(
    store: &S,
    undone: &tessera_core::Correction,
) -> tessera_core::Result<()> {
    let Some(photo) = undone
        .target
        .strip_prefix("sensitivity:")
        .and_then(|p| p.parse::<i64>().ok())
        .map(PhotoId)
    else {
        return Ok(());
    };
    let tier_of = |json: Option<&str>| {
        json.and_then(|j| serde_json::from_str::<Value>(j).ok())
            .and_then(|v| v["tier"].as_str().map(str::to_string))
            .and_then(|t| tessera_core::SensitivityTier::parse(&t).ok())
    };
    let target = tessera_core::sensitivity_target(photo);
    let later = store
        .corrections_for(&target)?
        .into_iter()
        .rfind(|c| c.target == target);
    let tier = match later {
        Some(c) => tier_of(c.after_json.as_deref()),
        None => tier_of(undone.before_json.as_deref()),
    };
    match (tier, store.get_photo(photo)?) {
        (Some(tier), Some(p))
            if p.vault.is_none() && tier != tessera_core::SensitivityTier::Vaulted =>
        {
            store.set_sensitivity(photo, tier)
        }
        _ => Ok(()),
    }
}

/// Put a cluster's label back to what its remaining corrections say.
///
/// Not the undone correction's `before`: that is only right when the undone
/// one was the latest. Named A, then B, then C — taking back the B leaves C
/// standing, and restoring its `before` would have put A over it. So the
/// label is the last name still on record, and a cluster with none left is
/// anonymous again, which is what it was before anyone named it.
fn settle_person_name<S: FaceStore + BrainStore>(
    store: &S,
    cluster: i64,
) -> tessera_core::Result<()> {
    let target = format!("person:{cluster}");
    let latest = store
        .corrections_for(&target)?
        .into_iter()
        // A prefix: `person:1` also finds `person:12`.
        .filter(|c| c.target == target)
        .filter_map(|c| {
            let after = serde_json::from_str::<Value>(c.after_json.as_deref()?).ok()?;
            Some(after["name"].as_str()?.to_string())
        })
        .next_back();
    match latest {
        Some(name) => store.name_person(cluster, &name),
        None => store.unname_person(cluster),
    }
}

// ---------------------------------------------------------------------------
// Vaults (spec §9.1): the parts of the library the owner has put away
// ---------------------------------------------------------------------------

/// A vault as the owner's control surface sees it.
///
/// The list is visible whether or not a vault is open — the owner has to be
/// able to find one to unlock it — and so is how much it holds, because that
/// is the number they need before answering what should become of it. What a
/// sealed vault never gives up is what is *in* it.
fn vault_dto(st: &AppState, v: &tessera_core::Vault) -> tessera_core::Result<Value> {
    Ok(json!({
        "id": v.id.0,
        "name": v.name,
        "created_at": v.created_at.0,
        "unlocked": v.unlocked,
        "relock_on_restart": v.relock_on_restart,
        "photos": st.store.vault_photo_count(v.id)?,
        "shared_with": vault_shares(st, v.id)?,
    }))
}

/// The live shares that reach into a vault, and with whom. A vault is
/// shared on the Sharing screen like anything else; this is where the owner
/// sees it from the vault's side.
fn vault_shares(st: &AppState, vault: tessera_core::VaultId) -> tessera_core::Result<Vec<Value>> {
    use tessera_core::ShareStore;
    let mut out = Vec::new();
    for share in st.store.list_shares()? {
        if share.revoked_at.is_some() || !share.scope.include.iter().any(|s| s.vault == Some(vault))
        {
            continue;
        }
        let peer = st.store.get_peer(share.peer)?;
        out.push(json!({
            "share": share.id.0,
            "name": share.name,
            "peer": peer.map(|p| p.name),
            "shared_at": share.created_at.0,
        }));
    }
    Ok(out)
}

async fn list_vaults(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let out = blocking(move || {
        let mut out = Vec::new();
        for v in st.store.list_vaults()? {
            out.push(vault_dto(&st, &v)?);
        }
        Ok::<_, tessera_core::Error>(out)
    })
    .await?;
    Ok(Json(json!({ "vaults": out })))
}

#[derive(Deserialize)]
struct NewVault {
    name: String,
}

async fn create_vault(
    State(st): State<AppState>,
    Json(req): Json<NewVault>,
) -> Result<Json<Value>, ApiError> {
    let id = blocking(move || st.store.create_vault(&req.name)).await?;
    Ok(Json(json!({ "id": id.0 })))
}

/// One vault, and what is in it — the photos only while it is open.
async fn get_vault(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let vid = tessera_core::VaultId(id);
    let out = blocking(move || {
        let Some(vault) = st.store.get_vault(vid)? else {
            return Ok(None);
        };
        let mut photos = Vec::new();
        if vault.unlocked {
            for pid in st.store.vault_photos(vid)? {
                if let Some(p) = st.store.get_photo(pid)? {
                    photos.push(PhotoSummary::from(p));
                }
            }
            resolve_groups(&*st.store, &mut photos)?;
        }
        Ok(Some((vault_dto(&st, &vault)?, photos)))
    })
    .await?;
    match out {
        None => Err(ApiError::NotFound(format!("vault {id}"))),
        Some((vault, photos)) => Ok(Json(json!({ "vault": vault, "photos": photos }))),
    }
}

#[derive(Deserialize)]
struct VaultEdit {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    relock_on_restart: Option<bool>,
}

async fn update_vault(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<VaultEdit>,
) -> Result<Json<Value>, ApiError> {
    let vid = tessera_core::VaultId(id);
    let found = blocking(move || {
        let mut found = st.store.get_vault(vid)?.is_some();
        if let Some(name) = req.name.as_deref() {
            found &= st.store.rename_vault(vid, name)?;
        }
        if let Some(relock) = req.relock_on_restart {
            found &= st.store.set_relock_on_restart(vid, relock)?;
        }
        Ok(found)
    })
    .await?;
    if !found {
        return Err(ApiError::NotFound(format!("vault {id}")));
    }
    Ok(Json(json!({ "status": "ok" })))
}

#[derive(Deserialize)]
struct DeleteVault {
    /// What becomes of the photos: `release`, `move_to`, or `forget`.
    contents: String,
    /// The vault to move them into, for `move_to`.
    #[serde(default)]
    to: Option<i64>,
}

/// Delete a vault, having been told what becomes of what is inside it.
///
/// The disposition is required and has no default. Deleting a container the
/// owner filled on purpose is not a question the library gets to answer for
/// them: one reading puts private photos back in the timeline and another
/// drops them out of the library, and both are fair readings of the same
/// button. So the button does not exist until they have said which.
async fn delete_vault(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Query(req): Query<DeleteVault>,
) -> Result<Json<Value>, ApiError> {
    let vid = tessera_core::VaultId(id);
    let contents = match (req.contents.as_str(), req.to) {
        ("release", _) => tessera_core::VaultContents::Release,
        ("forget", _) => tessera_core::VaultContents::Forget,
        ("move_to", Some(to)) => tessera_core::VaultContents::MoveTo {
            vault: tessera_core::VaultId(to),
        },
        ("move_to", None) => return Err(ApiError::NotFound("a vault to move them to".into())),
        (other, _) => {
            return Err(ApiError::NotFound(format!(
                "“{other}” is not release, move_to or forget"
            )))
        }
    };
    let out = blocking(move || {
        if st.store.get_vault(vid)?.is_none() {
            return Ok(None);
        }
        Ok(Some(st.store.delete_vault(vid, contents)?))
    })
    .await?;
    match out {
        None => Err(ApiError::NotFound(format!("vault {id}"))),
        Some(photos) => Ok(Json(json!({ "status": "deleted", "photos": photos }))),
    }
}

async fn unlock_vault(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let vid = tessera_core::VaultId(id);
    let ok = blocking(move || st.store.unlock_vault(vid)).await?;
    if !ok {
        return Err(ApiError::NotFound(format!("vault {id}")));
    }
    Ok(Json(json!({ "status": "unlocked" })))
}

async fn lock_vault(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    let vid = tessera_core::VaultId(id);
    let ok = blocking(move || st.store.lock_vault(vid)).await?;
    if !ok {
        return Err(ApiError::NotFound(format!("vault {id}")));
    }
    Ok(Json(json!({ "status": "locked" })))
}

/// Seal everything — the one button for "I am done looking".
async fn lock_all_vaults(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    blocking(move || st.store.lock_all_vaults()).await?;
    Ok(Json(json!({ "status": "locked" })))
}

#[derive(Deserialize)]
struct VaultPhoto {
    photo_id: i64,
}

async fn add_to_vault(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<VaultPhoto>,
) -> Result<Json<Value>, ApiError> {
    let vid = tessera_core::VaultId(id);
    blocking(move || st.store.put_in_vault(PhotoId(req.photo_id), Some(vid))).await?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn take_out_of_vault(
    State(st): State<AppState>,
    Path((_id, photo)): Path<(i64, i64)>,
) -> Result<Json<Value>, ApiError> {
    blocking(move || st.store.put_in_vault(PhotoId(photo), None)).await?;
    Ok(Json(json!({ "status": "ok" })))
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

/// The agents with a sign-in of their own for MCP over HTTP, and since when
/// — never the tokens, which are kept only as hashes.
async fn agent_tokens(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let tokens = blocking(move || store.agent_tokens()).await?;
    let out: Vec<Value> = tokens
        .into_iter()
        .map(|(agent, _, at)| json!({ "agent": agent, "created_at": at.0 }))
        .collect();
    Ok(Json(json!({ "tokens": out })))
}

#[derive(Deserialize)]
struct NewAgentToken {
    agent: String,
}

/// Give an agent its own sign-in: a token that makes a harness *that*
/// agent, whatever it calls itself, and reaches `/mcp` only. Shown once,
/// here; kept only as a hash. Issuing again replaces the old one.
async fn issue_agent_token(
    State(st): State<AppState>,
    Json(req): Json<NewAgentToken>,
) -> Result<Json<Value>, ApiError> {
    let agent = req.agent.trim().to_string();
    let named = !agent.is_empty()
        && agent.len() <= 64
        && agent
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !named {
        return Err(ApiError::BadRequest(
            "an agent's name is up to 64 letters, digits, '-', '_' or '.'".into(),
        ));
    }
    let Some(login) = st.login.clone() else {
        return Err(ApiError::BadRequest(
            "this daemon has no login to sign agents in with".into(),
        ));
    };
    let (token, hash) = login
        .issue_agent(&agent)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let store = st.store.clone();
    let name = agent.clone();
    blocking(move || store.issue_agent_token(&name, &hash)).await?;
    Ok(Json(json!({ "agent": agent, "token": token.as_str() })))
}

/// Take an agent's sign-in away; it is refused from its next request.
async fn revoke_agent_token(
    State(st): State<AppState>,
    Path(agent): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if let Some(login) = &st.login {
        login.revoke_agent(&agent);
    }
    let store = st.store.clone();
    let gone = blocking(move || store.revoke_agent_token(&agent)).await?;
    Ok(Json(json!({ "revoked": gone })))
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

/// Take a photo out of an album — or out of the space the album is. The
/// photo stays in the library.
async fn remove_from_album(
    State(st): State<AppState>,
    Path((id, photo)): Path<(i64, i64)>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    if !blocking(move || store.remove_photo_from_album(AlbumId(id), PhotoId(photo))).await? {
        return Err(ApiError::NotFound(format!("photo {photo} in album {id}")));
    }
    st.relay.nudge();
    Ok(Json(json!({ "status": "removed" })))
}

/// The folders the library watches (spec §5.1).
async fn list_sources(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let sources = blocking(move || store.list_sources()).await?;
    Ok(Json(json!({ "sources": sources })))
}

#[derive(Deserialize)]
struct AddSource {
    path: String,
}

/// Watch a folder: register it, then walk it once so what is already there
/// arrives too. Everything after that first walk happens on its own.
async fn add_source(
    State(st): State<AppState>,
    Json(req): Json<AddSource>,
) -> Result<Json<Value>, ApiError> {
    let path = req.path.trim().to_string();
    if !std::path::Path::new(&path).is_dir() {
        return Err(ApiError::NotFound(format!("{path} is not a folder")));
    }
    let store = st.store.clone();
    let registered = path.clone();
    blocking(move || store.add_source(&registered)).await?;
    scan_folder(st, path.clone());
    Ok(Json(json!({ "status": "watching", "path": path })))
}

/// Stop watching a folder. Photos already imported from it stay: forgetting
/// where something came from is not the same as deleting it.
async fn remove_source(
    State(st): State<AppState>,
    Path(path): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let removed = blocking(move || store.remove_source(&path)).await?;
    if !removed {
        return Err(ApiError::NotFound("watched folder".into()));
    }
    Ok(Json(json!({ "status": "stopped" })))
}

/// What the library is still waiting on, pass by pass.
///
/// The honest answer to "is it done yet" for a pass that can take days: how
/// many photos are left, rather than a spinner that says "working".
async fn enrichment_status(State(st): State<AppState>) -> Result<Json<Value>, ApiError> {
    let status = blocking(move || Ok(crate::enrich::status(&st))).await?;
    Ok(Json(status))
}

/// Which files are in the library that this build could not read, and why.
///
/// A count on its own — "12 unreadable" — is a mystery the owner cannot act
/// on. The names and the reasons turn it into a fact: these twelve are HEICs,
/// this one is truncated. Nothing here is lost; each will be picked up by the
/// first build whose decoder can read it (spec §5.1).
async fn unreadable_files(
    State(st): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = st.store.clone();
    let limit = query.limit.unwrap_or(200).min(2000);
    let out = blocking(move || {
        use tessera_core::DecodeStore;
        let mut rows = Vec::new();
        for failure in store.unreadable(limit)? {
            let path = store
                .get_photo(failure.photo_id)?
                .map(|p| p.file_path)
                .unwrap_or_default();
            rows.push(json!({
                "photo_id": failure.photo_id.0,
                "file_path": path,
                "reason": failure.reason,
                "decoder_version": failure.decoder_version,
                "failed_at": failure.failed_at.0,
            }));
        }
        Ok(rows)
    })
    .await?;
    Ok(Json(json!({
        "files": out,
        // The build that gave up on them: when this number goes up, they are
        // all retried without the owner doing anything.
        "decoder_version": tessera_index::DECODER_VERSION,
    })))
}

#[derive(Deserialize)]
struct ScanRequest {
    path: String,
}

/// Kick off a background scan. Returns immediately; progress arrives over `/api/events`.
async fn scan(State(st): State<AppState>, Json(req): Json<ScanRequest>) -> Json<Value> {
    scan_folder(st, req.path);
    Json(json!({ "status": "started" }))
}

/// Walk a folder, ingest what is new, then enrich — in the background.
fn scan_folder(st: AppState, root: String) {
    let store = st.store.clone();
    let events = st.events.clone();
    let thumbs = st.thumbs.clone();
    let root_for_mark = root.clone();
    tokio::spawn(async move {
        let _ = events.send(ServerEvent::ScanStarted { root: root.clone() });
        let ev = events.clone();
        let root_for_task = root.clone();

        let joined = tokio::task::spawn_blocking(move || {
            let indexer = Indexer::new(store.as_ref()).with_thumbnails(thumbs);
            let stats = indexer.scan_with(&root_for_task, |p| {
                let _ = ev.send(progress_to_event(p));
            })?;
            Ok::<_, tessera_core::Error>(stats)
        })
        .await;

        let final_event = match joined {
            Ok(Ok(stats)) => ServerEvent::ScanComplete {
                imported: stats.imported,
                moved: stats.moved,
                unreadable: stats.unreadable,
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
        // The walk goes on the record before it is announced. `ScanComplete`
        // is the signal everything else waits on before asking what happened,
        // so a folder that still answers "never walked" once it has been sent
        // is the announcement arriving ahead of the fact it reports. Under a
        // busy blocking pool that gap is wide enough to read across.
        let done = st.clone();
        let _ = tokio::task::spawn_blocking(move || done.store.mark_scanned(&root_for_mark)).await;

        let _ = events.send(final_event);

        // The files are in. Enrichment is the worker's job from here — this
        // request does not wait on it, and neither does the next one.
        st.nudge_enrichment();
    });
}

fn progress_to_event(p: Progress) -> ServerEvent {
    match p {
        Progress::Imported { id, path } => ServerEvent::PhotoImported { id: id.0, path },
        Progress::Moved { id, path } => ServerEvent::PhotoMoved { id: id.0, path },
        Progress::Unreadable { id, path } => ServerEvent::PhotoUnreadable { id: id.0, path },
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
