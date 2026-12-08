//! Shared daemon state.

use std::sync::Arc;

use tokio::sync::broadcast;

use tessera_ai::{
    AppearanceAnalyzer, Captioner, Embedder, FaceDetector, ObjectDetector, OcrReader, PixelAnalyzer,
};
use tessera_index::ThumbnailCache;
use tessera_store::SqliteStore;

use crate::enrich::Enricher;
use crate::events::ServerEvent;
use crate::mcp::McpSessions;
use crate::workshop::Workshop;

/// Where the hub's key is kept in the library's own settings.
const HUB_KEY: &str = "hub_key";

/// A provider that can be swapped while the daemon runs — or be absent.
///
/// Every AI capability sits in one of these: empty until the owner adds a
/// brain for it, filled the moment they do, emptied when they take it away.
/// Readers take a clone of what is there, so a pass already under way
/// finishes its batch with the provider it started with.
pub struct Slot<T: ?Sized>(Arc<std::sync::RwLock<Option<Arc<T>>>>);

impl<T: ?Sized> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: ?Sized> Default for Slot<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: ?Sized> Slot<T> {
    /// A slot holding `provider`.
    pub fn with(provider: Arc<T>) -> Self {
        let slot = Self::default();
        slot.set(Some(provider));
        slot
    }

    /// What is in it now.
    pub fn get(&self) -> Option<Arc<T>> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Put `provider` in, or empty it.
    pub fn set(&self, provider: Option<Arc<T>>) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = provider;
    }
}

