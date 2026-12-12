//! Brains, in the daemon: what does each AI capability, and how the owner
//! adds, tests, assigns and removes them.
//!
//! Tessera has no AI of its own and never fetches a model by itself. At
//! start, [`apply`] reads what the owner chose and fills each capability's
//! slot: a service at once, and a local model in the background **from disk
//! only**. A local model that is not on this computer stays missing until
//! the owner asks for it to be fetched ([`fetch`]), on a screen that showed
//! them its size, licence and publisher first.
//!
//! A brain off this computer is held to two rules, both enforced here and
//! not only in the interface:
//!
//! 1. It is given a capability only with the current
//!    [`CLOUD_WARNING`](tessera_core::CLOUD_WARNING) accepted: the request
//!    must carry its version.
//! 2. It is given only the photos the owner ticked: the store's work lists
//!    for that capability leave the rest out (`SqliteStore::set_reach`), and
//!    every photo handed to it is recorded (`passes::recorder`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_ai::apps::App;
use tessera_ai::service::Need;
use tessera_ai::{Service, ServiceCaptioner, ServiceReader, ServiceTagger};
use tessera_core::{
    warning_for, warning_version, AiBrain, AiBrainStore, Assignment, Capability, NewAiBrain, Reach,
    ServiceApi, Timestamp,
};

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// Local models this build can run
// ---------------------------------------------------------------------------

/// A local model Tessera knows how to run.
pub struct Family {
    /// Its id, as stored.
    pub id: &'static str,
    /// Its name.
    pub name: &'static str,
    /// Who publishes it.
    pub publisher: &'static str,
    /// What it can do here.
    pub does: &'static [Capability],
    /// How much it downloads.
    pub size: &'static str,
    /// Its licence, in a word or two.
    pub licence: &'static str,
    /// Where to read about it, licence included.
    pub page: &'static str,
    /// Whether this build of Tessera can run it.
    pub built: bool,
}

/// Every local model Tessera knows, built in or not.
pub fn families() -> Vec<Family> {
    vec![
        Family {
            id: "moondream",
            name: "Moondream 2",
            publisher: "vikhyatk (quantized by santiagomed)",
            does: &[Capability::Descriptions],
            size: "1.6 GB",
            licence: "Apache-2.0",
            page: "https://huggingface.co/vikhyatk/moondream2",
            built: cfg!(feature = "moondream"),
        },
        Family {
            id: "ocrs",
            name: "ocrs text reader",
            publisher: "Robert Knight",
            does: &[Capability::Text],
            size: "20 MB",
            licence: "see its page",
            page: "https://github.com/robertknight/ocrs-models",
            built: cfg!(feature = "ocr"),
        },
        Family {
            id: "clip",
            name: "CLIP ViT-B/32",
            publisher: "OpenAI",
            does: &[Capability::Search, Capability::Tags],
            size: "600 MB",
            licence: "MIT",
            page: "https://huggingface.co/openai/clip-vit-base-patch32",
            built: cfg!(feature = "clip"),
        },
        Family {
            id: "yunet-sface",
            name: "YuNet + SFace",
            publisher: "OpenCV model zoo",
            does: &[Capability::Faces],
            size: "39 MB",
            licence: "MIT (YuNet), Apache-2.0 (SFace)",
            page: "https://github.com/opencv/opencv_zoo",
            built: cfg!(feature = "faces"),
        },
        Family {
            id: "sd15",
            name: "Stable Diffusion 1.5, with inpainting",
            publisher: "Runway, now stable-diffusion-v1-5",
            does: &[Capability::Painting],
            size: "3.8 GB",
            licence: "CreativeML OpenRAIL-M (use restrictions)",
            page: "https://huggingface.co/stable-diffusion-v1-5/stable-diffusion-v1-5",
            built: cfg!(feature = "studio"),
        },
    ]
}

fn family(id: &str) -> Option<Family> {
    families().into_iter().find(|f| f.id == id)
}

/// Whether a local model's files are on this computer. Looks; never fetches.
fn present(id: &str) -> bool {
    match id {
        #[cfg(feature = "clip")]
        "clip" => tessera_ai::ClipEmbedder::present(),
        #[cfg(feature = "moondream")]
        "moondream" => tessera_ai::MoondreamCaptioner::present(),
        #[cfg(feature = "ocr")]
        "ocrs" => tessera_ai::OcrsReader::present(),
        #[cfg(feature = "faces")]
        "yunet-sface" => tessera_ai::YunetSfaceDetector::present(),
        #[cfg(feature = "studio")]
        "sd15" => tessera_ai::DiffusionStudio::present(),
        _ => false,
    }
}

/// A local model, loaded, as the providers it fills.
#[derive(Default)]
struct Loaded {
    embedder: Option<Arc<dyn tessera_ai::Embedder + Send + Sync>>,
    tagger: Option<Arc<dyn tessera_ai::ObjectDetector + Send + Sync>>,
    captioner: Option<Arc<dyn tessera_ai::Captioner + Send + Sync>>,
    reader: Option<Arc<dyn tessera_ai::OcrReader + Send + Sync>>,
    faces: Option<crate::state::FaceLoader>,
    studio: Option<Arc<dyn tessera_ai::Studio>>,
    words: Option<Arc<dyn tessera_ai::TextEmbedder>>,
}

