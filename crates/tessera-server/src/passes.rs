//! The enrichment passes (spec §6), each as **one bounded batch**.
//!
//! Nothing here decides how much work to do, or when — that is the
//! scheduler's job ([`crate::enrich`]). These functions take a batch size, do
//! at most that much, and report what they did.
//!
//! The split is the point. A pass that drains the whole library in one call
//! cannot be paced, cannot let a photo that just arrived cut ahead of a week
//! of captioning, and cannot be stopped. Every pass is incremental — each
//! keeps its own per-photo completion marker, versioned by pass — so a batch
//! resumes exactly where the last one stopped, including for photos that
//! arrived in between.

use tessera_ai::{
    AppearanceIndex, AppearanceReport, CaptionIndex, FaceIndex, FaceReport, ObjectIndex,
    ObjectReport, OcrIndex, OcrReport, RollupEngine, SemanticIndex,
};

use tessera_core::{AiBrainStore, Capability, PhotoId};

use crate::events::ServerEvent;
use crate::state::AppState;

/// What to do with each photo just before it is handed to `capability`'s
/// brain: when that brain is off this computer, record that the photo is
/// leaving (spec §12 — every photo sent is logged).
fn recorder(st: &AppState, capability: Capability) -> impl Fn(PhotoId) + '_ {
    let away = st.brains.sending(capability);
    move |id| {
        if let Some(brain) = &away {
            let _ = st.store.record_sends(brain, capability, &[id]);
        }
    }
}

/// Photos per batch for the fast passes. Small enough that a photo dropped
/// into a watched folder waits seconds rather than minutes, because each batch
/// re-reads the work list.
pub(crate) const CHEAP_BATCH: usize = 64;

/// Photos per batch for the VLM. One, deliberately: a caption can take
/// minutes, and anything else in the library should be able to overtake it
/// between photos.
pub(crate) const VLM_BATCH: usize = 1;

/// A pass's backlog, or zero if the store cannot be asked right now — a
/// progress number is not worth failing a request over.
fn count(pending: tessera_core::Result<u64>) -> u64 {
    pending.unwrap_or(0)
}

/// Semantic embeddings (spec §6 Pass 1) — first, because semantic search is
/// the first thing anyone tries on a fresh library.
pub(crate) fn embed(st: &AppState, batch: usize) -> tessera_ai::EmbedReport {
    let Some(embedder) = st.embedder.get() else {
        return tessera_ai::EmbedReport::default();
    };
    SemanticIndex::new(embedder.as_ref(), st.store.as_ref())
        .with_thumbnails(&st.thumbs)
        .index_pending_report(batch)
        .unwrap_or_default()
}

/// Search by meaning over words: each photo's portrait, embedded by the
/// search brain when it is a service.
pub(crate) fn words(st: &AppState, batch: usize) -> tessera_ai::EmbedReport {
    let Some(embedder) = st.words.get() else {
        return tessera_ai::EmbedReport::default();
    };
    let record = recorder(st, Capability::Search);
    tessera_ai::WordsIndex::new(embedder.as_ref(), st.store.as_ref())
        .sending(&record)
        .index_pending_report(batch)
        .unwrap_or_default()
}

/// Photos whose words are still waiting to be embedded.
pub(crate) fn words_pending(st: &AppState) -> u64 {
    let Some(embedder) = st.words.get() else {
        return 0;
    };
    count(tessera_ai::WordsIndex::new(embedder.as_ref(), st.store.as_ref()).pending_count())
}

/// Photos still waiting to be embedded.
pub(crate) fn embed_pending(st: &AppState) -> u64 {
    let Some(embedder) = st.embedder.get() else {
        return 0;
    };
    count(SemanticIndex::new(embedder.as_ref(), st.store.as_ref()).pending_count())
}

/// Frames of one moment become one burst. Unbatched because it is a single
/// ordered walk rather than per-photo work.
pub(crate) fn group_bursts(st: &AppState) -> u64 {
    tessera_index::grouping::group_bursts(
        st.store.as_ref(),
        tessera_index::grouping::DEFAULT_WINDOW_MS,
        tessera_index::grouping::DEFAULT_MAX_PHASH,
    )
    .unwrap_or(0) as u64
}

/// Places read off photos, re-spelled by the photos taken around them.
/// Unbatched for the same reason as grouping: every reading is weighed
/// against its neighbours, so it is one walk over all of them.
pub(crate) fn corroborate_places(st: &AppState) -> u64 {
    // Reads only what is already stored; no reader is asked anything.
    OcrIndex::new(&tessera_ai::MockOcrReader::new(), st.store.as_ref())
        .corroborate_places()
        .unwrap_or(0)
}