/// State handed to every request handler. Cheap to clone (`Arc`s, a channel
/// handle, and a small cache handle).
/// Makes the real face detector — loading, and on first use downloading,
/// its models. Called at start unless the owner turned faces off, and when
/// they turn them on.
pub type FaceLoader =
    Arc<dyn Fn() -> tessera_core::Result<Arc<dyn FaceDetector + Send + Sync>> + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    /// The library store. Blocking DB calls are offloaded via `spawn_blocking`.
    pub store: Arc<SqliteStore>,
    /// Broadcast channel carrying live server events (scan progress, etc.).
    pub events: broadcast::Sender<ServerEvent>,
    /// Live MCP-over-HTTP sessions (spec §8) — who is connected, as what.
    pub mcp: McpSessions,
    /// The enrichment worker, once it has been started. Handlers nudge it
    /// rather than doing the work themselves, so nothing an owner or an agent
    /// asks for ever waits behind a week of captioning.
    pub enricher: Arc<std::sync::OnceLock<Enricher>>,
    /// The editing surface (spec §8.3): drafts, and committing them as new
    /// photos. Originals are never written through it.
    pub workshop: Workshop,
    /// On-disk thumbnail cache for grid previews.
    pub thumbs: ThumbnailCache,
    /// Search by meaning — empty until the owner adds a brain for it.
    pub embedder: Slot<dyn Embedder + Send + Sync>,
    /// Search by meaning over each photo's words — what a service brain
    /// gives when no picture model does the searching (`tessera_ai::words`).
    pub words: Slot<dyn tessera_ai::TextEmbedder>,
    /// Descriptions — empty until the owner adds a brain for them.
    pub captioner: Slot<dyn Captioner + Send + Sync>,
    /// Reading text in photos — empty until the owner adds a brain for it.
    pub ocr: Slot<dyn OcrReader + Send + Sync>,
    /// Tags — empty until the owner adds a brain for them.
    pub objects: Slot<dyn ObjectDetector + Send + Sync>,
    /// The brains the owner added that are doing something now, by
    /// capability (see `brains`).
    pub brains: crate::brains::Running,
    /// Where API keys for service brains are kept: the system keychain.
    pub secrets: Option<Arc<dyn crate::keychain::Keyring>>,
    /// The last enrichment tally, and when it was taken.
    ///
    /// Counting what six passes still owe means six scans of the photo table:
    /// 581 ms at fifty thousand photos, and the interface asks every time an
    /// event arrives. The number moves slowly — a batch at a time — so it is
    /// worth holding for a moment rather than recomputing per caller.
    pub enrichment: Arc<std::sync::Mutex<Option<(std::time::Instant, serde_json::Value)>>>,
    /// The analyzer backing the appearance pass (aesthetics, dominant colors,
    /// screenshot/document classification). Weight-free pixel statistics by
    /// default, so unlike the other providers it needs no feature flag.
    pub appearance: Arc<dyn AppearanceAnalyzer + Send + Sync>,
    /// The face detector — set at start unless the owner turned faces off,
    /// and `None` from the moment they do (Design Law 7). When absent, the
    /// face pass never runs. Behind a lock because faces are turned on and
    /// off while the daemon runs; read it through
    /// [`AppState::face_detector`].
    pub faces: Arc<std::sync::RwLock<Option<Arc<dyn FaceDetector + Send + Sync>>>>,
    /// How a detector is made — put here when the owner adds a faces brain
    /// (or by a test). Empty means no detector ever runs.
    pub face_loader: Arc<std::sync::RwLock<Option<FaceLoader>>>,
    /// Held by the face pass while it runs a batch, and by withdrawal while
    /// it deletes — so no batch already under way writes a face back after
    /// the owner said stop.
    pub face_pass: Arc<std::sync::Mutex<()>>,
    /// Where the key face templates are sealed under is kept — the system
    /// keychain in the daemon (see `keychain`). `None`: faces cannot be
    /// turned on, and nothing is sealed.
    pub face_keys: Option<Arc<dyn crate::keychain::Keyring>>,
    /// Why the face key could not be loaded, when it could not: faces are
    /// paused until it can.
    pub face_key_problem: Arc<std::sync::Mutex<Option<String>>>,
    /// The detector is loading — the first time, downloading its models.
    pub face_loading: Arc<std::sync::atomic::AtomicBool>,
    /// Where the library key is kept, when the library is encrypted.
    pub library_key_place: Option<String>,
    /// What opening the library had to say: it was just encrypted, or why
    /// it could not be.
    pub library_note: Option<Arc<String>>,
    /// Who may use the API (see `login`). `None` — a test's router — lets
    /// everyone in; the daemon always sets one.
    pub login: Option<crate::login::Login>,
    /// This library's presence on the network (spec §9.3), once started.
    /// Empty when sharing could not start — no network, say — which leaves
    /// everything else working and the sharing endpoints saying why.
    pub hub: Arc<std::sync::OnceLock<Arc<tessera_share::Hub<SqliteStore>>>>,
    /// Where the owner's phones send their photos (spec §5.3), answering on
    /// the hub's endpoint; set with it.
    pub phones: Arc<std::sync::OnceLock<Arc<crate::phones::PhoneDesk>>>,
    /// The loop that keeps the relay current, and what it last did.
    pub relay: crate::relay_sync::RelayHandle,
    /// Where photographs rescued from screenshots are written (spec §10.4):
    /// with the library, never in the owner's photo folders.
    pub rescued_dir: std::path::PathBuf,
    /// Where exports are written (spec §13.2): beside the library, until
    /// the owner moves one.
    pub exports_dir: std::path::PathBuf,
    /// Tessera's private homes for providers' apps — where a subscription
    /// sign-in made from the Brains screen lives, apart from any sign-in
    /// the owner has in the same app for their own use.
    pub apps_dir: std::path::PathBuf,
}

impl AppState {
    /// State with no AI at all: what the daemon starts from. Capabilities
    /// arrive as the owner adds brains for them (see `brains::apply`).
    pub fn without_brains(store: Arc<SqliteStore>, thumbs: ThumbnailCache) -> Self {
        let state = Self::new(
            store,
            thumbs,
            Arc::new(tessera_ai::MockEmbedder::new()),
            Arc::new(tessera_ai::MockCaptioner::new()),
            Arc::new(tessera_ai::MockOcrReader::new()),
            Arc::new(tessera_ai::MockObjectDetector::new()),
        );
        state.embedder.set(None);
        state.captioner.set(None);
        state.ocr.set(None);
        state.objects.set(None);
        state
    }