/// Load a local model. The models' own loaders fetch what is missing, so
/// this is only ever called for one the owner asked to have fetched, or
/// one [`present`] found on disk.
fn load(id: &str) -> Result<Loaded, String> {
    match id {
        #[cfg(feature = "clip")]
        "clip" => {
            let clip: Arc<dyn tessera_ai::Embedder + Send + Sync> =
                Arc::new(tessera_ai::ClipEmbedder::load().map_err(|e| e.to_string())?);
            Ok(Loaded {
                tagger: Some(Arc::new(
                    tessera_ai::EmbeddingTagger::new(clip.clone()).map_err(|e| e.to_string())?,
                )),
                embedder: Some(clip),
                ..Loaded::default()
            })
        }
        #[cfg(feature = "moondream")]
        "moondream" => Ok(Loaded {
            captioner: Some(Arc::new(
                tessera_ai::MoondreamCaptioner::load().map_err(|e| e.to_string())?,
            )),
            ..Loaded::default()
        }),
        #[cfg(feature = "ocr")]
        "ocrs" => Ok(Loaded {
            reader: Some(Arc::new(
                tessera_ai::OcrsReader::load().map_err(|e| e.to_string())?,
            )),
            ..Loaded::default()
        }),
        #[cfg(feature = "faces")]
        "yunet-sface" => {
            // Fetched (when asked) and checked now; loaded again by the face
            // pass when it starts, which owns the detector's lifetime.
            tessera_ai::YunetSfaceDetector::load().map_err(|e| e.to_string())?;
            Ok(Loaded {
                faces: Some(Arc::new(|| {
                    let detector: Arc<dyn tessera_ai::FaceDetector + Send + Sync> =
                        Arc::new(tessera_ai::YunetSfaceDetector::load()?);
                    Ok(detector)
                })),
                ..Loaded::default()
            })
        }
        #[cfg(feature = "studio")]
        "sd15" => {
            // Fetched and checked now when asked; loaded into memory the
            // first time a painting is asked for.
            tessera_ai::DiffusionStudio::fetch().map_err(|e| e.to_string())?;
            Ok(Loaded {
                studio: Some(Arc::new(tessera_ai::DiffusionStudio::new())),
                ..Loaded::default()
            })
        }
        other => Err(format!("this build of Tessera cannot run {other}")),
    }
}

// ---------------------------------------------------------------------------
// What is running
// ---------------------------------------------------------------------------

/// How a capability's brain is doing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Status {
    /// Loading from disk.
    Loading,
    /// Doing the work.
    Ready,
    /// A local model whose files are not on this computer.
    Missing,
    /// It did not start, and why.
    Failed(String),
}

impl Status {
    fn as_str(&self) -> &'static str {
        match self {
            Status::Loading => "loading",
            Status::Ready => "ready",
            Status::Missing => "missing",
            Status::Failed(_) => "failed",
        }
    }
}

#[derive(Clone)]
struct Doing {
    brain: AiBrain,
    status: Status,
    service: Option<Arc<Service>>,
}

/// The brains doing something now, and the local models being fetched.
#[derive(Clone, Default)]
pub struct Running {
    doing: Arc<Mutex<HashMap<Capability, Doing>>>,
    fetching: Arc<Mutex<HashMap<String, Option<String>>>>,
    /// Subscription sign-ins under way, by app (see `apps`).
    signing_in: Arc<Mutex<HashMap<&'static str, Pending>>>,
    /// Bumped by every [`apply`], so a slow load from an earlier one does
    /// not fill a slot the owner has since emptied.
    generation: Arc<AtomicU64>,
}

impl Running {
    /// The brain `capability`'s photos are being sent to, when it is off
    /// this computer: what the passes record each photo against.
    pub fn sending(&self, capability: Capability) -> Option<AiBrain> {
        self.doing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&capability)
            .map(|d| d.brain.clone())
            .filter(|b| b.locality.leaves())
    }

    /// Whether any capability's brain is off this computer.
    pub fn any_off_this_computer(&self) -> bool {
        Capability::ALL.iter().any(|c| self.sending(*c).is_some())
    }

    fn set(&self, capability: Capability, doing: Option<Doing>) {
        let mut held = self.doing.lock().unwrap_or_else(|e| e.into_inner());
        match doing {
            Some(d) => held.insert(capability, d),
            None => held.remove(&capability),
        };
    }

    fn status(&self, capability: Capability, generation: u64, status: Status) {
        if self.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Some(d) = self
            .doing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&capability)
        {
            d.status = status;
        }
    }

    fn get(&self, capability: Capability) -> Option<Doing> {
        self.doing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&capability)
            .cloned()
    }
}

