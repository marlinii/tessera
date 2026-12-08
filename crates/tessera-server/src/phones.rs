//! The owner's phones (spec §5.3, `tessera-sync`): the Phones screen's API,
//! and how what they send is taken in.
//!
//! A phone pairs by scanning the QR code this screen shows — a one-time
//! invite, good for ten minutes — and sends its new photos to the library
//! from then on, over the hub's own endpoint. What it sends is kept under
//! the library's `phones/` (sealed, in an encrypted library) and taken in
//! like a photo from a watched folder: hashed, filed, thumbnailed, looked
//! at by whatever brains the owner added.
//!
//! - `GET /api/phones` — the paired phones, and whether the library can be
//!   reached by them at all (sharing running).
//! - `POST /api/phones/invite` — a one-time invite, and its QR code.
//! - `DELETE /api/phones/:id` — unpair: it sends no more; what it sent stays.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as UrlPath, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tessera_core::{Phone, PhoneId, PhoneStore};
use tessera_index::{Indexer, Outcome};
use tessera_store::SqliteStore;
use tessera_sync::{Intake, Taken};

use crate::events::ServerEvent;
use crate::share_api::{blocking, hub, ApiResult, ShareApiError};
use crate::state::AppState;

/// The library's desk for its phones.
pub type PhoneDesk = tessera_sync::Desk<SqliteStore, PhoneIntake>;

/// How long a phone invite stays good.
pub const INVITE_TTL: Duration = Duration::from_secs(10 * 60);

/// How long a photo begun and not finished waits for its phone.
pub const UNFINISHED_KEPT: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// Takes in what a phone sends, as a watched folder's new file is.
pub struct PhoneIntake(pub AppState);

impl std::fmt::Debug for PhoneIntake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhoneIntake")
    }
}

impl Intake for PhoneIntake {
    fn take_in(&self, _phone: &Phone, path: &Path) -> Result<Taken, String> {
        let st = &self.0;
        let indexer = Indexer::new(st.store.as_ref()).with_thumbnails(st.thumbs.clone());
        let taken = match indexer.ingest_file(path).map_err(|e| e.to_string())? {
            Outcome::Imported(id) => {
                let _ = st.events.send(ServerEvent::PhotoImported {
                    id: id.0,
                    path: path.to_string_lossy().to_string(),
                });
                Taken::Photo(id.0)
            }
            Outcome::Unreadable(id) => {
                let _ = st.events.send(ServerEvent::PhotoUnreadable {
                    id: id.0,
                    path: path.to_string_lossy().to_string(),
                });
                Taken::Photo(id.0)
            }
            Outcome::Moved(id) => Taken::Photo(id.0),
            Outcome::SkippedDuplicate => Taken::Had,
        };
        st.nudge_enrichment();
        Ok(taken)
    }
}

/// The desk for `st`'s phones, its folder sealed when the library is.
pub fn desk(st: &AppState, library_root: &Path, hub_name: &str) -> Arc<PhoneDesk> {
    let root = library_root.join("phones");
    if let Some(key) = st.store.file_key() {
        tessera_core::sealed::seal_folder(&root, Arc::new(key));
    }
    tessera_sync::Desk::new(st.store.clone(), PhoneIntake(st.clone()), root, hub_name)
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/phones", get(list))
        .route("/api/phones/invite", post(invite))
        .route("/api/phones/:id", delete(unpair))
}

fn phone_json(p: &Phone) -> Value {
    json!({
        "id": p.id.0,
        "name": p.name,
        "model": p.model,
        "paired_at": p.paired_at.0,
        "last_seen": p.last_seen.map(|t| t.0),
        "photos": p.photos,
        "bytes": p.bytes,
    })
}

async fn list(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let phones = blocking(move || store.phones()).await?;
    let reachable = st.phones.get().is_some() && st.hub.get().is_some();
    Ok(Json(json!({
        "phones": phones.iter().map(phone_json).collect::<Vec<_>>(),
        "reachable": reachable,
    })))
}

/// A one-time invite for a phone, and its QR code to scan.
async fn invite(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let hub = hub(&st)?;
    let desk = st.phones.get().cloned().ok_or(ShareApiError::Offline)?;
    // A relay kept for named owners is told a newcomer is coming, and the
    // invite says which relay this hub is reachable through, if any.
    hub.open_for(INVITE_TTL).await;
    let (addr, relay_tls) = hub.reach();
    let text = desk
        .invite(addr, relay_tls, INVITE_TTL)
        .map_err(|e| ShareApiError::Internal(e.to_string()))?;
    let svg = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
        .map_err(|e| ShareApiError::Internal(e.to_string()))?
        .render::<qrcode::render::svg::Color<'_>>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .build();
    Ok(Json(json!({
        "invite": text,
        "qr_svg": svg,
        "minutes": INVITE_TTL.as_secs() / 60,
    })))
}

async fn unpair(State(st): State<AppState>, UrlPath(id): UrlPath<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let gone = blocking(move || store.unpair_phone(PhoneId(id))).await?;
    if !gone {
        return Err(ShareApiError::NotFound("no such phone".into()));
    }
    Ok(Json(json!({ "unpaired": id })))
}
