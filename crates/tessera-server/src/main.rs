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

    let library_root = std::path::Path::new(&db)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let ui = if no_ui {
        None
    } else {
        ui_override.map(std::path::PathBuf::from).or_else(find_ui)
    };

    // Only the owner, signed in, uses the API: the token beside the
    // database, a one-time code for the browser, and no other account on
    // this computer at all. Ready before the library opens, so a locked
    // one is unlocked by its owner alone.
    let port = addr
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .unwrap_or(4321);
    let login = tessera_server::login::Login::open(&library_root, port)?;

    // The library is encrypted under a key the keychain keeps; one whose
    // key is not here waits, locked, for its recovery words.
    let library_keys = tessera_server::keychain::configured_library();
    let (store, library_note) =
        match tessera_store::open_library(std::path::Path::new(&db), library_keys.as_ref())? {
            tessera_store::Opened::Open { store, note } => (store, note),
            tessera_store::Opened::Locked { why } => {
                eprintln!("the library is locked: {why}");
                eprintln!(
                    "  sign in with `tessera open`, or at http://{addr}/login#<the code in {}>, \
                     and type its recovery words",
                    library_root.join("login.code").display()
                );
                let unlocked = tessera_server::unlock::wait_for_words(
                    &addr,
                    std::path::PathBuf::from(&db),
                    library_keys.clone(),
                    login.clone(),
                    ui.clone(),
                    why,
                )
                .await?;
                eprintln!("unlocked with its recovery words");
                (unlocked.store, unlocked.note)
            }
        };
    if let Some(note) = &library_note {
        eprintln!("  {note}");
    }
    let store = Arc::new(store);
    let thumb_dir = std::path::Path::new(&db)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("tessera-thumbnails");

    // No AI is loaded here, and nothing is fetched: each capability is done
    // by a brain the owner added, read from the library below
    // (`brains::apply`) — a service at once, a local model from disk in the
    // background.
    let encrypted = store.encrypted();
    let thumbs = ThumbnailCache::new(thumb_dir, 384).with_key(store.file_key());
    let state = AppState::without_brains(store, thumbs.clone())
        // Drafts and committed edits live with the library, never in the owner's
        // photo folders (spec §8.3).
        .with_workshop(library_root.join("tessera-edits"))
        // So do photographs rescued from screenshots (spec §10.4).
        .with_rescued(library_root.join("rescued"))
        .with_exports(library_root.join("exports"))
        .with_apps(library_root.join("brain-apps"));
    let state = state
        // Service brains' API keys live in the system keychain.
        .with_secrets(tessera_server::keychain::configured_brains())
        // Face templates are sealed under a key kept in the system keychain —
        // or the key file the owner named — never in the library (Design Law 7).
        .with_face_keyring(tessera_server::keychain::configured_faces())
        .with_library(encrypted.then(|| library_keys.place()), library_note);

    // Photos the library keeps itself — from peers, from screenshots, from
    // the workshop — are sealed in an encrypted library. Those written
    // before are sealed now, before anything else reads them: a photo is
    // moved while no pass is looking at it.
    match tessera_server::held::seal_earlier(&state.store, &library_root) {
        Ok(0) => {}
        Ok(n) => eprintln!("  sealed {n} file(s) the library kept from before it was encrypted"),
        Err(e) => eprintln!(
            "  could not seal every file the library keeps ({e}); trying again next start"
        ),
    }

    // Thumbnails made before the library was encrypted are sealed now, in
    // the background.
    if thumbs.sealed() {
        std::thread::spawn(move || match thumbs.seal_earlier() {
            Ok(0) => {}
            Ok(n) => eprintln!("  sealed {n} thumbnail(s) made before the library was encrypted"),
            Err(e) => {
                eprintln!("  could not seal earlier thumbnails ({e}); trying again next start")
            }
        });
    }
    // What was deleted goes from the write-ahead log too, every few
    // minutes — not only from the database (secure delete does that).
    {
        let store = state.store.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(300));
            loop {
                every.tick().await;
                let s = store.clone();
                let _ = tokio::task::spawn_blocking(move || s.checkpoint()).await;
            }
        });
    }

    login.know_agents(
        state
            .store
            .agent_tokens()?
            .into_iter()
            .map(|(agent, hash, _)| (agent, hash)),
    );
    let same_user = login.same_user();
    let state = state.with_login(login);

    // The real face detector, when this build has one. It loads at every
    // start unless the owner turned faces off (Design Law 7) — in the
    // background, so the first start's model download holds nothing up.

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
    // Put the owner's brains to work. Faces resume from here too, once a
    // faces brain has loaded.
    tessera_server::brains::apply(&state);
    tessera_server::faces::resume(&state);
    // Templates of people never named are destroyed on schedule.
    tessera_server::faces::keep_schedule(&state);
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
                // A firewall that drops what it did not ask for keeps the
                // owner's phones out, on the very network they share.
                let found = tessera_server::phones::firewall().zip(hub.port());
                if let Some((firewall, port)) = found {
                    let how = tessera_server::phones::let_in(firewall, port)
                        .map(|c| format!(" ({c})"))
                        .unwrap_or_default();
                    eprintln!(
                        "  this computer's firewall ({firewall}) is on: if a phone cannot pair, \
                         or a peer cannot reach this library, let UDP port {port} in{how}"
                    );
                }
            }
            if network == tessera_share::Network::Internet {
                // Nobody's server in the middle (docs/sharing.md, "No one in
                // the middle"): say what this hub leans on, and whose it is.
                match tessera_relay::nat_relays() {
                    Ok(Some(relays)) => eprintln!(
                        "  found at the addresses it gave, on the local network, and by key \
                         through the DHT, which names only its relay; across routers through \
                         the {} relay(s) you named",
                        relays.len()
                    ),
                    _ => eprintln!(
                        "  found at the addresses it gave and on the local network; by key only \
                         with a relay (the DHT names relays, never this machine's address); \
                         connections are direct (no relays named in TESSERA_NAT_RELAYS)"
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
