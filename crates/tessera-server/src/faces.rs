//! Turning faces on and off (spec §6 Pass 2, Design Law 7, and BIPA).
//!
//! Faces run only after the owner has read the consent text and agreed to
//! it, and only while the agreement on record is to the text as it reads
//! now: the version is a hash of the wording, so changing a word asks again.
//! Withdrawing destroys every face template, every face position and every
//! name in one transaction, and stops the pass at once.
//!
//! The wording lives in `docs/faces-consent.md`, so it can be read and
//! changed without touching code, and the screen shows exactly the text
//! whose version is recorded.

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{consent_current, consent_version, FaceStore, ShareStore, CONSENT_TEXT};

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

/// At start: if the owner has consented to this wording and this build can
/// detect faces, load the detector. A failure leaves faces off and says why;
/// the library opens either way.
pub fn resume(st: &AppState) {
    let Some(loader) = st.face_loader.clone() else {
        return;
    };
    match st.store.face_consent() {
        Ok(consent) if consent_current(consent.as_ref()) => {
            eprintln!("loading the face detector (you turned faces on)…");
            match loader() {
                Ok(detector) => st.set_face_detector(Some(detector)),
                Err(e) => eprintln!("  faces unavailable ({e}); they stay off until it loads"),
            }
        }
        Ok(Some(_)) => eprintln!(
            "  faces are paused: the consent wording changed since you agreed — \
             open Faces in the app to read it again, or to turn faces off"
        ),
        _ => {}
    }
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/faces", get(status).delete(turn_off))
        .route("/api/faces/consent", post(turn_on))
}

fn describe(st: &AppState) -> tessera_core::Result<Value> {
    let consent = st.store.face_consent()?;
    let detector = st.face_detector();
    // Live shares that choose photos by person: turning faces off stops
    // the ones that take someone in, and empties the ones that leave
    // someone out — the owner is told before, not after.
    let mut taking_in = 0;
    let mut leaving_out = 0;
    for share in st.store.list_shares()? {
        if share.revoked_at.is_some() {
            continue;
        }
        if share.scope.exclude.iter().any(|s| s.person.is_some()) {
            leaving_out += 1;
        } else if share.scope.include.iter().any(|s| s.person.is_some()) {
            taking_in += 1;
        }
    }
    let faces = st.store.face_count()?;
    let people = st.store.list_people()?.len();
    let current = consent_current(consent.as_ref());
    // Kept but not running: the owner can always delete what is kept,
    // whatever stopped the detector — new wording, a model that did not
    // load, a build without one.
    let paused = if detector.is_some() {
        None
    } else if consent.is_some() && !current {
        Some("wording")
    } else if consent.is_some() {
        Some(if st.face_loader.is_some() {
            "not_loaded"
        } else {
            "not_built"
        })
    } else if faces > 0 || people > 0 {
        Some("no_consent")
    } else {
        None
    };
    Ok(json!({
        "available": st.face_loader.is_some(),
        "on": detector.is_some(),
        "paused": paused,
        "kept": consent.is_some() || faces > 0 || people > 0,
        "provider": detector.as_ref().map(|d| d.provider().to_string()),
        "stand_in": detector.as_ref().map(|d| tessera_ai::is_stand_in(d.provider())),
        "consent": consent,
        "consent_current": current,
        "text": CONSENT_TEXT,
        "version": consent_version(),
        "faces": faces,
        // Faces carried from an earlier detector: waiting for this one to
        // reach their photos, or not found by it.
        "earlier": match &detector {
            Some(d) => st.store.earlier_faces(d.pass_version())?,
            None => tessera_core::EarlierFaces::default(),
        },
        "people": people,
        "person_shares": { "taking_in": taking_in, "leaving_out": leaving_out },
    }))
}

/// Where faces stand, and the text the owner would be agreeing to.
async fn status(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    Ok(Json(blocking(move || describe(&s)).await?))
}

#[derive(Deserialize)]
struct Agree {
    /// The version of the text the owner was shown — so agreeing to a page
    /// that was stale when they pressed the button agrees to nothing.
    version: String,
}

/// The owner agreed: record it, load the detector, start the pass.
async fn turn_on(State(st): State<AppState>, Json(req): Json<Agree>) -> ApiResult<Json<Value>> {
    if req.version != consent_version() {
        return Err(ShareApiError::Bad(
            "the consent text changed since it was shown; read it again".into(),
        ));
    }
    let Some(loader) = st.face_loader.clone() else {
        return Err(ShareApiError::Bad(
            "this build of Tessera has no face detector (build with --features faces)".into(),
        ));
    };
    let s = st.clone();
    let out = blocking(move || {
        // Loaded first: if the models cannot be fetched, nothing is recorded
        // and the owner is told, rather than consenting to a pass that does
        // not run.
        let detector = loader()?;
        s.store.record_face_consent(&consent_version())?;
        s.set_face_detector(Some(detector));
        crate::providers::adopt(&s);
        if let Ok(mut cache) = s.enrichment.lock() {
            *cache = None;
        }
        describe(&s)
    })
    .await?;
    st.nudge_enrichment();
    Ok(Json(out))
}

/// The owner withdrew: stop the pass, then destroy everything it made.
async fn turn_off(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    let out = blocking(move || {
        // Stopped first, then wait out any batch already running — it holds
        // the pass lock — so nothing writes a face back after the delete.
        s.set_face_detector(None);
        let gone = {
            let _no_batch = s.face_pass.lock().unwrap_or_else(|e| e.into_inner());
            s.store.forget_faces()?
        };
        if let Ok(mut cache) = s.enrichment.lock() {
            *cache = None;
        }
        let mut out = describe(&s)?;
        out["deleted"] = json!(gone);
        Ok(out)
    })
    .await?;
    // Shares by person just changed what they hold; the relay should too.
    st.relay.nudge();
    Ok(Json(out))
}