/// Put a capability's provider in place, or take it away.
fn fill(st: &AppState, capability: Capability, loaded: Option<&Loaded>) {
    match capability {
        Capability::Search => {
            st.embedder.set(loaded.and_then(|l| l.embedder.clone()));
            st.words.set(loaded.and_then(|l| l.words.clone()));
        }
        Capability::Tags => st.objects.set(loaded.and_then(|l| l.tagger.clone())),
        Capability::Descriptions => st.captioner.set(loaded.and_then(|l| l.captioner.clone())),
        Capability::Text => st.ocr.set(loaded.and_then(|l| l.reader.clone())),
        Capability::Faces => {
            let loader = loaded.and_then(|l| l.faces.clone());
            if loader.is_none() {
                // The pass stops; what it found stays until the owner
                // deletes it on the Faces screen.
                st.set_face_detector(None);
            }
            st.set_face_loader(loader);
        }
        Capability::Painting => st.workshop.set_studio(
            loaded
                .and_then(|l| l.studio.clone())
                .unwrap_or_else(|| Arc::new(tessera_ai::PixelStudio::new())),
        ),
    }
}

/// The key already kept for a service at this address, and where: what
/// lets a second brain at the same provider be added without the key
/// being typed again.
fn kept_key(
    st: &AppState,
    api: ServiceApi,
    endpoint: &str,
) -> Option<(String, zeroize::Zeroizing<String>)> {
    let endpoint = endpoint.trim().trim_end_matches('/');
    let keys = st.secrets.as_ref()?;
    st.store
        .list_brains()
        .ok()?
        .into_iter()
        .filter(|b| b.api == Some(api) && b.endpoint.as_deref() == Some(endpoint))
        .filter_map(|b| b.key_id)
        .find_map(|id| Some((id.clone(), keys.load_hex(&id).ok()??)))
}

/// A service brain, ready to ask.
fn service(st: &AppState, brain: &AiBrain) -> Result<Arc<Service>, String> {
    let api = brain.api.ok_or("not a service")?;
    if api == ServiceApi::App {
        let app =
            App::parse(brain.endpoint.as_deref().unwrap_or_default()).map_err(|e| e.to_string())?;
        let program = app
            .find()
            .ok_or_else(|| format!("`{}` is no longer installed", app.program()))?;
        let home = app_home(st, app);
        app.signed_in(&program, &home).map_err(|e| e.to_string())?;
        return Ok(Arc::new(Service::through(
            app,
            program,
            home,
            brain.model.as_deref().unwrap_or_default(),
        )));
    }
    let key = match (&brain.key_id, &st.secrets) {
        (Some(id), Some(keys)) => keys
            .load_hex(id)
            .map_err(|e| format!("its key could not be read from {}: {e}", keys.place()))?,
        (Some(_), None) => return Err("there is nowhere to read its key from".into()),
        (None, _) => None,
    };
    Service::new(
        api,
        brain.endpoint.as_deref().unwrap_or_default(),
        brain.model.as_deref().unwrap_or_default(),
        key,
    )
    .map(Arc::new)
    .map_err(|e| e.to_string())
}

/// Read what the owner chose and put it to work.
///
/// Services are ready at once. Local models load in the background, from
/// disk only; one whose files are missing is marked so and left alone.
pub fn apply(st: &AppState) {
    let generation = st.brains.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let (assignments, brains) = match (st.store.assignments(), st.store.list_brains()) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("  brains could not be read: {e}");
            return;
        }
    };
    let mut local: HashMap<String, Vec<Capability>> = HashMap::new();
    // One client per service brain, whatever it does: one back-off when it
    // fails, one place its trouble is read from.
    let mut services: HashMap<i64, Result<Arc<Service>, String>> = HashMap::new();
    for capability in Capability::ALL {
        let chosen = assignments
            .iter()
            .find(|a| a.capability == capability)
            .and_then(|a| Some((a, brains.iter().find(|b| b.id == a.brain)?)));
        let Some((assignment, brain)) = chosen else {
            fill(st, capability, None);
            st.store.set_reach(capability, None);
            st.brains.set(capability, None);
            continue;
        };
        // What it may be given: everything, on this computer.
        st.store.set_reach(
            capability,
            brain.locality.leaves().then_some(assignment.reach),
        );
        if let Some(id) = &brain.family {
            st.brains.set(
                capability,
                Some(Doing {
                    brain: brain.clone(),
                    status: Status::Loading,
                    service: None,
                }),
            );
            local.entry(id.clone()).or_default().push(capability);
            continue;
        }
        let made = services
            .entry(brain.id)
            .or_insert_with(|| service(st, brain))
            .clone();
        let (status, svc) = match made {
            Ok(svc) => {
                let loaded = Loaded {
                    captioner: Some(Arc::new(ServiceCaptioner(svc.clone()))),
                    reader: Some(Arc::new(ServiceReader(svc.clone()))),
                    tagger: Some(Arc::new(ServiceTagger::new(svc.clone()))),
                    words: Some(Arc::new(tessera_ai::ServiceTextEmbedder::new(svc.clone()))),
                    ..Loaded::default()
                };
                fill(st, capability, Some(&loaded));
                (Status::Ready, Some(svc))
            }
            Err(why) => {
                fill(st, capability, None);
                (Status::Failed(why), None)
            }
        };
        st.brains.set(
            capability,
            Some(Doing {
                brain: brain.clone(),
                status,
                service: svc,
            }),
        );
    }
    crate::providers::adopt(st);
    forget_tally(st);
    st.nudge_enrichment();

    if local.is_empty() {
        return;
    }
    let st = st.clone();
    std::thread::spawn(move || {
        for (id, capabilities) in local {
            if !present(&id) {
                for c in &capabilities {
                    st.brains.status(*c, generation, Status::Missing);
                }
                continue;
            }
            match load(&id) {
                Ok(loaded) if st.brains.generation.load(Ordering::SeqCst) == generation => {
                    for c in &capabilities {
                        fill(&st, *c, Some(&loaded));
                        st.brains.status(*c, generation, Status::Ready);
                    }
                    if capabilities.contains(&Capability::Faces) {
                        crate::faces::resume(&st);
                    }
                }
                Ok(_) => return,
                Err(why) => {
                    eprintln!("  {id} did not load: {why}");
                    for c in &capabilities {
                        st.brains
                            .status(*c, generation, Status::Failed(why.clone()));
                    }
                }
            }
        }
        crate::providers::adopt(&st);
        forget_tally(&st);
        st.nudge_enrichment();
    });
}

