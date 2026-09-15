//! Watched folders (spec §5.1): the library keeps itself current.
//!
//! A hub that only changes when you ask it to is a script with a user
//! interface. The daemon watches the folders the owner pointed it at, and a
//! photo that lands on disk becomes part of the library on its own —
//! ingested, enriched, and on screen without anyone typing a path.
//!
//! Three behaviors are worth stating because they are choices, not defaults:
//!
//! - **Bursts are coalesced.** Copying a card drops hundreds of files in
//!   seconds; each one is not an event worth a pass over the library. Changes
//!   settle for a moment, then are handled together.
//! - **A file that disappears is marked missing, not deleted.** The owner
//!   moving a folder, an unmounted drive, and a deliberate deletion look
//!   identical from here, and only one of them means "throw this away".
//! - **A file that moves is followed.** Same bytes at a new path with the old
//!   path gone is one photo that moved, not a deletion and an import.
//!
//! Nothing is ever written into a watched folder. Tessera reads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use notify::{RecursiveMode, Watcher as _};

use tessera_core::{PhotoStatus, PhotoStore, SourceStore};
use tessera_index::{walk, Indexer, Outcome};

use crate::events::ServerEvent;
use crate::state::AppState;

/// How long changes must settle before the library acts on them.
const SETTLE: Duration = Duration::from_millis(1500);

/// Directories Tessera owns. If one ends up inside a watched folder, its
/// contents are the library's own bookkeeping, not the owner's photos.
const OURS: &[&str] = &["tessera-thumbnails", "tessera-edits"];

/// Filesystem news from the notify backend.
struct Changed(PathBuf);

/// Handle to the running watcher. Keep it alive for as long as the daemon
/// should keep watching; dropping it stops the thread.
#[derive(Debug)]
pub struct Watcher {
    _commands: Sender<Changed>,
}

