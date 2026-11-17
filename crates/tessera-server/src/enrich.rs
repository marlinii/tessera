//! The enrichment scheduler: who decides what gets enriched, and when.
//!
//! One worker owns every pass. Ingest never waits on it, and it never runs
//! twice at once. Three rules shape it, and each exists because of what a real
//! library does to a naive chain:
//!
//! - **Cheap work always goes first.** Every pass is re-checked after each
//!   slice of expensive work, so a photo dropped into a watched folder is
//!   searchable in seconds even while a week of captioning is in flight.
//! - **No pass drains the library in one call.** Batches are small and each
//!   re-reads its own work list, which is also how photos that arrive
//!   mid-drain get picked up without special handling.
//! - **The slowest pass yields between photos.** A local VLM takes minutes per
//!   photo; at a thousand photos that is days. It runs one photo at a time so
//!   everything else can overtake it.
//!
//! What this replaces: passes that ran inline on the scan handler and the
//! filesystem-watcher thread, unbounded, with no mutual exclusion — so a
//! ten-thousand-photo library meant a single caption call of roughly three
//! weeks, during which the watcher could not notice a new photo, and two
//! scans could caption the same photo twice.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::events::ServerEvent;
use crate::passes::{self, CHEAP_BATCH, VLM_BATCH};
use crate::state::AppState;

/// How long the worker sleeps before looking for work nobody told it about.
/// A nudge is the normal path; this is the safety net.
const IDLE_POLL: Duration = Duration::from_secs(30);

/// The brain is rebuilt when the worker goes quiet, and at least this often
/// during long runs — so a library being captioned for days still grows its
/// events and rollups along the way.
const BRAIN_INTERVAL: Duration = Duration::from_secs(300);

/// Handle to the enrichment worker. Dropping it stops the worker.
#[derive(Debug)]
pub struct Enricher {
    wake: Sender<()>,
}

