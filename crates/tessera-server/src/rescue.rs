//! Rescued from screenshots (spec §10.4): the photographs that live only
//! inside screenshots, offered to the owner and kept when they say so.
//!
//! The appearance pass finds where in a screenshot its photograph is. Here
//! the owner sees **only that photograph** — never the conversation or
//! the page around it, which is often what made the screenshot sensitive —
//! and answers: keep it, and it is cut from the original and imported as a
//! photo of its own, dated when the screenshot was taken and remembered as
//! rescued from it; or it is not a photo, and it is not offered again.
//! Both answers are corrections, undone from the Corrections screen.

use std::io::Cursor;
use std::path::Path as FsPath;

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{BrainStore, PhotoId, PhotoStatus, PhotoStore, Rescue, RescueStore, VaultStore};

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/rescued", get(list))
        .route("/api/rescued/:id", post(keep).delete(not_a_photo))
        .route("/api/rescued/:id/preview", get(preview))
}

#[derive(Deserialize)]
struct Page {
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    24
}

/// Screenshots holding a photograph still to be decided, newest first.
async fn list(State(st): State<AppState>, Query(page): Query<Page>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let (items, total) = blocking(move || {
        Ok((
            store.rescuable(page.limit.min(200))?,
            store.count_rescuable()?,
        ))
    })
    .await?;
    Ok(Json(json!({ "items": items, "total": total })))
}

/// The screenshot, if it is one the owner can see and its photograph's
/// place, read off the original: what both routes below cut from.
fn photograph_in(
    store: &tessera_store::SqliteStore,
    id: i64,
) -> tessera_core::Result<Option<(tessera_core::Photo, image::DynamicImage)>> {
    let Some(shot) = store.get_photo(PhotoId(id))? else {
        return Ok(None);
    };
    if shot.vault.is_some() || !store.can_see(&shot).unwrap_or(false) {
        return Ok(None);
    }
    let Some(within) = store.photo_within(shot.id)? else {
        return Ok(None);
    };
    let image = tessera_index::decode::open(FsPath::new(&shot.file_path))?;
    Ok(tessera_ai::rescue::cut(&image, within).map(|cut| (shot, cut)))
}

fn jpeg(image: &image::DynamicImage, quality: u8) -> tessera_core::Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&image.to_rgb8())
        .map_err(|e| tessera_core::Error::InvalidData(e.to_string()))?;
    Ok(out.into_inner())
}

/// The photograph alone, cut from the screenshot: what the owner judges.
async fn preview(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Response> {
    let store = st.store.clone();
    let bytes = blocking(move || match photograph_in(store.as_ref(), id)? {
        Some((_, cut)) => Ok(Some(jpeg(&cut.thumbnail(480, 480), 85)?)),
        None => Ok(None),
    })
    .await?;
    match bytes {
        None => Err(ShareApiError::NotFound(format!("a photograph in {id}"))),
        Some(bytes) => Ok((
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "private, max-age=3600"),
            ],
            bytes,
        )
            .into_response()),
    }
}

/// "Keep it": cut the photograph from the original and import it as a
/// photo of its own — beside the library's other files of its making, never
/// in the owner's folders — dated when the screenshot was taken.
async fn keep(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let dir = st.rescued_dir.clone();
    let thumbs = st.thumbs.clone();
    let photo = blocking(move || {
        if let Some(done) = store.rescue_of(PhotoId(id))? {
            return Ok(match done {
                Rescue::Rescued(p) => Some(p),
                Rescue::Dismissed => None,
            });
        }
        let Some((shot, cut)) = photograph_in(store.as_ref(), id)? else {
            return Ok(None);
        };
        let bytes = jpeg(&cut, 92)?;
        let hash = tessera_index::hash::content_hash_bytes(&bytes).to_hex();
        std::fs::create_dir_all(&dir)?;
        let stem = FsPath::new(&shot.file_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("screenshot")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let file = tessera_core::sealed::name_in(&dir, &format!("rescued {hash}"))
            .unwrap_or_else(|| format!("{}-from-{stem}", &hash[..12]));
        let path = dir.join(format!("{file}.jpg"));
        tessera_core::sealed::write(&path, &bytes)?;
        let indexer = tessera_index::ingest::Indexer::new(store.as_ref()).with_thumbnails(thumbs);
        let photo = match indexer.ingest_file(&path)? {
            tessera_index::ingest::Outcome::Imported(p)
            | tessera_index::ingest::Outcome::Moved(p)
            | tessera_index::ingest::Outcome::Unreadable(p) => p,
            tessera_index::ingest::Outcome::SkippedDuplicate => {
                let _ = std::fs::remove_file(&path);
                store
                    .find_by_content_hash(&tessera_index::hash::content_hash_bytes(&bytes))?
                    .map(|p| p.id)
                    .ok_or_else(|| tessera_core::Error::not_found("rescued photo", id))?
            }
        };
        // When the owner saw it: the photo's own moment is not known.
        if let Some(at) = shot.taken_at {
            store.set_taken_at(photo, Some(at))?;
        }
        store.record_rescue(shot.id, Rescue::Rescued(photo))?;
        store.record_correction(
            &format!("rescue:{}", shot.id.0),
            None,
            Some(&json!({ "photo": photo.0 }).to_string()),
            Some("owner"),
        )?;
        Ok(Some(photo))
    })
    .await?;
    match photo {
        None => Err(ShareApiError::NotFound(format!("a photograph in {id}"))),
        Some(photo) => {
            // The new photo has every pass ahead of it.
            st.nudge_enrichment();
            Ok(Json(json!({ "photo": photo.0 })))
        }
    }
}

/// "Not a photo": it is not offered again — until the owner undoes it.
async fn not_a_photo(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let done = blocking(move || {
        let shot = PhotoId(id);
        if store.photo_within(shot)?.is_none() || store.rescue_of(shot)?.is_some() {
            return Ok(false);
        }
        store.record_rescue(shot, Rescue::Dismissed)?;
        store.record_correction(
            &format!("rescue:{id}"),
            None,
            Some(&json!({ "dismissed": true }).to_string()),
            Some("owner"),
        )?;
        Ok(true)
    })
    .await?;
    if !done {
        return Err(ShareApiError::NotFound(format!(
            "a photograph to decide in {id}"
        )));
    }
    Ok(Json(json!({ "status": "not a photo" })))
}

/// Undo a rescue correction: the screenshot is offered again, and a photo
/// kept from it goes to the trash, where it can still be restored.
pub(crate) fn undo<S: RescueStore + PhotoStore>(
    store: &S,
    target: &str,
    after: Option<&str>,
) -> tessera_core::Result<()> {
    let Some(shot) = target
        .strip_prefix("rescue:")
        .and_then(|s| s.parse::<i64>().ok())
    else {
        return Ok(());
    };
    let after: Value = after
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or(Value::Null);
    if let Some(photo) = after["photo"].as_i64() {
        if store
            .get_photo(PhotoId(photo))?
            .is_some_and(|p| p.status == PhotoStatus::Active)
        {
            store.set_status(PhotoId(photo), PhotoStatus::Trashed)?;
        }
    }
    store.forget_rescue(PhotoId(shot))?;
    Ok(())
}
