//! Brains, in the daemon: what does each AI capability, and how the owner
//! adds, tests, assigns and removes them.
//!
//! Tessera has no AI of its own and never fetches a model by itself. At
//! start, [`apply`] reads what the owner chose and fills each capability's
//! slot: a service at once, a local model in the background — **from disk
//! only**. A local model that is not on this computer stays missing until
//! the owner asks for it to be fetched ([`fetch`]), on a screen that showed
//! them its size, licence and publisher first.
//!
//! A brain off this computer is held to two rules, both enforced here and
//! not only in the interface:
//!
//! 1. It is given a capability only with the current [`CLOUD_WARNING`]
//!    accepted — the request must carry its version.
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
            name: "Stable Diffusion 1.5",
            publisher: "Runway, now stable-diffusion-v1-5",
            does: &[Capability::Painting],
            size: "2.1 GB",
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
    /// Bumped by every [`apply`], so a slow load from an earlier one does
    /// not fill a slot the owner has since emptied.
    generation: Arc<AtomicU64>,
}

impl Running {
    /// The brain `capability`'s photos are being sent to, when it is off
    /// this computer — what the passes record each photo against.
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

/// Put a capability's provider in place — or take it away.
fn fill(st: &AppState, capability: Capability, loaded: Option<&Loaded>) {
    match capability {
        Capability::Search => st.embedder.set(loaded.and_then(|l| l.embedder.clone())),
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

/// A service brain, ready to ask.
fn service(st: &AppState, brain: &AiBrain) -> Result<Arc<Service>, String> {
    let api = brain.api.ok_or("not a service")?;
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
        // What it may be given — everything, on this computer.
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
            .filter(|c| c.by_service())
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
/// nothing — the key is kept only when a brain is added.
async fn sign_in(Json(req): Json<SignIn>) -> ApiResult<Json<Value>> {
    blocking(move || {
        let key = req.key.as_deref().map(str::trim).filter(|k| !k.is_empty());
        let found = Service::models(req.api, &req.endpoint, key)?;
        let host = tessera_ai::service::locate(req.api, &req.endpoint, "");
        Ok(Json(json!({
            "models": found.models,
            // False where the provider shows its models to anyone: the key
            // is then unchecked until the brain is first used.
            "key_checked": found.key_checked,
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

/// Add a brain. A local model is only recorded here — fetching it is its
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
                Service::new(api, &endpoint, &model, None)?;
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
                    None => None,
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

/// Ask a service brain about a picture Tessera draws — never one of the
/// owner's — to see that it answers and can see.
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
        let answer = svc.test()?;
        Ok(Json(json!({ "ok": true, "answer": answer })))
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
            None => req.capability.by_service(),
        };
        if !can {
            return Err(tessera_core::Error::InvalidData(format!(
                "{} cannot do {}",
                brain.name,
                req.capability.as_str()
            )));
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
        if let (Some(key), Some(keys)) = (&brain.key_id, &s.secrets) {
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