    /// Build state around a store, thumbnail cache, and the AI providers
    /// given — a test's, which stand for brains the owner added. Creates
    /// the event broadcast channel.
    pub fn new(
        store: Arc<SqliteStore>,
        thumbs: ThumbnailCache,
        embedder: Arc<dyn Embedder + Send + Sync>,
        captioner: Arc<dyn Captioner + Send + Sync>,
        ocr: Arc<dyn OcrReader + Send + Sync>,
        objects: Arc<dyn ObjectDetector + Send + Sync>,
    ) -> Self {
        let (events, _rx) = broadcast::channel(1024);
        // Drafts default to a scratch directory; a real daemon points the
        // workshop at the library's own storage with `with_workshop`, so
        // committed edits live beside the database, never in the owner's
        // photo folders.
        let workshop = Workshop::new(
            store.clone(),
            std::env::temp_dir().join("tessera-workshop"),
            thumbs.clone(),
        );
        Self {
            store,
            events,
            workshop,
            mcp: McpSessions::default(),
            enricher: Arc::new(std::sync::OnceLock::new()),
            thumbs,
            embedder: Slot::with(embedder),
            words: Slot::default(),
            captioner: Slot::with(captioner),
            ocr: Slot::with(ocr),
            objects: Slot::with(objects),
            brains: Default::default(),
            secrets: None,
            appearance: Arc::new(PixelAnalyzer::new()),
            enrichment: Arc::new(std::sync::Mutex::new(None)),
            faces: Arc::default(),
            face_loader: Arc::default(),
            face_pass: Arc::default(),
            face_keys: None,
            face_key_problem: Arc::default(),
            face_loading: Arc::default(),
            library_key_place: None,
            library_note: None,
            login: None,
            hub: Arc::new(std::sync::OnceLock::new()),
            phones: Arc::new(std::sync::OnceLock::new()),
            relay: Arc::default(),
            rescued_dir: std::env::temp_dir().join("tessera-rescued"),
            exports_dir: std::env::temp_dir().join("tessera-exports"),
            apps_dir: std::env::temp_dir().join("tessera-brain-apps"),
        }
    }

    /// Join the network as this library's hub (spec §9.3).
    ///
    /// The key lives beside the database as `hub.key` and is made on first
    /// start; it is the library's identity to every peer. Received photos go
    /// to `received/` beside it — never into the owner's photo folders — and
    /// what peers share with us, collected from their relays, to `mirror/`.
    /// The hub's key, kept in the library's database — encrypted with
    /// everything else, and restored with it from a backup, so peers know
    /// a restored library as the one they paired with. A key a library
    /// from before kept in `hub.key` beside the database is moved in, and
    /// the file overwritten and removed.
    pub fn hub_key(
        &self,
        file: &std::path::Path,
    ) -> Result<tessera_share::SecretKey, tessera_share::ShareError> {
        let fail = |e: tessera_core::Error| tessera_share::ShareError::Invalid(e.to_string());
        if let Some(hex) = self.store.meta(HUB_KEY).map_err(fail)? {
            return tessera_share::key_from_hex(&hex);
        }
        let key = if file.exists() {
            tessera_share::load_or_create_key(file)?
        } else {
            tessera_share::new_key()
        };
        self.store
            .set_meta(HUB_KEY, Some(&tessera_share::key_to_hex(&key)))
            .map_err(fail)?;
        if file.exists() {
            let len = std::fs::metadata(file).map(|m| m.len()).unwrap_or(32);
            let _ = std::fs::write(file, vec![0u8; len as usize]);
            let _ = std::fs::remove_file(file);
        }
        Ok(key)
    }

