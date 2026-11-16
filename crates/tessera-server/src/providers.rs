//! What is doing the work, said out loud (spec §5.1, §12).
//!
//! Tessera has no AI of its own: each capability is done by a brain the
//! owner added, or not at all. At startup the daemon says which, so a
//! library that shows no text is understood as one with no brain reading
//! text — not one whose photos have none. And each pass adopts its
//! provider, which makes the library redo work a different one produced,
//! so a better brain actually re-reads the library instead of trusting
//! markers left by the last.

use tessera_core::{Pass, ProviderStore};

use crate::state::AppState;

/// Print what each capability is done by: a brain, or nothing yet.
pub fn report(st: &AppState) {
    let doing = [
        (
            "descriptions",
            st.captioner.get().map(|p| p.model_id().to_string()),
        ),
        ("text", st.ocr.get().map(|p| p.provider().to_string())),
        ("tags", st.objects.get().map(|p| p.provider().to_string())),
        (
            "search",
            st.embedder.get().map(|p| p.model_id().to_string()),
        ),
        (
            "faces",
            st.face_detector().map(|p| p.provider().to_string()),
        ),
    ];
    let none = doing.iter().filter(|(_, p)| p.is_none()).count();
    eprintln!("brains:");
    for (what, provider) in &doing {
        match provider {
            Some(p) => eprintln!("  {what:<13}{p}"),
            None => eprintln!("  {what:<13}— no brain"),
        }
    }
    if none > 0 {
        eprintln!(
            "  Tessera has no AI of its own. Add a brain for what you want it to do on the \
             Brains screen: a model on this computer, or a service you connect."
        );
    }
}

/// Tell each pass who is doing it now, and re-open the work if that changed.
///
/// A pass whose provider is unknown counts as changed: facts of unknown
/// origin are exactly what this exists to stop the library from trusting
/// forever. On a new library there is nothing to redo, so this is free;
/// on an existing one it costs one pass, once.
pub fn adopt(st: &AppState) {
    let store = st.store.as_ref();
    // A pass with no brain adopts nothing: taking a brain away stops new
    // work, it does not throw away what the last one found.
    let mut passes: Vec<(Pass, String)> =
        vec![(Pass::Appearance, st.appearance.provider().to_string())];
    if let Some(reader) = st.ocr.get() {
        passes.push((Pass::Text, reader.provider().to_string()));
    }
    if let Some(detector) = st.objects.get() {
        passes.push((Pass::Objects, detector.provider().to_string()));
    }
    // Only when the owner has faces on: adopting with no detector attached
    // would throw away the face data of a library that merely turned them off.
    if let Some(faces) = st.face_detector() {
        passes.push((Pass::Faces, faces.provider().to_string()));
    }

    for (pass, provider) in passes {
        let previous = store.pass_provider(pass).ok().flatten();
        match store.adopt_provider(pass, &provider) {
            Ok(0) => {}
            Ok(reopened) => match previous {
                Some(old) => eprintln!(
                    "  {} is now read by {provider} (was {old}) — redoing {reopened} photos",
                    pass.as_str()
                ),
                None => eprintln!(
                    "  {} is now read by {provider} — redoing {reopened} photos whose \
                     previous reader is unknown",
                    pass.as_str()
                ),
            },
            Err(e) => eprintln!("  could not record the {} provider: {e}", pass.as_str()),
        }
    }
}