/// The enrichment tally is held for a few seconds; what is pending has just
/// changed, so the next one asked for is counted afresh.
fn forget_tally(st: &AppState) {
    if let Ok(mut held) = st.enrichment.lock() {
        *held = None;
    }
}

/// Fetch a local model the owner asked for, from its publisher, then put
/// it to work. The only way a model ever reaches this computer.
pub fn fetch(st: &AppState, id: &str) -> Result<(), String> {
    let f = family(id).ok_or("no such model")?;
    if !f.built {
        return Err(format!("this build of Tessera cannot run {}", f.name));
    }
    {
        let mut fetching = st.brains.fetching.lock().unwrap_or_else(|e| e.into_inner());
        if fetching.get(id) == Some(&None) {
            return Ok(());
        }
        fetching.insert(id.to_string(), None);
    }
    let (st, id) = (st.clone(), id.to_string());
    std::thread::spawn(move || {
        let result = load(&id);
        let mut fetching = st.brains.fetching.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(_) => {
                fetching.remove(&id);
                drop(fetching);
                apply(&st);
            }
            Err(why) => {
                fetching.insert(id, Some(why));
            }
        }
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/brains", get(overview).post(add))
        .route("/api/brains/:id", delete(remove))
        .route("/api/brains/:id/test", post(test))
        .route("/api/brains/:id/warning", get(warning))
        .route("/api/brains/fetch/:family", post(start_fetch))
        .route("/api/brains/sign-in", post(sign_in))
        .route("/api/brains/apps", get(apps))
        .route(
            "/api/brains/apps/:app",
            post(app_sign_in).delete(app_sign_out),
        )
        .route("/api/brains/apps/:app/code", post(app_code))
        .route("/api/brains/assign", put(assign))
        .route("/api/brains/assign/:capability", delete(unassign))
}

fn bad(msg: impl Into<String>) -> ShareApiError {
    ShareApiError::Bad(msg.into())
}

fn brain_json(st: &AppState, b: &AiBrain) -> Value {
    let does: Vec<&str> = match &b.family {
        Some(id) => family(id)
            .map(|f| f.does.iter().map(|c| c.as_str()).collect())
            .unwrap_or_default(),
        None => Capability::ALL
            .iter()
            .filter(|c| b.api.is_some_and(|api| c.by_api(api)))
            .map(|c| c.as_str())
            .collect(),
    };
    let problem = Capability::ALL.iter().find_map(|c| {
        st.brains
            .get(*c)
            .filter(|d| d.brain.id == b.id)
            .and_then(|d| d.service)
            .and_then(|s| s.problem())
    });
    json!({
        "id": b.id,
        "name": b.name,
        "family": b.family,
        "api": b.api,
        "endpoint": b.endpoint,
        "model": b.model,
        "has_key": b.key_id.is_some(),
        "locality": b.locality,
        "destination": b.destination,
        "does": does,
        "present": b.family.as_deref().map(present),
        "problem": problem,
        "created_at": b.created_at,
    })
}

async fn overview(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    blocking(move || {
        let brains = s.store.list_brains()?;
        let assignments = s.store.assignments()?;
        let fetching = s
            .brains
            .fetching
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let capabilities: Vec<Value> = Capability::ALL
            .iter()
            .map(|c| {
                let assigned = assignments.iter().find(|a| a.capability == *c);
                let doing = s.brains.get(*c);
                Ok(json!({
                    "capability": c,
                    "brain": assigned.map(|a| a.brain),
                    "status": doing.as_ref().map(|d| d.status.as_str()),
                    "problem": doing.as_ref().and_then(|d| match &d.status {
                        Status::Failed(why) => Some(why.clone()),
                        _ => d.service.as_ref().and_then(|s| s.problem()),
                    }),
                    "reach": assigned.map(|a| a.reach),
                    "warned_at": assigned.and_then(|a| a.warned_at),
                    "held_back": match doing.as_ref().map(|d| d.brain.locality.leaves()) {
                        Some(true) => s.store.held_back(*c)?,
                        _ => 0,
                    },
                    "by_service": c.by_service(),
                }))
            })
            .collect::<tessera_core::Result<_>>()?;
        let families: Vec<Value> = families()
            .into_iter()
            .map(|f| {
                json!({
                    "id": f.id,
                    "name": f.name,
                    "publisher": f.publisher,
                    "does": f.does,
                    "size": f.size,
                    "licence": f.licence,
                    "page": f.page,
                    "built": f.built,
                    "present": f.built && present(f.id),
                    "fetching": fetching.get(f.id).map(|e| e.is_none()).unwrap_or(false),
                    "fetch_failed": fetching.get(f.id).cloned().flatten(),
                })
            })
            .collect();
        Ok(Json(json!({
            "capabilities": capabilities,
            "brains": brains.iter().map(|b| brain_json(&s, b)).collect::<Vec<_>>(),
            "families": families,
            "sent": s.store.send_tallies()?,
            "off_this_computer": s.brains.any_off_this_computer(),
            "keys_place": s.secrets.as_ref().map(|k| k.place()),
            "providers": tessera_ai::providers::providers(),
        })))
    })
    .await
}

#[derive(Deserialize)]
struct SignIn {
    api: ServiceApi,
    endpoint: String,
    #[serde(default)]
    key: Option<String>,
}

/// Sign in to a provider: check the key with it and list the models the
/// key may use. Sends the key to the provider and nothing else; keeps
/// nothing: the key is kept only when a brain is added.
async fn sign_in(State(st): State<AppState>, Json(req): Json<SignIn>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let typed = req.key.as_deref().map(str::trim).filter(|k| !k.is_empty());
        // No key typed: use the one already given for this address, if any.
        // One sign-in serves every brain at a provider.
        let kept = match typed {
            Some(_) => None,
            None => kept_key(&st, req.api, &req.endpoint),
        };
        let key = typed.or(kept.as_ref().map(|(_, k)| k.as_str()));
        let found = Service::models(req.api, &req.endpoint, key)?;
        let host = tessera_ai::service::locate(req.api, &req.endpoint, "");
        Ok(Json(json!({
            "models": found.models,
            // False where the provider shows its models to anyone: the key
            // is then unchecked until the brain is first used.
            "key_checked": found.key_checked,
            // From an Ollama server: which models see pictures, make
            // embeddings, think, and which Ollama has retired.
            "about": found.about,
            "used_kept_key": kept.is_some(),
            "locality": host.0,
            "destination": host.1,
        })))
    })
    .await
}

