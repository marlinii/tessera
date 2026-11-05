//! Turning faces on and off, and agreeing to share people (spec §6 Pass 2,
//! Design Law 7).
//!
//! Faces on this computer are on unless the owner turns them off: nothing
//! about them leaves it, so using them here asks nothing. What they say is
//! in `docs/faces.md`, shown on the Faces screen. Turning them off destroys
//! every face template, every face position and every name in one
//! transaction, stops the pass at once, and is remembered: they stay off
//! until the owner turns them on again.
//!
//! What does leave — photos chosen by who is in them, and what an agent is
//! told about people — waits for the owner's agreement to
//! `docs/faces-consent.md`, given once and kept until faces are turned off.
//! A restart or a change to the wording never asks again.
//!
//! Templates are sealed under a key kept in the system keychain (see
//! `keychain` and `tessera_store::FaceKey`): made when faces are turned on,
//! loaded at every start, and destroyed first when they are turned off.
//! Without it the face pass does not run — faces are paused — and nothing
//! is ever written in the clear instead.

use axum::extract::Path;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{
    consent_version, faces_wait_for, responsibility_version, FaceStore, PhotoStore, ShareStore,
    Timestamp, BIOMETRIC_POLICY, CONSENT_TEXT, FACES_NOTICE, RESPONSIBILITY_TEXT,
};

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
    if let Some(key) = keys.load_face_key(&id)? {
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
    keys.keep_face_key(&id, &key)?;
    // Read back: a keychain that took it but cannot give it back would
    // seal templates nobody could open at the next start.
    match keys.load_face_key(&id)? {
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

/// Load the detector and then the face key, and set the pass going —
/// unless faces were turned off meanwhile, when it returns `Ok(false)` and
/// leaves everything as turning off left it.
fn start(st: &AppState) -> Result<bool, String> {
    let loader = st
        .face_loader
        .clone()
        .ok_or("this build of Tessera has no face detector")?;
    if st.face_keys.is_none() {
        return Err("this Tessera has nowhere to keep the face key".into());
    }
    // The slow part — the first time, a download — outside the lock.
    let detector = loader().map_err(|e| format!("the face detector did not load ({e})"))?;
    // Under the pass lock, which turning off holds while it deletes: either
    // this lands first and turning off undoes it, or turning off landed
    // first and this sees it.
    let _pass = st.face_pass.lock().unwrap_or_else(|e| e.into_inner());
    if st
        .store
        .faces_turned_off()
        .map_err(|e| e.to_string())?
        .is_some()
        || faces_wait_for(st.store.as_ref())
            .map_err(|e| e.to_string())?
            .is_some()
    {
        return Ok(false);
    }
    match unseal(st) {
        Ok(note) => {
            st.set_face_key_problem(None);
            if let Some(note) = note {
                eprintln!("  {note}");
            }
        }
        Err(e) => {
            st.set_face_key_problem(Some(e.clone()));
            return Err(format!("the face key could not be loaded ({e})"));
        }
    }
    st.set_face_detector(Some(detector));
    Ok(true)
}

/// The pass has a detector now: record which, and let it run.
fn started(st: &AppState) {
    crate::providers::adopt(st);
    if let Ok(mut cache) = st.enrichment.lock() {
        *cache = None;
    }
    st.nudge_enrichment();
}

/// At start: unless the owner turned faces off, load the detector and the
/// face key — in the background, since the first time downloads the
/// models — and start the pass. A failure leaves faces paused and says
/// why; the library opens either way.
pub fn resume(st: &AppState) {
    destroy_leftover_key(st);
    if st.face_loader.is_none() {
        return;
    }
    match st.store.faces_turned_off() {
        Ok(None) => {}
        Ok(Some(_)) => return,
        Err(e) => {
            eprintln!("  faces are paused: could not read whether they are on ({e})");
            return;
        }
    }
    match faces_wait_for(st.store.as_ref()) {
        Ok(None) => {}
        Ok(Some("region")) => {
            eprintln!("  faces wait for you to say, in the app, where you live");
            return;
        }
        Ok(Some(_)) => {
            eprintln!(
                "  faces are off in Illinois until you confirm, in the app, that the consent \
                 of the people in your photos is yours to get"
            );
            return;
        }
        Err(e) => {
            eprintln!("  faces are paused: {e}");
            return;
        }
    }
    start_in_background(st);
}

/// Load the detector and start the pass, off the caller's thread.
fn start_in_background(st: &AppState) {
    st.set_face_loading(true);
    let st = st.clone();
    std::thread::spawn(move || {
        eprintln!("loading the face detector…");
        let outcome = start(&st);
        st.set_face_loading(false);
        match outcome {
            Ok(true) => started(&st),
            Ok(false) => {}
            Err(e) => eprintln!("  faces are paused: {e}"),
        }
    });
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/faces", get(status).post(turn_on).delete(turn_off))
        .route("/api/faces/consent", post(agree))
        .route("/api/faces/region", post(set_region))
        .route("/api/faces/responsible", post(responsible))
        .route("/api/faces/retention", post(set_retention))
        .route("/api/people/:id/forget", post(forget_person))
        .route("/api/people/:id/export", get(export_person))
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
    let off = st.store.faces_turned_off()?;
    // On, but not running — and why. The owner can always turn faces off
    // and delete what is kept, whatever stopped the detector.
    let waits = faces_wait_for(st.store.as_ref())?;
    let paused = if detector.is_some() || off.is_some() {
        None
    } else if let Some(w) = waits {
        Some(w)
    } else if st.face_loading() {
        Some("loading")
    } else if st.face_loader.is_none() {
        Some("not_built")
    } else if st.face_key_problem().is_some() {
        Some("key_unavailable")
    } else {
        Some("not_loaded")
    };
    Ok(json!({
        "available": st.face_loader.is_some(),
        "on": detector.is_some(),
        // When the owner turned them off; faces are on otherwise.
        "off": off,
        "paused": paused,
        "kept": consent.is_some() || faces > 0 || people > 0,
        "provider": detector.as_ref().map(|d| d.provider().to_string()),
        "stand_in": detector.as_ref().map(|d| tessera_ai::is_stand_in(d.provider())),
        // The agreement to share people, if given.
        "agreed": consent,
        // Templates sealed at rest, and where their key is kept.
        "sealed": st.store.faces_sealed()?,
        "key_place": st.face_keys.as_ref().map(|k| k.place()),
        "key_problem": st.face_key_problem(),
        // What faces do on this computer.
        "notice": FACES_NOTICE,
        // Where the owner lives, and what the law there asks of them.
        "region": st.store.owner_region()?,
        "responsible": st.store.faces_responsibility()?,
        "responsibility_text": RESPONSIBILITY_TEXT,
        "responsibility_version": responsibility_version(),
        // How long people never named are kept, the published policy, and
        // the record of what was destroyed.
        "retention_years": st.store.retention_years()?,
        "policy": BIOMETRIC_POLICY,
        "destroyed": st.store.face_destructions(20)?,
        // The agreement to share people, and its version.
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

/// Where faces stand, what they do, and the agreement to share people.
async fn status(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    Ok(Json(blocking(move || describe(&s)).await?))
}

/// Turn faces on — after the owner turned them off, or to try again when
/// the detector did not load.
async fn turn_on(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    if st.face_loader.is_none() {
        return Err(ShareApiError::Bad(
            "this build of Tessera has no face detector (build with --features faces)".into(),
        ));
    }
    if st.face_keys.is_none() {
        return Err(ShareApiError::Bad(
            "this Tessera has nowhere to keep the face key, so faces cannot be turned on".into(),
        ));
    }
    let s = st.clone();
    let out =
        blocking(move || {
            match faces_wait_for(s.store.as_ref())? {
                Some("region") => {
                    return Err(tessera_core::Error::InvalidData(
                        "say where you live first: the law there decides whether faces may start"
                            .into(),
                    ))
                }
                Some(_) => return Err(tessera_core::Error::InvalidData(
                    "in Illinois, confirm first that the consent of the people in your photos is \
                     yours to get"
                        .into(),
                )),
                None => {}
            }
            s.store.turn_faces_on()?;
            if s.face_detector().is_none() {
                s.set_face_loading(true);
                let outcome = start(&s);
                s.set_face_loading(false);
                match outcome {
                    Ok(true) => started(&s),
                    Ok(false) => {}
                    Err(e) => {
                        return Err(tessera_core::Error::InvalidData(format!(
                            "{e}; faces are on but paused until it does — try again"
                        )))
                    }
                }
            }
            describe(&s)
        })
        .await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Agree {
    /// The version of the text the owner was shown — so agreeing to a page
    /// that was stale when they pressed the button agrees to nothing.
    version: String,
}

/// The owner agreed to share people: recorded once, and kept until faces
/// are turned off.
async fn agree(State(st): State<AppState>, Json(req): Json<Agree>) -> ApiResult<Json<Value>> {
    if req.version != consent_version() {
        return Err(ShareApiError::Bad(
            "the text changed since it was shown; read it again".into(),
        ));
    }
    let s = st.clone();
    let out = blocking(move || {
        if !tessera_core::faces_on(s.store.as_ref())? {
            return Err(tessera_core::Error::InvalidData(
                "faces are off: turn them on first".into(),
            ));
        }
        if s.store.face_consent()?.is_none() {
            s.store.record_face_consent(&consent_version())?;
        }
        describe(&s)
    })
    .await?;
    Ok(Json(out))
}

/// The owner turned faces off: stop the pass, then destroy everything it
/// made. They stay off until turned on again.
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
            // Again, under the lock: a start that loaded meanwhile set it.
            s.set_face_detector(None);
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

#[derive(Deserialize)]
struct Region {
    region: String,
}

/// Where the owner lives — asked once, changeable. Faces start once it is
/// known, unless the law there needs the owner to take on the consent of
/// the people in their photos first; a move there stops them until then.
async fn set_region(State(st): State<AppState>, Json(req): Json<Region>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    let out = blocking(move || {
        s.store.set_owner_region(req.region.trim())?;
        match faces_wait_for(s.store.as_ref())? {
            Some(_) => {
                // Stopped under the pass lock, so no batch writes a face
                // after this.
                s.set_face_detector(None);
                let _pass = s.face_pass.lock().unwrap_or_else(|e| e.into_inner());
                s.set_face_detector(None);
            }
            None => {
                if s.store.faces_turned_off()?.is_none()
                    && s.face_detector().is_none()
                    && s.face_loader.is_some()
                    && !s.face_loading()
                {
                    start_in_background(&s);
                }
            }
        }
        describe(&s)
    })
    .await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Responsible {
    /// The version of the text the owner was shown.
    version: String,
}

/// In Illinois: the owner confirms that getting the consent of the people in
/// their photos is theirs to do — and faces start.
async fn responsible(
    State(st): State<AppState>,
    Json(req): Json<Responsible>,
) -> ApiResult<Json<Value>> {
    if req.version != responsibility_version() {
        return Err(ShareApiError::Bad(
            "the text changed since it was shown; read it again".into(),
        ));
    }
    let s = st.clone();
    let out = blocking(move || {
        let needed = s
            .store
            .owner_region()?
            .is_some_and(|r| tessera_core::region::needs_responsibility(&r));
        if !needed {
            return Err(tessera_core::Error::InvalidData(
                "where you live, faces do not wait for this".into(),
            ));
        }
        if s.store.faces_responsibility()?.is_none() {
            s.store
                .record_faces_responsibility(&responsibility_version())?;
        }
        if s.store.faces_turned_off()?.is_none() && s.face_detector().is_none() {
            start_in_background(&s);
        }
        describe(&s)
    })
    .await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Retention {
    years: u32,
}

/// How long templates of people never named are kept: one year or three.
async fn set_retention(
    State(st): State<AppState>,
    Json(req): Json<Retention>,
) -> ApiResult<Json<Value>> {
    let s = st.clone();
    let out = blocking(move || {
        s.store.set_retention_years(req.years)?;
        let gone = keep_schedule_once(&s)?;
        let mut out = describe(&s)?;
        out["expired"] = json!(gone);
        Ok(out)
    })
    .await?;
    Ok(Json(out))
}

/// Destroy the faces of people never named, past the retention period.
/// Under the pass lock, so a batch finding one of them again is not undone.
fn keep_schedule_once(st: &AppState) -> tessera_core::Result<u64> {
    let years = st.store.retention_years()? as i64;
    let before = Timestamp(Timestamp::now().0 - years * 365 * 24 * 3600 * 1000);
    let gone = {
        let _pass = st.face_pass.lock().unwrap_or_else(|e| e.into_inner());
        st.store.expire_unnamed_faces(before)?
    };
    if gone > 0 {
        let _ = st.store.checkpoint();
        if let Ok(mut cache) = st.enrichment.lock() {
            *cache = None;
        }
    }
    Ok(gone)
}

/// Keep the retention schedule: at start, and every six hours.
pub fn keep_schedule(st: &AppState) {
    let st = st.clone();
    std::thread::spawn(move || loop {
        match keep_schedule_once(&st) {
            Ok(0) => {}
            Ok(n) => eprintln!(
                "  destroyed {n} face template(s) of people never named, past the retention period"
            ),
            Err(e) => eprintln!("  the face retention schedule could not run ({e})"),
        }
        std::thread::sleep(std::time::Duration::from_secs(6 * 3600));
    });
}

/// Forget one person completely, at the owner's word — someone asked to
/// be, or the owner chose to.
async fn forget_person(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    let out = blocking(move || {
        let gone = {
            let _pass = s.face_pass.lock().unwrap_or_else(|e| e.into_inner());
            s.store.forget_person(id)?
        };
        let _ = s.store.checkpoint();
        if let Ok(mut cache) = s.enrichment.lock() {
            *cache = None;
        }
        Ok(json!({ "forgotten": gone }))
    })
    .await?;
    // Shares by person just changed what they hold.
    st.relay.nudge();
    Ok(Json(out))
}

/// Everything the library knows about one person, for them: their name,
/// which photos show them, whose hubs are theirs, which shares take them in.
/// Never their face templates or where their face is in a photo.
async fn export_person(
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<axum::response::Response> {
    let s = st.clone();
    let out = blocking(move || {
        let named = s
            .store
            .named_people()?
            .into_iter()
            .find(|p| p.cluster_id == id);
        let faces = s.store.person_faces(id)?;
        if named.is_none() && faces.is_empty() {
            return Ok(None);
        }
        let mut photos = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for f in &faces {
            if !seen.insert(f.photo_id) {
                continue;
            }
            if let Some(p) = s.store.get_photo(f.photo_id)? {
                photos.push(json!({
                    "file": p.file_path,
                    "taken_at": p.taken_at.map(|t| t.0),
                    "confirmed_them": f.confirmed,
                }));
            }
        }
        let key = named.as_ref().map(|n| n.key.clone());
        let mut hubs = Vec::new();
        let mut shares = Vec::new();
        if let Some(key) = &key {
            for a in s.store.peer_anchors()? {
                if a.person.as_ref().is_some_and(|p| &p.key == key) {
                    if let Some(peer) = s.store.get_peer(a.peer)? {
                        hubs.push(peer.name);
                    }
                }
            }
            for share in s.store.list_shares()? {
                if share.revoked_at.is_none()
                    && share
                        .scope
                        .include
                        .iter()
                        .any(|sel| sel.person.as_deref() == Some(key.as_str()))
                {
                    shares.push(share.name);
                }
            }
        }
        Ok(Some(json!({
            "exported_at": Timestamp::now().0,
            "name": named.map(|n| n.name),
            "photos": photos,
            "hubs_said_to_be_theirs": hubs,
            "shares_that_take_them_in": shares,
            "not_included": "Face templates and where faces are in photos are never exported.",
        })))
    })
    .await?;
    let Some(out) = out else {
        return Err(ShareApiError::NotFound(format!("person {id}")));
    };
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"person-{id}.json\""),
            ),
        ],
        serde_json::to_string_pretty(&out).unwrap_or_default(),
    )
        .into_response())
}
