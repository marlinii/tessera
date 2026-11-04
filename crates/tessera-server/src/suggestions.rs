//! Surfacing on the owner's screen (spec §10.4): what the library thinks
//! is worth gathering, and the owner's one-tap answer. The face layer is
//! the owner's own, so their screen reads it — while faces are on by their
//! agreement to the consent as it reads now; an agent's does only when the
//! owner also granted it people (see `tessera-mcp`).

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::suggest::{answer, suggestions, Answered};
use tessera_core::Timestamp;

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

/// How many are offered at once: a quiet touchpoint, not a feed.
const SHOWN: usize = 3;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/suggestions", get(list))
        .route("/api/suggestions/answer", post(reply))
}

async fn list(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let found = blocking(move || {
        // About people only while faces are on by the owner's agreement to
        // the wording as it reads now.
        let people = tessera_core::faces_permitted(store.as_ref())?;
        suggestions(store.as_ref(), Timestamp::now(), people, SHOWN)
    })
    .await?;
    Ok(Json(json!({ "suggestions": found })))
}

#[derive(Deserialize)]
struct Reply {
    key: String,
    /// Yes, make the album; or no.
    yes: bool,
}

async fn reply(State(st): State<AppState>, Json(req): Json<Reply>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let key = req.key.clone();
    let done = blocking(move || {
        let people = tessera_core::faces_permitted(store.as_ref())?;
        answer(
            store.as_ref(),
            &key,
            req.yes,
            Timestamp::now(),
            people,
            "owner",
        )
    })
    .await?;
    match done {
        None => Err(ShareApiError::NotFound(format!("suggestion {}", req.key))),
        Some(Answered::Album(album)) => Ok(Json(json!({ "album": album.0 }))),
        Some(Answered::Declined) => Ok(Json(json!({ "status": "declined" }))),
    }
}