/// Text in the pixels, and the sensitivity auto-tiering that rides on it.
pub(crate) fn ocr(st: &AppState, batch: usize) -> OcrReport {
    let Some(reader) = st.ocr.get() else {
        return OcrReport::default();
    };
    let record = recorder(st, Capability::Text);
    OcrIndex::new(reader.as_ref(), st.store.as_ref())
        .sending(&record)
        .index_pending_with(batch, |id, regions| {
            let text = regions
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            let _ = st
                .events
                .send(ServerEvent::PhotoTextFound { id: id.0, text });
        })
        .unwrap_or_default()
}

/// Photos still waiting on OCR.
pub(crate) fn ocr_pending(st: &AppState) -> u64 {
    let Some(reader) = st.ocr.get() else {
        return 0;
    };
    count(OcrIndex::new(reader.as_ref(), st.store.as_ref()).pending_count())
}

/// How a photo looks: quality, palette, and what kind of image it is.
pub(crate) fn appearance(st: &AppState, batch: usize) -> AppearanceReport {
    AppearanceIndex::new(st.appearance.as_ref(), st.store.as_ref())
        .with_thumbnails(&st.thumbs)
        .index_pending(batch)
        .unwrap_or_default()
}

/// Photos still waiting on appearance analysis.
pub(crate) fn appearance_pending(st: &AppState) -> u64 {
    count(AppearanceIndex::new(st.appearance.as_ref(), st.store.as_ref()).pending_count())
}

/// What is in the frame, as searchable tags.
pub(crate) fn objects(st: &AppState, batch: usize) -> ObjectReport {
    let Some(detector) = st.objects.get() else {
        return ObjectReport::default();
    };
    let record = recorder(st, Capability::Tags);
    ObjectIndex::new(detector.as_ref(), st.store.as_ref())
        .with_thumbnails(&st.thumbs)
        .sending(&record)
        .index_pending(batch)
        .unwrap_or_default()
}

/// Photos still waiting on object tagging.
pub(crate) fn objects_pending(st: &AppState) -> u64 {
    let Some(detector) = st.objects.get() else {
        return 0;
    };
    count(ObjectIndex::new(detector.as_ref(), st.store.as_ref()).pending_count())
}

/// Faces — only when the owner opted in (Design Law 7). With no detector
/// attached this pass does not exist.
pub(crate) fn faces(st: &AppState, batch: usize) -> FaceReport {
    let _running = st.face_pass.lock().unwrap_or_else(|e| e.into_inner());
    // Read under the lock: withdrawal clears the detector, then waits here.
    match st.face_detector() {
        Some(detector) => FaceIndex::new(detector.as_ref(), st.store.as_ref())
            .index_pending(batch)
            .unwrap_or_default(),
        None => FaceReport::default(),
    }
}

/// Photos still waiting on the face pass; always zero when faces are off.
pub(crate) fn faces_pending(st: &AppState) -> u64 {
    match st.face_detector() {
        Some(detector) => {
            count(FaceIndex::new(detector.as_ref(), st.store.as_ref()).pending_count())
        }
        None => 0,
    }
}

/// The VLM narrative — minutes per photo, so it goes last and goes slowly.
pub(crate) fn captions(st: &AppState, batch: usize) -> u64 {
    let Some(captioner) = st.captioner.get() else {
        return 0;
    };
    let record = recorder(st, Capability::Descriptions);
    CaptionIndex::new(captioner.as_ref(), st.store.as_ref())
        .sending(&record)
        .index_pending_with(batch, |id, caption| {
            let _ = st.events.send(ServerEvent::PhotoCaptioned {
                id: id.0,
                caption: caption.to_string(),
            });
        })
        .unwrap_or(0) as u64
}

/// Photos still waiting on a description.
pub(crate) fn captions_pending(st: &AppState) -> u64 {
    let Some(captioner) = st.captioner.get() else {
        return 0;
    };
    count(CaptionIndex::new(captioner.as_ref(), st.store.as_ref()).pending_count())
}

/// Pass 4: rebuild the brain over the enriched library. Idempotent
/// wipe-and-rebuild, so re-running it is always safe.
pub(crate) fn brain(st: &AppState) {
    if let Ok(report) = RollupEngine::new(st.store.as_ref()).run() {
        let _ = st.events.send(ServerEvent::BrainUpdated {
            entities: report.entities,
            events: report.events,
            rollups: report.rollups,
        });
    }
}

/// Sign a receipt for every photo that has none (spec §14.1): the hub's
/// word that this content was taken in when it was. Returns how many were
/// signed. Does nothing until the hub has a key.
pub(crate) fn receipts(st: &AppState) -> u64 {
    use tessera_core::ReceiptStore;
    const BATCH: usize = 1_000;
    let Some(signer) = st.signer() else {
        return 0;
    };
    let mut signed = 0;
    loop {
        let Ok(owed) = st.store.photos_needing_receipt(BATCH) else {
            break;
        };
        for photo in &owed {
            let receipt = signer.receipt(&photo.content_hash, photo.imported_at);
            if st.store.put_receipt(photo.photo, &receipt).is_err() {
                return signed;
            }
            signed += 1;
        }
        if owed.len() < BATCH {
            break;
        }
    }
    signed
}