impl Enricher {
    /// Start the worker. It begins by looking for work, so a daemon restarting
    /// mid-enrichment picks up where it stopped.
    pub fn start(state: AppState) -> Self {
        let (wake, inbox) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("tessera-enrich".into())
            .spawn(move || {
                let mut last_brain = Instant::now() - BRAIN_INTERVAL;
                let mut dirty = true;
                loop {
                    // Work until there is nothing left, re-checking cheap
                    // passes between every slice of expensive work.
                    while work_slice(&state) {
                        dirty = true;
                        if last_brain.elapsed() >= BRAIN_INTERVAL {
                            settle(&state);
                            last_brain = Instant::now();
                            dirty = false;
                        }
                    }
                    if dirty {
                        settle(&state);
                        last_brain = Instant::now();
                        dirty = false;
                    }

                    match inbox.recv_timeout(IDLE_POLL) {
                        Ok(()) => {}
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    // Drain any nudges that piled up: they all mean the same
                    // thing, and the work loop below answers all of them.
                    while inbox.try_recv().is_ok() {}
                }
            })
            .expect("the enrichment worker thread starts");
        Self { wake }
    }

    /// Tell the worker there may be new work. Cheap, never blocks, and safe to
    /// call from anywhere — including from inside a pass.
    pub fn nudge(&self) {
        let _ = self.wake.send(());
    }
}

/// Do one slice of work, cheapest first. Returns whether anything happened.
///
/// The ordering *is* the policy: a photo is embedded, read, measured and
/// tagged — everything that makes it findable — before any photo anywhere
/// gets a description.
fn work_slice(st: &AppState) -> bool {
    if cheap_slice(st) {
        return true;
    }
    // Nothing cheap left anywhere: spend a little time on the expensive pass.
    let pending = passes::captions_pending(st);
    if pending == 0 {
        return false;
    }
    let _ = st.events.send(ServerEvent::CaptionStarted { pending });
    let captioned = passes::captions(st, VLM_BATCH);
    if captioned == 0 {
        return false;
    }
    let left = passes::captions_pending(st);
    if left == 0 {
        let _ = st.events.send(ServerEvent::CaptionComplete { captioned });
    }
    true
}

/// One batch of each fast pass, in order. Returns whether any did work.
///
/// No pass is asked how much work it has left. A run that claims fewer photos
/// than it asked for has emptied that backlog, which is the only thing the
/// scheduler needs to know — and counting instead cost 97 ms a pass, twelve
/// times a slice, once the library reached fifty thousand photos.
fn cheap_slice(st: &AppState) -> bool {
    let mut worked = false;

    // Receipts first: signing is microseconds a photo, and a photo's
    // receipt should not wait behind its description. Not counted as
    // work — nothing the brain is built from changes.
    passes::receipts(st);

    let embed = passes::embed(st, CHEAP_BATCH);
    if embed.taken > 0 {
        worked = true;
        if drained(embed.taken) && embed.embedded > 0 {
            let _ = st.events.send(ServerEvent::EmbedComplete {
                embedded: embed.embedded,
            });
        }
    }

    // Words after everything that writes words has had its turn in this
    // slice would be ideal; a photo whose words change later is simply
    // embedded again, so the order only saves a little work.
    if passes::words(st, CHEAP_BATCH).taken > 0 {
        worked = true;
    }

    let report = passes::ocr(st, CHEAP_BATCH);
    if report.taken > 0 {
        let _ = st.events.send(ServerEvent::OcrStarted {
            pending: report.taken,
        });
        worked = true;
        if drained(report.taken) {
            let _ = st.events.send(ServerEvent::OcrComplete {
                scanned: report.scanned,
                with_text: report.with_text,
                tiered_sensitive: report.tiered_sensitive,
            });
        }
    }

    let report = passes::appearance(st, CHEAP_BATCH);
    if report.taken > 0 {
        let _ = st.events.send(ServerEvent::AppearanceStarted {
            pending: report.taken,
        });
        worked = true;
        if drained(report.taken) {
            let _ = st.events.send(ServerEvent::AppearanceComplete {
                analyzed: report.analyzed,
                screenshots: report.screenshots,
                documents: report.documents,
                tiered_sensitive: report.tiered_sensitive,
            });
        }
    }

    let report = passes::objects(st, CHEAP_BATCH);
    if report.taken > 0 {
        let _ = st.events.send(ServerEvent::ObjectsStarted {
            pending: report.taken,
        });
        worked = true;
        if drained(report.taken) {
            let _ = st.events.send(ServerEvent::ObjectsComplete {
                scanned: report.scanned,
                tagged: report.tagged,
                labels: report.labels,
            });
        }
    }

    let report = passes::faces(st, CHEAP_BATCH);
    if report.taken > 0 {
        let _ = st.events.send(ServerEvent::FacesStarted {
            pending: report.taken,
        });
        worked = true;
        if drained(report.taken) {
            let _ = st.events.send(ServerEvent::FacesComplete {
                scanned: report.scanned,
                faces: report.faces,
                clusters: report.clusters,
            });
        }
    }

    worked
}

/// Whether a run that took this many photos emptied its backlog.
fn drained(taken: u64) -> bool {
    (taken as usize) < CHEAP_BATCH
}

/// The whole-library walks: group the frames of one moment into a burst,
/// settle each misread place against its neighbours, then rebuild the
/// knowledge derived from the result.
///
/// Neither is per-photo work, so neither belongs in a slice. Grouping used to
/// run inside one, guarded on the embed pass having just done something — and
/// that guard is only ever true *while a scan is running*. The frames of the
/// last wave landed after the final walk, the scan finished, the worker found
/// nothing left to embed, and no walk ever came back for them: a burst split
/// across the end of an import stayed split, showing as separate tiles for
/// good. Measured on a 33-photo import with three bursts in it, one frame of
/// five was orphaned this way, and only an unrelated later photo repaired it.
///
/// Running here instead means a walk always follows the work, whatever the
/// work was — and because the worker starts dirty, a daemon restart repairs a
/// library that was left half-grouped by an older build.
fn settle(st: &AppState) {
    let groups = passes::group_bursts(st);
    if groups > 0 {
        let _ = st.events.send(ServerEvent::BurstsGrouped { groups });
    }
    // Before the brain, which files photos under their place names.
    let refiled = passes::corroborate_places(st);
    if refiled > 0 {
        let _ = st.events.send(ServerEvent::PlacesCorroborated { refiled });
    }
    passes::brain(st);
}

/// What the library is still waiting on, pass by pass — the honest answer to
/// "is it done yet", including for the pass that takes days.
/// How stale a progress number may be before it is worth six table scans.
const STATUS_TTL: Duration = Duration::from_secs(3);

/// The tally, recomputed at most every [`STATUS_TTL`].
pub fn status(st: &AppState) -> Value {
    if let Ok(cache) = st.enrichment.lock() {
        if let Some((taken, value)) = cache.as_ref() {
            if taken.elapsed() < STATUS_TTL {
                return value.clone();
            }
        }
    }
    let fresh = compute_status(st);
    if let Ok(mut cache) = st.enrichment.lock() {
        *cache = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

fn compute_status(st: &AppState) -> Value {
    let embedding = passes::embed_pending(st) + passes::words_pending(st);
    let text = passes::ocr_pending(st);
    let appearance = passes::appearance_pending(st);
    let objects = passes::objects_pending(st);
    let faces = passes::faces_pending(st);
    let captions = passes::captions_pending(st);
    let unreadable = tessera_core::DecodeStore::unreadable_count(st.store.as_ref()).unwrap_or(0);
    // Which of these passes has a real model behind it. A pass run by a
    // stand-in reports "done" for every photo and finds nothing, which is
    // indistinguishable from a library with nothing to find unless the
    // library says so.
    // Null where no brain does the pass: the pass is off, not done.
    let provider = |name: Option<String>| {
        name.map(|name| json!({ "stand_in": tessera_ai::is_stand_in(&name), "name": name }))
    };
    json!({
        "pending": {
            "embedding": embedding,
            "text": text,
            "appearance": appearance,
            "objects": objects,
            "faces": faces,
            "captions": captions,
        },
        "total_pending": embedding + text + appearance + objects + faces + captions,
        "providers": {
            "embedding": provider(
                st.embedder
                    .get()
                    .map(|p| p.model_id().to_string())
                    .or_else(|| st.words.get().map(|p| p.model_id().to_string())),
            ),
            "text": provider(st.ocr.get().map(|p| p.provider().to_string())),
            "appearance": provider(Some(st.appearance.provider().to_string())),
            "objects": provider(st.objects.get().map(|p| p.provider().to_string())),
            "captions": provider(st.captioner.get().map(|p| p.model_id().to_string())),
            "faces": provider(st.face_detector().map(|f| f.provider().to_string())),
        },
        // Not pending — nothing is waiting on these. They are in the library
        // and could not be read, and they will be tried again when the decoder
        // can read them (spec §5.1).
        "unreadable": unreadable,
    })
}
