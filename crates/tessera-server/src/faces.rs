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
//!
//! Templates are sealed under a key kept in the system keychain (see
//! `keychain` and `tessera_store::FaceKey`): made when faces are turned on,
//! loaded at every start, and destroyed first when they are turned off.
//! Without it the face pass does not run — faces are paused — and nothing
//! is ever written in the clear instead.

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{consent_current, consent_version, FaceStore, ShareStore, CONSENT_TEXT};

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

/// Where the face key could not be destroyed when faces were turned off:
/// tried again at every start until it is.
const KEY_TO_DESTROY: &str = "faces_key_to_destroy";

/// Load this library's face key from the keychain, making it the first
/// time, and give it to the store. A key the keychain no longer has — or
/// one that does not open the templates — means the templates cannot be
/// read again: they are let go (what the owner made of the faces stays,
/// waiting to be found again) and a new key is made. Returns a sentence for
/// the log when that happened.
fn unseal(st: &AppState) -> Result<Option<String>, String> {
    let keys = st
        .face_keys
        .as_ref()
        .ok_or("this Tessera has nowhere to keep the face key")?;
    let store = st.store.as_ref();
    let id = store.face_key_id().map_err(|e| e.to_string())?;
    let mut note = None;
    if let Some(key) = keys.load(&id)? {
        match store.install_face_key(key) {
            Ok(_) => return Ok(None),
            Err(_) => {
                note = Some(format!(
                    "the face key in {} does not open this library's templates",
                    keys.place()
                ))
            }
        }
    } else if store.faces_sealed().map_err(|e| e.to_string())? {
        note = Some(format!("the face key is no longer in {}", keys.place()));
    }
    if note.is_some() {
        store.face_templates_lost().map_err(|e| e.to_string())?;
    }
    let key = tessera_store::FaceKey::generate().map_err(|e| e.to_string())?;
    keys.keep(&id, &key)?;
    // Read back: a keychain that took it but cannot give it back would
    // seal templates nobody could open at the next start.
    match keys.load(&id)? {
        Some(kept) if kept.to_hex().as_str() == key.to_hex().as_str() => {}
        _ => return Err(format!("{} did not keep the face key", keys.place())),
    }
    store.install_face_key(key).map_err(|e| e.to_string())?;
    Ok(note.map(|n| format!("{n}: templates will be found again; names and choices are kept")))
}

/// A key that could not be destroyed when faces were turned off — the
/// keychain was locked — is destroyed now.
fn destroy_leftover_key(st: &AppState) {
    let (Some(keys), Ok(Some(id))) = (st.face_keys.as_ref(), st.store.meta(KEY_TO_DESTROY)) else {
        return;
    };
    match keys.destroy(&id) {
        Ok(()) => {
            let _ = st.store.set_meta(KEY_TO_DESTROY, None);
            eprintln!(
                "  destroyed the face key left in {} when faces were turned off",
                keys.place()
            );
        }
        Err(e) => eprintln!(
            "  the face key left when faces were turned off is still in {} ({e})",
            keys.place()
        ),
    }
}

/// At start: if the owner has consented to this wording and this build can
/// detect faces, load the face key and the detector. A failure leaves faces
/// paused and says why; the library opens either way.
pub fn resume(st: &AppState) {
    destroy_leftover_key(st);
    let Some(loader) = st.face_loader.clone() else {
        return;
    };
    match st.store.face_consent() {
        Ok(consent) if consent_current(consent.as_ref()) => {
            match unseal(st) {
                Ok(note) => {
                    st.set_face_key_problem(None);
                    if let Some(note) = note {
                        eprintln!("  {note}");
                    }
                }
                Err(e) => {
                    eprintln!("  faces are paused: the face key could not be loaded ({e})");
                    st.set_face_key_problem(Some(e));
                    return;
                }
            }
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
    } else if consent.is_some() && st.face_key_problem().is_some() {
        Some("key_unavailable")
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
        // Templates sealed at rest, and where their key is kept.
        "sealed": st.store.faces_sealed()?,
        "key_place": st.face_keys.as_ref().map(|k| k.place()),
        "key_problem": st.face_key_problem(),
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
    if st.face_keys.is_none() {
        return Err(ShareApiError::Bad(
            "this Tessera has nowhere to keep the face key, so faces cannot be turned on".into(),
        ));
    }
    let s = st.clone();
    let out = blocking(move || {
        // Loaded first: if the models cannot be fetched, or the key cannot
        // be kept, nothing is recorded and the owner is told, rather than
        // consenting to a pass that does not run.
        let detector = loader()?;
        if let Some(note) = unseal(&s).map_err(|e| {
            tessera_core::Error::InvalidData(format!(
                "Tessera could not keep the face key in the system keychain ({e}); \
                 faces stay off"
            ))
        })? {
            eprintln!("  {note}");
        }
        s.set_face_key_problem(None);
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
        let (gone, key_destroyed) = {
            let _no_batch = s.face_pass.lock().unwrap_or_else(|e| e.into_inner());
            // The key goes first: from this moment every copy of the
            // database, wherever it is, holds templates nobody can open.
            let id = s.store.face_key_id()?;
            let destroyed = match &s.face_keys {
                Some(keys) => keys.destroy(&id).map_err(|e| {
                    eprintln!("  the face key could not be destroyed yet ({e}); it will be at the next start");
                }),
                None => Ok(()),
            };
            let gone = s.store.forget_faces()?;
            if destroyed.is_err() {
                s.store.set_meta(KEY_TO_DESTROY, Some(&id))?;
            }
            (gone, destroyed.is_ok())
        };
        s.set_face_key_problem(None);
        if let Ok(mut cache) = s.enrichment.lock() {
            *cache = None;
        }
        let mut out = describe(&s)?;
        out["deleted"] = json!(gone);
        out["deleted"]["key_destroyed"] = json!(key_destroyed);
        Ok(out)
    })
    .await?;
    // Shares by person just changed what they hold; the relay should too.
    st.relay.nudge();
    Ok(Json(out))
}
