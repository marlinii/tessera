//! The enrichment chain (spec §6): everything that runs over photos once they
//! are in the library.
//!
//! One function, two callers — a scan the owner asked for, and a watched
//! folder that changed on its own. Both enrich the same way, in the same
//! order, because "how a photo gets enriched" should not depend on how it
//! arrived.
//!
//! Every pass is incremental (each keeps its own per-photo completion marker
//! versioned by pass), so running the whole chain after a two-photo change
//! costs two photos' worth of work, not a library's. Every pass is also
//! best-effort: one failing must not stop the rest, because a library that is
//! enriched nine-tenths of the way is worth more than one that gave up.

use tessera_ai::{AppearanceIndex, CaptionIndex, FaceIndex, ObjectIndex, OcrIndex, RollupEngine};

use crate::events::ServerEvent;
use crate::state::AppState;

/// Run the whole chain, in order, emitting progress on the event stream.
///
/// Blocking: the caller decides where it runs (`spawn_blocking` from a
/// handler, or the watcher's own thread).
pub fn run_all(st: &AppState) {
    bursts(st);
    ocr(st);
    appearance(st);
    objects(st);
    faces(st);
    captions(st);
    brain(st);
}

/// Frames of one moment become one burst (spec §5, Phase 1). Cheap, zero-AI,
/// and first in the chain because everything downstream is nicer when a
/// hundred shutter presses of the same scene are one thing: the owner sees a
/// burst with a keeper rather than a hundred near-identical tiles.
fn bursts(st: &AppState) {
    if let Ok(groups) = tessera_index::grouping::group_bursts(
        st.store.as_ref(),
        tessera_index::grouping::DEFAULT_WINDOW_MS,
        tessera_index::grouping::DEFAULT_MAX_PHASH,
    ) {
        if groups > 0 {
            let _ = st.events.send(ServerEvent::BurstsGrouped {
                groups: groups as u64,
            });
        }
    }
}

/// Text in the pixels. First because it is fast, and because sensitivity
/// auto-tiering (spec §9.1) should happen before anything else reads the
/// library.
fn ocr(st: &AppState) {
    let pass = OcrIndex::new(st.ocr.as_ref(), st.store.as_ref());
    let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
    if pending == 0 {
        return;
    }
    let _ = st.events.send(ServerEvent::OcrStarted { pending });
    let report = pass
        .index_pending_with(usize::MAX, |id, regions| {
            let text = regions
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            let _ = st
                .events
                .send(ServerEvent::PhotoTextFound { id: id.0, text });
        })
        .unwrap_or_default();
    let _ = st.events.send(ServerEvent::OcrComplete {
        scanned: report.scanned,
        with_text: report.with_text,
        tiered_sensitive: report.tiered_sensitive,
    });
}

/// How a photo looks: quality, palette, and whether it is a photograph at all.
/// Reads the OCR facts the previous pass wrote.
fn appearance(st: &AppState) {
    let pass = AppearanceIndex::new(st.appearance.as_ref(), st.store.as_ref());
    let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
    if pending == 0 {
        return;
    }
    let _ = st.events.send(ServerEvent::AppearanceStarted { pending });
    let report = pass.index_pending(usize::MAX).unwrap_or_default();
    let _ = st.events.send(ServerEvent::AppearanceComplete {
        analyzed: report.analyzed,
        screenshots: report.screenshots,
        documents: report.documents,
        tiered_sensitive: report.tiered_sensitive,
    });
}

/// What is in the frame, as searchable tags.
fn objects(st: &AppState) {
    let pass = ObjectIndex::new(st.objects.as_ref(), st.store.as_ref());
    let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
    if pending == 0 {
        return;
    }
    let _ = st.events.send(ServerEvent::ObjectsStarted { pending });
    let report = pass.index_pending(usize::MAX).unwrap_or_default();
    let _ = st.events.send(ServerEvent::ObjectsComplete {
        scanned: report.scanned,
        tagged: report.tagged,
        labels: report.labels,
    });
}

/// Faces — **only when the owner opted in** (Design Law 7). With no detector
/// attached this pass does not exist.
fn faces(st: &AppState) {
    let Some(detector) = st.faces.as_ref() else {
        return;
    };
    let pass = FaceIndex::new(detector.as_ref(), st.store.as_ref());
    let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
    if pending == 0 {
        return;
    }
    let _ = st.events.send(ServerEvent::FacesStarted { pending });
    let report = pass.index_pending(usize::MAX).unwrap_or_default();
    let _ = st.events.send(ServerEvent::FacesComplete {
        scanned: report.scanned,
        faces: report.faces,
        clusters: report.clusters,
    });
}

/// The VLM narrative — last of the per-photo passes because it is the slowest,
/// so the library is browsable long before descriptions land.
fn captions(st: &AppState) {
    let pass = CaptionIndex::new(st.captioner.as_ref(), st.store.as_ref());
    let pending = pass.pending().map(|p| p.len() as u64).unwrap_or(0);
    if pending == 0 {
        return;
    }
    let _ = st.events.send(ServerEvent::CaptionStarted { pending });
    let captioned = pass
        .index_pending_with(usize::MAX, |id, caption| {
            let _ = st.events.send(ServerEvent::PhotoCaptioned {
                id: id.0,
                caption: caption.to_string(),
            });
        })
        .unwrap_or(0);
    let _ = st.events.send(ServerEvent::CaptionComplete {
        captioned: captioned as u64,
    });
}

/// Pass 4: rebuild the brain over the enriched library. Idempotent
/// wipe-and-rebuild, so re-running it after every change is safe.
fn brain(st: &AppState) {
    if let Ok(report) = RollupEngine::new(st.store.as_ref()).run() {
        let _ = st.events.send(ServerEvent::BrainUpdated {
            entities: report.entities,
            events: report.events,
            rollups: report.rollups,
        });
    }
}