    /// The hub's key as a signer — for receipts and export manifests (spec
    /// §14.1). `None` until the key exists: it is made when sharing first
    /// starts, never here, so a key file from before is always moved in
    /// rather than passed over.
    pub fn signer(&self) -> Option<tessera_export::Signer> {
        let hex = self.store.meta(HUB_KEY).ok()??;
        let key = tessera_share::key_from_hex(&hex).ok()?;
        Some(tessera_export::Signer::from_bytes(&key.to_bytes()))
    }

    pub async fn start_hub(
        &self,
        library_root: &std::path::Path,
        name: String,
        network: tessera_share::Network,
    ) -> Result<(), tessera_share::ShareError> {
        let key = self.hub_key(&library_root.join("hub.key"))?;
        // What peers send, and what is kept of their shares, is sealed in
        // an encrypted library.
        if let Some(files) = self.store.file_key().map(Arc::new) {
            for dir in ["received", "mirror"] {
                tessera_core::sealed::seal_folder(&library_root.join(dir), files.clone());
            }
        }
        // The key may be new: photos taken in before it are owed receipts.
        self.nudge_enrichment();
        // The owner's phones are answered on the same endpoint, under their
        // own protocol: the same key, the same addresses, found the same way.
        let desk = crate::phones::desk(self, library_root, &name);
        // The port it had last time, so the addresses phones and peers kept
        // still lead here when mDNS cannot (a router dropping multicast).
        let port_file = library_root.join("hub.port");
        let port = std::fs::read_to_string(&port_file)
            .ok()
            .and_then(|p| p.trim().parse::<u16>().ok());
        let hub = tessera_share::Hub::start_with(
            self.store.clone(),
            key,
            tessera_share::HubConfig {
                name,
                places: tessera_share::Places {
                    thumbs: self.thumbs.clone(),
                    received: library_root.join("received"),
                    mirror: library_root.join("mirror"),
                },
                network,
                port,
            },
            vec![(tessera_sync::ALPN, Box::new(desk.handler()))],
        )
        .await?;
        if let Some(now) = hub.port().filter(|p| Some(*p) != port) {
            let _ = std::fs::write(&port_file, format!("{now}\n"));
        }
        // Photos a phone began and never finished are let go after a while.
        let sweeping = desk.clone();
        tokio::task::spawn_blocking(move || {
            let _ = sweeping.sweep(crate::phones::UNFINISHED_KEPT);
        });
        let _ = self.phones.set(desk);
        // Pairing codes are found in the public DHT unless told of another
        // (a test network, a private one).
        if let Ok(nodes) = std::env::var("TESSERA_DHT_BOOTSTRAP") {
            let nodes: Vec<String> = nodes
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .collect();
            if !nodes.is_empty() {
                hub.use_dht(nodes);
            }
        }
        let _ = self.hub.set(Arc::new(hub));
        Ok(())
    }

    /// Start keeping the relay current in the background: publish what this
    /// library shares, collect what peers share with it. Separate from
    /// [`AppState::start_hub`] for the same reason as enrichment — tests want
    /// to turn it by hand.
    pub fn start_relay_sync(&self) {
        crate::relay_sync::start(self.clone());
    }

    /// Start the enrichment worker for this state, if one is not running.
    ///
    /// Separate from construction because the worker needs the state it serves
    /// — and because tests want a state that enriches only when asked.
    pub fn start_enrichment(&self) {
        // Started only if none is: building one first and offering it to the
        // cell would leave its thread running when the cell was already
        // full — two workers on one library, each sending every photo.
        self.enricher.get_or_init(|| Enricher::start(self.clone()));
    }

    /// Tell the enrichment worker there may be new work. Silent when no worker
    /// is running, which is the normal case in tests.
    pub fn nudge_enrichment(&self) {
        if let Some(enricher) = self.enricher.get() {
            enricher.nudge();
        }
    }