#[derive(Deserialize)]
struct Add {
    #[serde(default)]
    name: Option<String>,
    /// A local model.
    #[serde(default)]
    family: Option<String>,
    /// A service.
    #[serde(default)]
    api: Option<ServiceApi>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    key: Option<String>,
}

/// Add a brain. A local model is only recorded here: fetching it is its
/// own request. A service is found out first: where it runs.
async fn add(State(st): State<AppState>, Json(req): Json<Add>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    blocking(move || {
        let new = match (&req.family, req.api) {
            (Some(id), None) => {
                let f = family(id).ok_or_else(|| {
                    tessera_core::Error::InvalidData(format!("no local model called {id}"))
                })?;
                if !f.built {
                    return Err(tessera_core::Error::InvalidData(format!(
                        "this build of Tessera cannot run {}",
                        f.name
                    )));
                }
                if let Some(existing) = s
                    .store
                    .list_brains()?
                    .into_iter()
                    .find(|b| b.family.as_deref() == Some(id.as_str()))
                {
                    return Ok(Json(brain_json(&s, &existing)));
                }
                NewAiBrain {
                    name: req.name.clone().unwrap_or_else(|| f.name.to_string()),
                    family: Some(id.clone()),
                    destination: "this computer".into(),
                    ..NewAiBrain::default()
                }
            }
            (None, Some(api)) => {
                let endpoint = req.endpoint.clone().unwrap_or_default();
                let model = req.model.clone().unwrap_or_default();
                // Checked before anything is kept.
                if api == ServiceApi::App {
                    let app = App::parse(&endpoint)?;
                    let program = app.find().ok_or_else(|| {
                        tessera_core::Error::InvalidData(format!(
                            "`{}` is not installed on this computer",
                            app.program()
                        ))
                    })?;
                    app.signed_in(&program, &app_home(&s, app))?;
                } else {
                    Service::new(api, &endpoint, &model, None)?;
                }
                let (locality, destination) = tessera_ai::service::locate(api, &endpoint, &model);
                let key = req.key.as_deref().map(str::trim).filter(|k| !k.is_empty());
                let key_id = match key {
                    Some(key) => {
                        let keys = s.secrets.as_ref().ok_or_else(|| {
                            tessera_core::Error::InvalidData(
                                "this Tessera has nowhere safe to keep a key".into(),
                            )
                        })?;
                        let id = format!(
                            "brain-{}",
                            crate::login::random_hex(8)
                                .map_err(|e| tessera_core::Error::InvalidData(e.to_string()))?
                                .as_str()
                        );
                        keys.keep_hex(&id, key).map_err(|e| {
                            tessera_core::Error::InvalidData(format!(
                                "the key could not be kept in {}: {e}",
                                keys.place()
                            ))
                        })?;
                        Some(id)
                    }
                    // None typed: share the key another brain at this
                    // address already has, rather than ask for it again.
                    None => kept_key(&s, api, &endpoint).map(|(id, _)| id),
                };
                NewAiBrain {
                    name: req
                        .name
                        .clone()
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or_else(|| match (api, model.trim()) {
                            (ServiceApi::App, "") => destination.clone(),
                            (_, model) => format!("{model} at {destination}"),
                        }),
                    api: Some(api),
                    endpoint: Some(endpoint.trim().trim_end_matches('/').to_string()),
                    model: Some(model.trim().to_string()),
                    key_id,
                    locality: Some(locality),
                    destination,
                    ..NewAiBrain::default()
                }
            }
            _ => {
                return Err(tessera_core::Error::InvalidData(
                    "a brain is a local model (family) or a service (api, endpoint, model)".into(),
                ))
            }
        };
        let id = s.store.add_brain(&new)?;
        let brain = s
            .store
            .get_brain(id)?
            .ok_or_else(|| tessera_core::Error::not_found("brain", id))?;
        Ok(Json(brain_json(&s, &brain)))
    })
    .await
}