impl Watcher {
    /// Start watching every registered source folder, and keep watching as
    /// the owner adds and removes them.
    pub fn start(state: AppState) -> tessera_core::Result<Self> {
        let (tx, rx) = mpsc::channel::<Changed>();

        let notify_tx = tx.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else {
                return;
            };
            for path in event.paths {
                // The thread decides what a path means; this callback runs on
                // the notify backend's own thread and must stay cheap.
                let _ = notify_tx.send(Changed(path));
            }
        })
        .map_err(|e| tessera_core::Error::InvalidData(format!("cannot watch folders: {e}")))?;

        std::thread::Builder::new()
            .name("tessera-watch".into())
            .spawn(move || {
                // `watcher` is moved in so it lives as long as the thread:
                // dropping a notify watcher stops delivery.
                let mut watcher = watcher;
                let mut watched: HashSet<PathBuf> = HashSet::new();
                let mut pending: HashSet<PathBuf> = HashSet::new();
                loop {
                    match rx.recv_timeout(SETTLE) {
                        Ok(Changed(path)) => {
                            if interesting(&path) {
                                pending.insert(path);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            // The watched set is read from the library rather
                            // than pushed in by the API: one source of truth,
                            // and a watcher that repairs itself if a folder
                            // was added while it was busy.
                            reconcile(&state, &mut watcher, &mut watched);
                            if !pending.is_empty() {
                                let batch: Vec<PathBuf> = pending.drain().collect();
                                handle(&state, batch);
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| {
                tessera_core::Error::InvalidData(format!("cannot start the watcher: {e}"))
            })?;

        Ok(Self { _commands: tx })
    }
}

/// Bring the set of watched directories in line with the library's list.
fn reconcile(
    state: &AppState,
    watcher: &mut notify::RecommendedWatcher,
    watched: &mut HashSet<PathBuf>,
) {
    let Ok(folders) = state.store.list_sources() else {
        return;
    };
    let wanted: HashSet<PathBuf> = folders.iter().map(|f| PathBuf::from(&f.path)).collect();

    for path in wanted.difference(watched).cloned().collect::<Vec<_>>() {
        match watcher.watch(&path, RecursiveMode::Recursive) {
            Ok(()) => {
                watched.insert(path);
            }
            // A folder that cannot be watched (unplugged, permissions) is not
            // an error to crash on; it stays in the library's list and will be
            // picked up whenever it comes back.
            Err(e) => eprintln!("watch {}: {e}", path.display()),
        }
    }
    for path in watched.difference(&wanted).cloned().collect::<Vec<_>>() {
        let _ = watcher.unwatch(&path);
        watched.remove(&path);
    }
}

/// Whether a changed path is a photo this library should care about.
fn interesting(path: &Path) -> bool {
    if !walk::is_image(path) {
        return false;
    }
    let text = path.to_string_lossy();
    if OURS.iter().any(|dir| text.contains(dir)) {
        return false;
    }
    // Copy tools write to a temporary name and rename into place; reacting to
    // the temporary file wastes a hash of a file that is about to vanish.
    !path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.') || n.ends_with(".part") || n.ends_with(".crdownload"))
}

/// Take in a settled batch of changed paths.
fn handle(state: &AppState, paths: Vec<PathBuf>) {
    let indexer = Indexer::new(state.store.as_ref()).with_thumbnails(state.thumbs.clone());
    let (mut imported, mut moved, mut unreadable, mut failed) = (0u64, 0u64, 0u64, 0u64);

    // Arrivals before departures. A move shows up as both halves in one
    // batch, and handling the departure first would announce the photo
    // missing a moment before announcing it moved — a true end state reached
    // through a false one, which is exactly what an owner watching the screen
    // would not forgive.
    let (present, gone): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.exists());

    for path in present.into_iter().chain(gone) {
        if path.exists() {
            match indexer.ingest_file(&path) {
                Ok(Outcome::Imported(id)) => {
                    imported += 1;
                    let _ = state.events.send(ServerEvent::PhotoImported {
                        id: id.0,
                        path: path.to_string_lossy().to_string(),
                    });
                }
                Ok(Outcome::Unreadable(id)) => {
                    imported += 1;
                    unreadable += 1;
                    let _ = state.events.send(ServerEvent::PhotoUnreadable {
                        id: id.0,
                        path: path.to_string_lossy().to_string(),
                    });
                }
                Ok(Outcome::Moved(id)) => {
                    moved += 1;
                    let _ = state.events.send(ServerEvent::PhotoMoved {
                        id: id.0,
                        path: path.to_string_lossy().to_string(),
                    });
                }
                Ok(Outcome::SkippedDuplicate) => {}
                Err(e) => {
                    failed += 1;
                    let _ = state.events.send(ServerEvent::PhotoFailed {
                        path: path.to_string_lossy().to_string(),
                        error: e.to_string(),
                    });
                }
            }
        } else if let Ok(Some(photo)) = state.store.find_by_path(&path.to_string_lossy()) {
            // Gone from disk. The row stays — an unplugged drive and a
            // deletion look the same from here, and only one of them means
            // the owner wanted this photo gone.
            if photo.status != PhotoStatus::Missing
                && state
                    .store
                    .set_status(photo.id, PhotoStatus::Missing)
                    .is_ok()
            {
                let _ = state.events.send(ServerEvent::PhotoMissing {
                    id: photo.id.0,
                    path: photo.file_path,
                });
            }
        }
    }

    if imported + moved + failed > 0 {
        let _ = state.events.send(ServerEvent::ScanComplete {
            imported,
            moved,
            unreadable,
            skipped: 0,
            failed,
        });
    }
    // Only new pixels need enriching, and the watcher does not do the
    // enriching: it hands the work to the scheduler and goes back to watching.
    // This thread staying free is what keeps the next photo from waiting
    // behind a week of captioning.
    if imported + moved > 0 {
        state.nudge_enrichment();
    }
}
