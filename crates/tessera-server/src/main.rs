//! The Tessera daemon binary — the whole application in one process.
//!
//! Usage: `tessera-server [db-path] [listen-addr] [--ui <dir> | --no-ui]`
//! Defaults: `tessera.db` in the library folder (`$TESSERA_DATA`, else
//! `~/.local/share/tessera`), `127.0.0.1:4321`, and the built GUI if one can
//! be found next to the binary or in the source tree.
//!
//! Open the address it prints and Tessera is there: library, agents, and the
//! MCP endpoint all on one port, all on this machine.

use std::sync::Arc;

use tessera_core::SourceStore;
use tessera_server::{app_with_ui, AppState, ThumbnailCache};
use tessera_store::SqliteStore;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut positional = Vec::new();
    let mut ui_override: Option<String> = None;
    let mut no_ui = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ui" => ui_override = args.next(),
            "--no-ui" => no_ui = true,
            other => positional.push(other.to_string()),
        }
    }
    let db = match positional.first() {
        Some(db) => db.clone(),
        None => {
            let dir = tessera_core::config::default_data_dir();
            tessera_core::config::create_private_dir(&dir)?;
            dir.join("tessera.db").to_string_lossy().into_owned()
        }
    };
    let addr = positional
        .get(1)
        .cloned()
        .unwrap_or_else(|| "127.0.0.1:4321".to_string());

    let store = Arc::new(SqliteStore::open(&db)?);
    let thumb_dir = std::path::Path::new(&db)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("tessera-thumbnails");

    // A model that cannot load — first run with no network, a full disk — is
    // a stand-in for now, not a library that will not open. The passes record
    // which provider produced their facts, so the real model redoes the work
    // by itself on the first start where it loads.
    #[cfg(feature = "clip")]
    let embedder: Arc<dyn tessera_ai::Embedder + Send + Sync> = {
        eprintln!("loading CLIP embedder (first run downloads weights)…");
        match tessera_ai::ClipEmbedder::load() {
            Ok(clip) => Arc::new(clip),
            Err(e) => {
                eprintln!(
                    "  CLIP unavailable ({e}); semantic search runs on a stand-in until it loads"
                );
                Arc::new(tessera_ai::MockEmbedder::new())
            }
        }
    };
    #[cfg(not(feature = "clip"))]
    let embedder: Arc<dyn tessera_ai::Embedder + Send + Sync> =
        Arc::new(tessera_ai::MockEmbedder::new());

    #[cfg(feature = "moondream")]
    let captioner: Arc<dyn tessera_ai::Captioner + Send + Sync> = {
        eprintln!("loading Moondream captioner (first run downloads weights)…");
        match tessera_ai::MoondreamCaptioner::load() {
            Ok(moondream) => Arc::new(moondream),
            Err(e) => {
                eprintln!(
                    "  Moondream unavailable ({e}); captions run on a stand-in until it loads"
                );
                Arc::new(tessera_ai::MockCaptioner::new())
            }
        }
    };
    #[cfg(not(feature = "moondream"))]
    let captioner: Arc<dyn tessera_ai::Captioner + Send + Sync> =
        Arc::new(tessera_ai::MockCaptioner::new());

    #[cfg(feature = "ocr")]
    let ocr: Arc<dyn tessera_ai::OcrReader + Send + Sync> = {
        eprintln!("loading ocrs text reader (first run downloads ~20MB)…");
        match tessera_ai::OcrsReader::load() {
            Ok(ocrs) => Arc::new(ocrs),
            Err(e) => {
                eprintln!(
                    "  ocrs unavailable ({e}); text reading runs on a stand-in until it loads"
                );
                Arc::new(tessera_ai::MockOcrReader::new())
            }
        }
    };
    #[cfg(not(feature = "ocr"))]
    let ocr: Arc<dyn tessera_ai::OcrReader + Send + Sync> =
        Arc::new(tessera_ai::MockOcrReader::new());

    // Real tagging rides the embedder that is already loaded for semantic
    // search (spec §6 Pass 2): no second model, no second download. Without
    // the `clip` feature there is no real embedder to ask, so the pass falls
    // back to the mock.
    #[cfg(feature = "clip")]
    let objects: Arc<dyn tessera_ai::ObjectDetector + Send + Sync> = {
        eprintln!("preparing object tags over the CLIP embedder…");
        match tessera_ai::EmbeddingTagger::new(embedder.clone()) {
            Ok(tagger) => Arc::new(tagger),
            Err(e) => {
                eprintln!("  tagger unavailable ({e}); falling back to the mock detector");
                Arc::new(tessera_ai::MockObjectDetector::new())
            }
        }
    };
    #[cfg(not(feature = "clip"))]
    let objects: Arc<dyn tessera_ai::ObjectDetector + Send + Sync> =
        Arc::new(tessera_ai::MockObjectDetector::new());

    let library_root = std::path::Path::new(&db)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();

    let state = AppState::new(
        store,
        ThumbnailCache::new(thumb_dir, 384),
        embedder,
        captioner,
        ocr,
        objects,
    )
    // Drafts and committed edits live with the library, never in the owner's
    // photo folders (spec §8.3).
    .with_workshop(library_root.join("tessera-edits"))
    // So do photographs rescued from screenshots (spec §10.4).
    .with_rescued(library_root.join("rescued"))
    // Face templates are sealed under a key kept in the system keychain —
    // or the key file the owner named — never in the library (Design Law 7).
    .with_face_keyring(tessera_server::keychain::configured());

    // Only the owner, signed in, uses the API: the token beside the
    // database, a one-time code for the browser, and no other account on
    // this computer at all.
    let port = addr
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .unwrap_or(4321);
    let login = tessera_server::login::Login::open(&library_root, port)?;
    login.know_agents(
        state
            .store
            .agent_tokens()?
            .into_iter()
            .map(|(agent, hash, _)| (agent, hash)),
    );
    let same_user = login.same_user();
    let state = state.with_login(login);

    // The real face detector, when this build has one. It is only *able* to
    // run here: nothing loads until the owner has agreed to the consent text
    // in the app (Design Law 7), and then on every start while they have.
    #[cfg(feature = "faces")]
    let state = state.with_face_loader(std::sync::Arc::new(|| {
        let detector: std::sync::Arc<dyn tessera_ai::FaceDetector + Send + Sync> =
            std::sync::Arc::new(tessera_ai::YunetSfaceDetector::load()?);
        Ok(detector)
    }));

    // When the decoder changes, everything derived from pixels was computed
    // from the wrong pixels — a format it could not read before, or photos it
    // was reading sideways. Redo the derived layers; originals and anything a
    // person decided are untouched, and nothing is re-imported.
    {
        use tessera_core::DecodeStore;
        let store = state.store.as_ref();
        match store.processed_decoder_version() {
            Ok(seen) if seen < tessera_index::DECODER_VERSION => {
                if let Err(e) = store.reprocess_for_decoder(tessera_index::DECODER_VERSION) {
                    eprintln!("could not schedule reprocessing: {e}");
                } else if seen > 0 {
                    eprintln!(
                        "decoder v{seen} → v{}: re-reading the library's pixels",
                        tessera_index::DECODER_VERSION
                    );
                }
            }
            _ => {}
        }
    }

    // Who is doing the work, and whether any of it is a stand-in. Said before
    // the first pass runs, because "0 photos have text" means two completely
    // different things depending on the answer.
    tessera_server::faces::resume(&state);
    tessera_server::providers::report(&state);
    tessera_server::providers::adopt(&state);

    // One worker owns every enrichment pass, so nothing an owner or an agent
    // asks for ever queues behind it (spec §6: rate-limited to keep the
    // desktop usable).
    state.start_enrichment();

    // Watch the folders the owner registered, so the library keeps itself
    // current (spec §5.1). Held for the process's lifetime: dropping the
    // handle stops watching.
    let _watcher = match tessera_server::Watcher::start(state.clone()) {
        Ok(watcher) => {
            let watched = state.store.list_sources().map(|s| s.len()).unwrap_or(0);
            eprintln!("watching {watched} folder(s) for new photos");
            Some(watcher)
        }
        Err(e) => {
            eprintln!("filesystem watching unavailable ({e}); scans still work");
            None
        }
    };

    // Join the network as this library's hub (spec §9.3). Sharing is the one
    // thing here that needs the outside world, so a library with no network
    // starts without it rather than not at all.
    let network = match std::env::var("TESSERA_NETWORK").as_deref() {
        Ok("loopback") => tessera_share::Network::Loopback,
        _ => tessera_share::Network::Internet,
    };
    match state.start_hub(&library_root, hub_name(), network).await {
        Ok(()) => {
            if let Some(hub) = state.hub.get() {
                eprintln!("sharing as “{}” ({}…)", hub.name(), &hub.id()[..16]);
            }
            if network == tessera_share::Network::Internet {
                // Nobody's server in the middle (docs/sharing.md, "No one in
                // the middle"): say what this hub leans on, and whose it is.
                match tessera_relay::nat_relays() {
                    Ok(Some(relays)) => eprintln!(
                        "  found through the DHT and the local network; across routers through \
                         the {} relay(s) you named",
                        relays.len()
                    ),
                    _ => eprintln!(
                        "  found through the DHT and the local network; connections are direct \
                         (no relays named in TESSERA_NAT_RELAYS)"
                    ),
                }
            }
            // A relay named in the environment wins over the one set in the
            // app, so a packaged install can be pointed at one.
            if let Ok(relay) = std::env::var("TESSERA_RELAY") {
                use tessera_core::RelayStore;
                if let Err(e) = state.store.set_relay_addr(Some(&relay)) {
                    eprintln!("could not set the relay ({e})");
                }
            }
            state.start_relay_sync();
        }
        Err(e) => eprintln!("sharing unavailable ({e}); everything else works"),
    }

    let ui = if no_ui {
        None
    } else {
        ui_override.map(std::path::PathBuf::from).or_else(find_ui)
    };

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    match &ui {
        Some(dir) => eprintln!(
            "Tessera is at http://{addr}  (db: {db}, ui: {})",
            dir.display()
        ),
        None => eprintln!(
            "tessera-server listening on http://{addr}  (db: {db}, API only — \
             build the GUI with `npm run build` in apps/desktop, or pass --ui <dir>)"
        ),
    }
    eprintln!(
        "  sign in with `tessera open`, or at http://{addr}/login#<the code in {}>",
        library_root.join("login.code").display()
    );
    eprintln!(
        "  MCP (streamable HTTP): http://{addr}/mcp  — give each agent its own sign-in on \
         the Agents screen, sent as `Authorization: Bearer <token>`"
    );
    if !same_user {
        eprintln!(
            "  connections cannot be traced to user accounts here; the login alone keeps \
             other accounts out"
        );
    }
    axum::serve(
        listener,
        app_with_ui(state, ui).into_make_service_with_connect_info::<tessera_server::login::Peer>(),
    )
    .await?;
    Ok(())
}

/// Look for a built GUI: beside the binary first (how a release is laid out),
/// then in the source tree (how a developer runs it). Returning `None` is
/// fine — the daemon is perfectly useful as an API, and says so.
fn find_ui() -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ui"));
            // cargo run leaves the binary in target/<profile>/
            candidates.push(dir.join("../../apps/desktop/dist"));
        }
    }
    candidates.push(std::path::PathBuf::from("apps/desktop/dist"));
    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
        .map(|dir| dir.canonicalize().unwrap_or(dir))
}

/// What peers see this hub called: `TESSERA_HUB_NAME`, or the machine's name.
fn hub_name() -> String {
    std::env::var("TESSERA_HUB_NAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Tessera hub".to_string())
}