    /// Write rescued photographs into the library's own storage.
    pub fn with_rescued(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.rescued_dir = dir.into();
        if let Some(key) = self.store.file_key() {
            tessera_core::sealed::seal_folder(&self.rescued_dir, Arc::new(key));
        }
        self
    }

    /// Keep providers' apps' private homes in the library's own storage.
    pub fn with_apps(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.apps_dir = dir.into();
        self
    }

    /// Write exports into the library's own storage.
    pub fn with_exports(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.exports_dir = dir.into();
        self
    }

    /// Point the editing surface at the library's own storage.
    pub fn with_workshop(mut self, root: impl Into<std::path::PathBuf>) -> Self {
        let studio = self.workshop.studio().clone();
        self.workshop =
            Workshop::new(self.store.clone(), root, self.thumbs.clone()).with_studio(studio);
        self
    }

    /// Make Studio drafts with a different provider — a generative one
    /// (spec §11). What it makes is labelled by what it says of itself.
    pub fn with_studio(mut self, studio: Arc<dyn tessera_ai::Studio>) -> Self {
        self.workshop = self.workshop.with_studio(studio);
        self
    }

    /// Swap in a different appearance analyzer (e.g. a learned aesthetic
    /// scorer). Bumping its `pass_version` re-analyzes the library.
    pub fn with_appearance(mut self, analyzer: Arc<dyn AppearanceAnalyzer + Send + Sync>) -> Self {
        self.appearance = analyzer;
        self
    }

    /// Attach a detector directly — a test's, or a stand-in.
    pub fn with_faces(self, detector: Arc<dyn FaceDetector + Send + Sync>) -> Self {
        self.set_face_detector(Some(detector));
        self
    }

    /// Say where the library key is kept, and what opening it had to say.
    pub fn with_library(mut self, key_place: Option<String>, note: Option<String>) -> Self {
        self.library_key_place = key_place;
        self.library_note = note.map(Arc::new);
        self
    }

    /// Say how a real detector is made, so faces can run.
    pub fn with_face_loader(self, loader: FaceLoader) -> Self {
        self.set_face_loader(Some(loader));
        self
    }

    /// How a detector is made, when there is a faces brain.
    pub fn face_loader(&self) -> Option<FaceLoader> {
        self.face_loader
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Put a detector loader in place, or take it away.
    pub fn set_face_loader(&self, loader: Option<FaceLoader>) {
        *self.face_loader.write().unwrap_or_else(|e| e.into_inner()) = loader;
    }

    /// Keep service brains' API keys here.
    pub fn with_secrets(mut self, keys: Arc<dyn crate::keychain::Keyring>) -> Self {
        self.secrets = Some(keys);
        self
    }

    /// Say where the face key is kept, so faces can be turned on — sealed.
    pub fn with_face_keyring(mut self, keys: Arc<dyn crate::keychain::Keyring>) -> Self {
        self.face_keys = Some(keys);
        self
    }

    /// Require a login for the API (see `login`).
    pub fn with_login(mut self, login: crate::login::Login) -> Self {
        self.login = Some(login);
        self
    }

    /// Why the face key is not loaded, if it is not for want of trying.
    /// Whether the detector is loading.
    pub fn face_loading(&self) -> bool {
        self.face_loading.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn set_face_loading(&self, loading: bool) {
        self.face_loading
            .store(loading, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn face_key_problem(&self) -> Option<String> {
        self.face_key_problem
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn set_face_key_problem(&self, problem: Option<String>) {
        *self
            .face_key_problem
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = problem;
    }

    /// The face detector, when faces are on.
    pub fn face_detector(&self) -> Option<Arc<dyn FaceDetector + Send + Sync>> {
        self.faces.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Turn faces on (with a detector) or off (`None`).
    pub fn set_face_detector(&self, detector: Option<Arc<dyn FaceDetector + Send + Sync>>) {
        *self.faces.write().unwrap_or_else(|e| e.into_inner()) = detector;
    }
}