/// Ask a service brain about a picture Tessera draws (never one of the
/// owner's) to see that it answers and can see.
async fn test(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    blocking(move || {
        let brain = s
            .store
            .get_brain(id)?
            .ok_or_else(|| tessera_core::Error::not_found("brain", id))?;
        if brain.is_local() {
            return Ok(Json(json!({ "ok": brain.family.as_deref().map(present) })));
        }
        let svc = service(&s, &brain).map_err(tessera_core::Error::InvalidData)?;
        // A model that looks at pictures answers about the test card; an
        // embedding model cannot, and is tried as what it is.
        match svc.test() {
            Ok(answer) => Ok(Json(json!({ "ok": true, "answer": answer }))),
            Err(looking) => {
                svc.forgive();
                match svc.embed("a red truck at a job site") {
                    Ok(vector) => Ok(Json(json!({ "ok": true, "embeds": vector.len() }))),
                    Err(_) => Err(looking),
                }
            }
        }
    })
    .await
}

/// What the owner must read before `id` is given photos, and what it would
/// be given.
async fn warning(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    blocking(move || {
        let brain = s
            .store
            .get_brain(id)?
            .ok_or_else(|| tessera_core::Error::not_found("brain", id))?;
        Ok(Json(json!({
            "leaves": brain.locality.leaves(),
            "locality": brain.locality,
            "destination": brain.destination,
            "text": warning_for(&brain.destination),
            "version": warning_version(),
            "held": held_counts(&s)?,
        })))
    })
    .await
}

/// How many photos each tick-box in the warning would let go.
fn held_counts(st: &AppState) -> tessera_core::Result<Value> {
    let (ordinary, sensitive, captures, vaulted) = st.store.reach_counts()?;
    Ok(json!({
        "ordinary": ordinary,
        "sensitive": sensitive,
        "screenshots_and_documents": captures,
        "vaulted": vaulted,
    }))
}

async fn start_fetch(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    fetch(&st, &id).map_err(bad)?;
    Ok(Json(json!({ "fetching": id })))
}

#[derive(Deserialize)]
struct Assign {
    capability: Capability,
    brain: i64,
    #[serde(default)]
    sensitive: bool,
    #[serde(default)]
    vaulted: bool,
    /// The version of the warning the owner accepted, for a brain off this
    /// computer.
    #[serde(default)]
    accepted_warning: Option<String>,
}

async fn assign(State(st): State<AppState>, Json(req): Json<Assign>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    let out = blocking(move || {
        let brain = s
            .store
            .get_brain(req.brain)?
            .ok_or_else(|| tessera_core::Error::not_found("brain", req.brain))?;
        let can = match &brain.family {
            Some(id) => family(id).is_some_and(|f| f.does.contains(&req.capability)),
            None => brain.api.is_some_and(|api| req.capability.by_api(api)),
        };
        if !can {
            return Err(tessera_core::Error::InvalidData(format!(
                "{} cannot do {}",
                brain.name,
                req.capability.as_str()
            )));
        }
        // An Ollama server says what its model can do; a model that cannot
        // see is not given photos to look at, and a retired one nothing.
        if let (Some(ServiceApi::Openai), Some(endpoint), Some(model)) =
            (brain.api, &brain.endpoint, &brain.model)
        {
            let need = match req.capability {
                Capability::Search => Need::Embeddings,
                _ => Need::Pictures,
            };
            if let Some(why) = tessera_ai::service::ollama_model(endpoint, model)
                .and_then(|about| about.cannot(need))
            {
                return Err(tessera_core::Error::InvalidData(format!(
                    "{} cannot do {}: {why}",
                    brain.name,
                    req.capability.as_str()
                )));
            }
        }
        let leaves = brain.locality.leaves();
        if leaves && req.accepted_warning.as_deref() != Some(warning_version().as_str()) {
            return Err(tessera_core::Error::InvalidData(format!(
                "warning: photos given to {} leave this computer — read and accept the warning \
                 first (version {})",
                brain.name,
                warning_version()
            )));
        }
        s.store.assign(&Assignment {
            capability: req.capability,
            brain: brain.id,
            reach: if leaves {
                Reach {
                    sensitive: req.sensitive,
                    vaulted: req.vaulted,
                }
            } else {
                Reach::ALL
            },
            warned_at: leaves.then(Timestamp::now),
            warning_version: leaves.then(warning_version),
            assigned_at: Timestamp::now(),
        })?;
        Ok(json!({ "assigned": req.capability, "brain": brain.id }))
    })
    .await?;
    apply(&st);
    Ok(Json(out))
}

