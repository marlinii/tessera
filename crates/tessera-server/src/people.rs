//! Checking who the library thinks is who (spec §6 Pass 2, §9.2, Design
//! Law 7 and 10).
//!
//! A share by person takes in only the photos the owner has confirmed show
//! them, so confirming has to be quick and exact: each face the library
//! filed under someone, cropped so the owner sees *which* face in a crowd
//! it means, and two answers: it is them, or it is not. Both are corrections,
//! on the record and undoable from the Corrections screen.
//!
//! Everything here is the owner's own screen: no route is reachable by a
//! peer, and a face in a locked vault is not shown.

use std::io::Cursor;
use std::path::Path as FsPath;

use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{BrainStore, FaceId, FaceStore, PhotoStore, VaultStore};

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/people/:id/faces", get(faces))
        .route("/api/people/:id/confirm", post(confirm))
        .route("/api/faces/:face/not-them", post(not_them))
        .route("/api/faces/:face/crop", get(crop))
        .route("/api/share/people", get(named))
}

/// Who can be chosen in a share's scope: everyone the owner has named.
async fn named(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let people = blocking(move || store.named_people()).await?;
    Ok(Json(json!({ "people": people })))
}

/// A person's faces, the ones still to check first.
async fn faces(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let faces = blocking(move || store.person_faces(id)).await?;
    let confirmed = faces.iter().filter(|f| f.confirmed).count();
    Ok(Json(json!({
        "faces": faces,
        "confirmed": confirmed,
        "unconfirmed": faces.len() - confirmed,
    })))
}

#[derive(Deserialize)]
struct Confirm {
    /// The faces the owner says are this person; absent means every face
    /// still waiting: "these are all them".
    #[serde(default)]
    faces: Option<Vec<i64>>,
}

fn name_of<S: FaceStore>(store: &S, cluster: i64) -> tessera_core::Result<Option<String>> {
    Ok(store
        .list_people()?
        .into_iter()
        .find(|p| p.cluster_id == cluster)
        .and_then(|p| p.display_name))
}

/// "It is them": confirm faces. What a share by this person sends grows by
/// exactly these photos, and only now.
async fn confirm(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<Confirm>,
) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let changed = blocking(move || {
        let wanted: Option<Vec<FaceId>> = req.faces.map(|v| v.into_iter().map(FaceId).collect());
        let changed = store.confirm_faces(id, wanted.as_deref())?;
        if !changed.is_empty() {
            let ids: Vec<i64> = changed.iter().map(|f| f.0).collect();
            store.record_correction(
                &format!("faces:{id}"),
                None,
                Some(
                    &json!({ "confirmed": ids, "name": name_of(store.as_ref(), id)? }).to_string(),
                ),
                Some("owner"),
            )?;
        }
        Ok(changed.len())
    })
    .await?;
    // A share by this person may now hold more: the relay should know.
    if changed > 0 {
        st.relay.nudge();
    }
    Ok(Json(json!({ "confirmed": changed })))
}

/// "Not them": the face leaves the person for a cluster of its own, and
/// with it, every share by this person.
async fn not_them(State(st): State<AppState>, Path(face): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let moved = blocking(move || {
        let Some(found) = store.get_face(FaceId(face))? else {
            return Ok(None);
        };
        let Some(cluster) = found.cluster_id else {
            return Ok(None);
        };
        let name = name_of(store.as_ref(), cluster)?;
        let to = store.move_face(FaceId(face), None, false)?;
        store.record_correction(
            &format!("face:{face}"),
            Some(
                &json!({ "cluster": cluster, "confirmed": found.confirmed, "name": name })
                    .to_string(),
            ),
            Some(&json!({ "cluster": to }).to_string()),
            Some("owner"),
        )?;
        Ok(Some(to))
    })
    .await?;
    match moved {
        None => Err(ShareApiError::NotFound(format!("face {face}"))),
        Some(to) => {
            st.relay.nudge();
            Ok(Json(json!({ "cluster": to })))
        }
    }
}

/// The face itself, cut from the photo with some room around it, for the
/// owner to say who it is. Read from the original, through the same decoder
/// the face pass used, so the box lands where it was found.
async fn crop(State(st): State<AppState>, Path(face): Path<i64>) -> ApiResult<Response> {
    let store = st.store.clone();
    let bytes = blocking(move || {
        let Some(found) = store.get_face(FaceId(face))? else {
            return Ok(None);
        };
        let Some(photo) = store.get_photo(found.photo_id)? else {
            return Ok(None);
        };
        if !store.can_see(&photo).unwrap_or(false) {
            return Ok(None);
        }
        let image = tessera_index::decode::open(FsPath::new(&photo.file_path))?;
        let bbox: Vec<f32> = serde_json::from_str(&found.bbox).unwrap_or_default();
        let [x, y, w, h] = match bbox.as_slice() {
            [x, y, w, h] => [*x, *y, *w, *h],
            _ => return Ok(None),
        };
        // Half the face again on every side: enough to recognise a person
        // by, not so much that the crop is the whole crowd.
        let side = w.max(h) * 2.0;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (iw, ih) = (image.width() as f32, image.height() as f32);
        let left = (cx - side / 2.0).clamp(0.0, (iw - 1.0).max(0.0));
        let top = (cy - side / 2.0).clamp(0.0, (ih - 1.0).max(0.0));
        let cw = side.min(iw - left).max(1.0);
        let ch = side.min(ih - top).max(1.0);
        let cut = image
            .crop_imm(left as u32, top as u32, cw as u32, ch as u32)
            .thumbnail(192, 192)
            .to_rgb8();
        let mut out = Cursor::new(Vec::new());
        cut.write_to(&mut out, image::ImageFormat::Jpeg)
            .map_err(|e| tessera_core::Error::InvalidData(e.to_string()))?;
        Ok(Some(out.into_inner()))
    })
    .await?;
    match bytes {
        None => Err(ShareApiError::NotFound(format!("face {face}"))),
        // A face is never kept by the browser (see `api::no_store`).
        Some(bytes) => Ok((
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response()),
    }
}
