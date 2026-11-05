//! Security, as the owner sees it: whether the library is encrypted, where
//! its key is kept, and its recovery words — shown to the owner's own
//! screen only (an agent's sign-in reaches `/mcp` alone), and confirmed
//! written down by typing three of them back.

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

/// When the owner confirmed they wrote the words down.
const CONFIRMED: &str = "recovery_words_confirmed_at";

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/security", get(status))
        .route("/api/security/words", get(words))
        .route("/api/security/words/confirmed", post(confirmed))
}

fn describe(st: &AppState) -> tessera_core::Result<Value> {
    let confirmed = st
        .store
        .meta(CONFIRMED)?
        .and_then(|at| at.parse::<i64>().ok());
    Ok(json!({
        "encrypted": st.store.encrypted(),
        "key_place": st.library_key_place,
        "note": st.library_note.as_deref(),
        "words_confirmed": confirmed,
        "thumbnails_sealed": st.thumbs.sealed(),
        "face_key_place": st.face_keys.as_ref().map(|k| k.place()),
    }))
}

async fn status(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    Ok(Json(blocking(move || describe(&s)).await?))
}

/// The recovery words, and three of them to type back.
async fn words(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let Some(words) = st.store.recovery_words() else {
        return Err(ShareApiError::Bad(
            "this library is not encrypted, so it has no recovery words yet".into(),
        ));
    };
    let list: Vec<&str> = words.split(' ').collect();
    let mut pick = [0u8; 3];
    getrandom::fill(&mut pick).map_err(|e| ShareApiError::Bad(e.to_string()))?;
    let mut check: Vec<usize> = Vec::new();
    for (i, b) in pick.iter().enumerate() {
        // Three different places, one from each third of the list.
        let third = list.len() / 3;
        check.push(i * third + (*b as usize) % third);
    }
    Ok(Json(json!({ "words": list, "check": check })))
}

#[derive(Deserialize)]
struct Typed {
    /// Word number (from 0) → the word as typed back.
    answers: std::collections::BTreeMap<usize, String>,
}

/// The owner typed three of the words back: they are written down.
async fn confirmed(State(st): State<AppState>, Json(req): Json<Typed>) -> ApiResult<Json<Value>> {
    let Some(words) = st.store.recovery_words() else {
        return Err(ShareApiError::Bad(
            "this library has no recovery words yet".into(),
        ));
    };
    let list: Vec<&str> = words.split(' ').collect();
    if req.answers.len() < 3 {
        return Err(ShareApiError::Bad("type three of the words back".into()));
    }
    for (i, typed) in &req.answers {
        let typed = typed.trim().to_ascii_lowercase();
        let Some(word) = list.get(*i) else {
            return Err(ShareApiError::Bad("there is no such word".into()));
        };
        let right = typed == *word || (typed.len() >= 4 && word.starts_with(&typed));
        if !right {
            return Err(ShareApiError::Bad(format!(
                "word {} is not that — look at what you wrote down again",
                i + 1
            )));
        }
    }
    let s = st.clone();
    let out = blocking(move || {
        s.store.set_meta(
            CONFIRMED,
            Some(&tessera_core::Timestamp::now().0.to_string()),
        )?;
        describe(&s)
    })
    .await?;
    Ok(Json(out))
}