async fn unassign(
    State(st): State<AppState>,
    Path(capability): Path<String>,
) -> ApiResult<Json<Value>> {
    let capability = Capability::parse(&capability).map_err(|e| bad(e.to_string()))?;
    let s = st.clone();
    let removed = blocking(move || s.store.unassign(capability)).await?;
    apply(&st);
    Ok(Json(json!({ "removed": removed })))
}

/// Forget a brain: what it did stops, its key is destroyed. What it already
/// found stays, and so does the record of what was sent to it.
async fn remove(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let s = st.clone();
    let removed = blocking(move || {
        let Some(brain) = s.store.get_brain(id)? else {
            return Ok(false);
        };
        let shared = s
            .store
            .list_brains()?
            .iter()
            .any(|b| b.id != brain.id && b.key_id == brain.key_id);
        if let (Some(key), Some(keys), false) = (&brain.key_id, &s.secrets, shared) {
            keys.destroy(key).map_err(|e| {
                tessera_core::Error::InvalidData(format!(
                    "its key could not be removed from {}: {e}",
                    keys.place()
                ))
            })?;
        }
        s.store.remove_brain(id)
    })
    .await?;
    apply(&st);
    Ok(Json(json!({ "removed": removed })))
}

// ---------------------------------------------------------------------------
// Subscriptions: signing in to a provider's app, from here, for here
// ---------------------------------------------------------------------------

/// The apps a subscription can be used through.
const APPS: [App; 2] = [App::ClaudeCode, App::Codex];

/// A sign-in that has been started and not yet finished.
#[derive(Default)]
struct Pending {
    /// The web address the app said to open.
    url: Option<String>,
    /// The one-time code the app said to type there (Codex).
    code: Option<String>,
    /// Where a code from the web is pasted back (Claude Code).
    stdin: Option<std::process::ChildStdin>,
    /// Why it ended without signing in, when it did.
    failed: Option<String>,
    /// Set to stop it: the owner cancelled, or started over.
    stop: Arc<std::sync::atomic::AtomicBool>,
}

/// Tessera's private home for an app: its sign-in here is its own, and
/// nobody else on this computer can open it.
fn app_home(st: &AppState, app: App) -> std::path::PathBuf {
    let home = st.apps_dir.join(app.id());
    let _ = private_dir(&st.apps_dir);
    let _ = private_dir(&home);
    home
}

/// Stop a sign-in that is under way, if one is.
fn stop_sign_in(st: &AppState, app: App) {
    if let Some(p) = st
        .brains
        .signing_in
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(app.id())
    {
        p.stop.store(true, Ordering::SeqCst);
    }
}

fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn app_json(st: &AppState, app: App) -> Value {
    let program = app.find();
    let signed_in = program
        .as_ref()
        .and_then(|p| app.signed_in(p, &app_home(st, app)).ok());
    let held = st
        .brains
        .signing_in
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let pending = held.get(app.id());
    json!({
        "id": app.id(),
        "installed": program.is_some(),
        "signed_in": signed_in,
        // Whether each question can be confined to its one picture by the
        // operating system. Without it Codex is not run at all.
        "confined": tessera_ai::apps::sandbox().is_some(),
        "takes_a_code": app.takes_a_code(),
        "pending": pending.filter(|p| p.failed.is_none()).map(|p| json!({
            "url": p.url,
            "code": p.code,
        })),
        "failed": pending.and_then(|p| p.failed.clone()),
    })
}

async fn apps(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    blocking(move || {
        Ok(Json(json!(APPS
            .iter()
            .map(|a| app_json(&st, *a))
            .collect::<Vec<_>>())))
    })
    .await
}

