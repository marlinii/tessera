//! Studio (spec §11), over HTTP — the owner's side of it.
//!
//! The owner asks for a draft here; an agent asks through its Studio tools.
//! Both end in the same workshop and the same draft, and a draft becomes a
//! photo only through `POST /api/edits/:token/commit` — the owner's hand.
//!
//! Also here: reading the content credential inside any photo's file
//! (`GET /api/photos/:id/provenance`), whoever wrote it.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{PhotoId, ShareStore, VaultStore};
use tessera_export::provenance;

use crate::share_api::{blocking, ApiResult};
use crate::state::AppState;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/studio", get(about))
        .route("/api/studio/draft", post(draft))
        .route("/api/edits/:token/about", get(about_draft))
        .route("/api/photos/:id/provenance", get(photo_provenance))
}

/// A file bigger than this is not read for a manifest on request.
const LARGEST_READ: u64 = 96 * 1024 * 1024;

/// What Studio is here: which provider, whether it generates, its styles.
async fn about(State(st): State<AppState>) -> Json<Value> {
    let studio = st.workshop.studio();
    Json(json!({
        "provider": studio.name(),
        "generates": studio.generates(),
        "styles": studio.styles(),
        "aspects": ["1:1", "4:5", "3:2", "16:9", "9:16"],
        // Whether what is kept will carry a signed manifest.
        "credentials": st.workshop.credentials().is_some(),
    }))
}

/// What a draft is, for the screen that asks the owner to keep it: who
/// made it and, above all, whether a model generated it — whoever drafted
/// it, the owner or an agent.
async fn about_draft(
    State(st): State<AppState>,
    Path(token): Path<String>,
) -> ApiResult<Json<Value>> {
    let workshop = st.workshop.clone();
    blocking(move || {
        if workshop.draft_path(&token).is_none() {
            return Err(tessera_core::Error::not_found("draft", token));
        }
        Ok(Json(match workshop.studio_note(&token) {
            Some((model, generated, what)) => {
                json!({ "studio": true, "model": model, "generated": generated, "what": what })
            }
            None => json!({ "studio": false, "generated": workshop.draft_from_generated(&token) }),
        }))
    })
    .await
}

#[derive(Deserialize)]
struct Ask {
    photo: i64,
    op: Value,
}

/// Make a draft. Nothing is kept: the answer is a picture to look at.
async fn draft(State(st): State<AppState>, Json(ask): Json<Ask>) -> ApiResult<Json<Value>> {
    let workshop = st.workshop.clone();
    blocking(move || {
        let ops = json!([ask.op]);
        let draft = workshop.draft(PhotoId(ask.photo), &ops)?;
        let (model, _, what) = workshop.studio_note(&draft.token).ok_or_else(|| {
            tessera_core::Error::InvalidData("that is not a Studio request".into())
        })?;
        Ok(Json(json!({
            "token": draft.token,
            "url": draft.url,
            "width": draft.width,
            "height": draft.height,
            "generated": draft.generated,
            "model": model,
            "what": what,
            "source_photo_id": ask.photo,
        })))
    })
    .await
}

/// The content credential inside a photo's file, read and checked — and
/// whose it is: this library's, a paired hub's, or someone unknown's.
async fn photo_provenance(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let ours = st.signer().map(|s| s.public_hex());
    blocking(move || {
        let photo = store
            .get_visible_photo(PhotoId(id))?
            .ok_or_else(|| tessera_core::Error::not_found("photo", id))?;
        let format = match photo.mime.as_str() {
            m @ ("image/jpeg" | "image/png") => m,
            _ => return Ok(Json(json!({ "credential": null }))),
        };
        let small_enough =
            std::fs::metadata(&photo.file_path).is_ok_and(|m| m.len() <= LARGEST_READ);
        let read = small_enough
            .then(|| tessera_core::sealed::read(std::path::Path::new(&photo.file_path)).ok())
            .flatten()
            .and_then(|bytes| provenance::read(format, &bytes));
        let Some(credential) = read else {
            return Ok(Json(json!({ "credential": null })));
        };
        // A hub this library paired with signs with the key it paired
        // under: that is someone known, by name.
        let peer = match &credential.signer {
            Some(key) if ours.as_deref() != Some(key.as_str()) => store
                .list_peers()?
                .into_iter()
                .find(|p| p.endpoint.eq_ignore_ascii_case(key))
                .map(|p| p.name),
            _ => None,
        };
        Ok(Json(json!({
            "by_this_hub": credential.signer.is_some() && credential.signer == ours,
            "by_peer": peer,
            "credential": credential,
        })))
    })
    .await
}