/// Colour and cursor codes out of a line the app meant for a terminal.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // Skip to the letter that ends the sequence.
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Start the app's own sign-in, in Tessera's private home for it, and hand
/// back what it says to do: a web address, and for Codex a code to type
/// there. The owner signs in with the provider in their browser; the app
/// keeps what it is given. Tessera only relays the two.
async fn app_sign_in(
    State(st): State<AppState>,
    Path(app): Path<String>,
) -> ApiResult<Json<Value>> {
    let app = App::parse(&app).map_err(|e| bad(e.to_string()))?;
    let s = st.clone();
    blocking(move || {
        use std::io::BufRead;
        let program = app.find().ok_or_else(|| {
            tessera_core::Error::InvalidData(format!(
                "`{}` is not installed on this computer — install it first",
                app.program()
            ))
        })?;
        // One at a time: starting over ends the one before.
        stop_sign_in(&s, app);
        let home = app_home(&s, app);
        let mut command = app.command(&program, &home);
        command
            .args(app.sign_in_args())
            // The address is shown on the Brains screen, not opened behind it.
            .env("BROWSER", "true")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        // A group of its own: these apps start helpers, and stopping the
        // sign-in has to stop all of them.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().map_err(|e| {
            tessera_core::Error::InvalidData(format!("it could not be started: {e}"))
        })?;
        let pending = Pending {
            stdin: child.stdin.take(),
            ..Pending::default()
        };
        let stop = pending.stop.clone();
        s.brains
            .signing_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(app.id(), pending);

        // Read what it says, from both pipes, for the address and the code.
        let note = move |st: &AppState, line: &str| {
            let line = plain(line);
            let mut held = st
                .brains
                .signing_in
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(p) = held.get_mut(app.id()) else {
                return;
            };
            if p.url.is_none() {
                if let Some(at) = line.find("https://") {
                    p.url = line[at..].split_whitespace().next().map(str::to_string);
                }
            }
            let word = line.trim();
            let codeish = (8..=12).contains(&word.len())
                && word.contains('-')
                && word
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
            if p.code.is_none() && codeish {
                p.code = Some(word.to_string());
            }
        };
        let (out, err) = (child.stdout.take(), child.stderr.take());
        for pipe in [
            out.map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
            err.map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let st = s.clone();
            std::thread::spawn(move || {
                // Claude Code ends its prompt without a newline: split on
                // either, so the address is seen before it waits.
                let mut reader = std::io::BufReader::new(pipe);
                let mut buf = Vec::new();
                while let Ok(n) = reader.read_until(b'\n', &mut buf) {
                    if n == 0 {
                        break;
                    }
                    note(&st, &String::from_utf8_lossy(&buf));
                    buf.clear();
                }
            });
        }
        // And wait for it: signed in, given up on, or out of time.
        let st = s.clone();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let outcome = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break status.success(),
                    Ok(None)
                        if stop.load(Ordering::SeqCst)
                            || started.elapsed() > std::time::Duration::from_secs(16 * 60) =>
                    {
                        // The whole group, then the app itself for good measure.
                        #[cfg(unix)]
                        let _ = std::process::Command::new("kill")
                            .args(["-TERM", "--", &format!("-{}", child.id())])
                            .status();
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(300)),
                    Err(_) => break false,
                }
            };
            if stop.load(Ordering::SeqCst) {
                // Cancelled: whatever replaced it is not this one's to touch.
                return;
            }
            let signed_in = app.signed_in(&program, &app_home(&st, app)).is_ok();
            let mut held = st
                .brains
                .signing_in
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if signed_in {
                held.remove(app.id());
                drop(held);
                apply(&st);
            } else if let Some(p) = held.get_mut(app.id()) {
                p.stdin = None;
                p.failed = Some(if outcome {
                    "the app finished without signing in".into()
                } else {
                    "the sign-in was not completed".into()
                });
            }
        });

        // Give it a moment to say where to go.
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let held = s
                .brains
                .signing_in
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let ready = held.get(app.id()).is_none_or(|p| {
                p.failed.is_some() || (p.url.is_some() && (app.takes_a_code() || p.code.is_some()))
            });
            if ready {
                break;
            }
        }
        Ok(Json(app_json(&s, app)))
    })
    .await
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

/// Hand the app the code its provider showed the owner (Claude Code).
async fn app_code(
    State(st): State<AppState>,
    Path(app): Path<String>,
    Json(req): Json<Code>,
) -> ApiResult<Json<Value>> {
    let app = App::parse(&app).map_err(|e| bad(e.to_string()))?;
    blocking(move || {
        use std::io::Write;
        {
            let mut held = st
                .brains
                .signing_in
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let stdin = held
                .get_mut(app.id())
                .and_then(|p| p.stdin.as_mut())
                .ok_or_else(|| {
                    tessera_core::Error::InvalidData("no sign-in is waiting for a code".into())
                })?;
            writeln!(stdin, "{}", req.code.trim())
                .and_then(|()| stdin.flush())
                .map_err(|e| tessera_core::Error::InvalidData(e.to_string()))?;
        }
        // It checks the code with its provider; wait a little for the answer.
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let held = st
                .brains
                .signing_in
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if held.get(app.id()).is_none_or(|p| p.failed.is_some()) {
                break;
            }
        }
        Ok(Json(app_json(&st, app)))
    })
    .await
}

/// Sign out of Tessera's private home for an app, and remove it. Brains
/// that used it stop; the owner's own sign-in in the same app is untouched.
async fn app_sign_out(
    State(st): State<AppState>,
    Path(app): Path<String>,
) -> ApiResult<Json<Value>> {
    let app = App::parse(&app).map_err(|e| bad(e.to_string()))?;
    let s = st.clone();
    let out = blocking(move || {
        stop_sign_in(&s, app);
        // Let it stop before its home goes from under it.
        std::thread::sleep(std::time::Duration::from_millis(700));
        let home = app_home(&s, app);
        if let Some(program) = app.find() {
            let mut command = app.command(&program, &home);
            command.args(app.sign_out_args());
            let _ = tessera_ai::apps::run(command, std::time::Duration::from_secs(20));
        }
        let _ = std::fs::remove_dir_all(&home);
        Ok(Json(app_json(&s, app)))
    })
    .await?;
    apply(&st);
    Ok(out)
}
