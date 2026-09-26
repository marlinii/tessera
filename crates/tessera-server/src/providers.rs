//! What is actually doing the work, said out loud (spec §5.1, §12).
//!
//! Most of this daemon's passes can run on a stand-in: a weight-free
//! implementation that exists so the pipeline can be verified without
//! downloading models. That is a good thing to have and a terrible thing to
//! have silently. A library enriched by stand-ins looks exactly like a library
//! whose photos contain no text, no objects and no faces — the counts all say
//! "done", and nothing anywhere says why the results are empty.
//!
//! So two things happen at startup. The daemon reports which provider backs
//! each pass, naming the stand-ins and the flag that replaces them. And each
//! pass adopts its provider, which makes the library redo any work that a
//! different one produced — so installing the real reader actually re-reads
//! the library instead of trusting markers left by the stand-in.

use tessera_core::{Pass, ProviderStore};

use crate::state::AppState;

/// One row of the startup report.
struct Row {
    pass: &'static str,
    provider: String,
    /// What to do about it, if it turns out to be a stand-in.
    remedy: Remedy,
}

/// Why a pass is on a stand-in, which decides what the owner is told to do.
enum Remedy {
    /// The real model is not in this build: rebuild with this flag.
    Rebuild(&'static str),
    /// The real model is built in and did not load — no network on the first
    /// run, say. Rebuilding would not help, and saying so would send the
    /// owner to fix the wrong thing; the reason is in the log just above.
    Built,
    /// There is no real version yet.
    Nothing,
}

/// The remedy for a pass whose real model needs `feature`.
fn needs(feature: &'static str, built: bool) -> Remedy {
    if built {
        Remedy::Built
    } else {
        Remedy::Rebuild(feature)
    }
}

/// Every provider this daemon is running, stand-ins included.
fn rows(st: &AppState) -> Vec<Row> {
    let mut rows = vec![
        Row {
            pass: "search",
            provider: st.embedder.model_id().to_string(),
            remedy: needs("--features clip", cfg!(feature = "clip")),
        },
        Row {
            pass: "text",
            provider: st.ocr.provider().to_string(),
            remedy: needs("--features ocr", cfg!(feature = "ocr")),
        },
        Row {
            pass: "objects",
            provider: st.objects.provider().to_string(),
            remedy: needs("--features clip", cfg!(feature = "clip")),
        },
        Row {
            pass: "captions",
            provider: st.captioner.model_id().to_string(),
            remedy: needs("--features moondream", cfg!(feature = "moondream")),
        },
        Row {
            pass: "appearance",
            provider: st.appearance.provider().to_string(),
            remedy: Remedy::Nothing,
        },
    ];
    if let Some(faces) = st.faces.as_ref() {
        rows.push(Row {
            pass: "faces",
            provider: faces.provider().to_string(),
            // No flag for this one: a real detector is Phase 4 work, and
            // pretending a rebuild would fix it would be a lie.
            remedy: Remedy::Nothing,
        });
    }
    rows
}

/// Print who is doing what, and what to do about the stand-ins.
pub fn report(st: &AppState) {
    let rows = rows(st);
    let stand_ins = rows
        .iter()
        .filter(|r| tessera_ai::is_stand_in(&r.provider))
        .count();
    eprintln!("providers:");
    for row in &rows {
        if tessera_ai::is_stand_in(&row.provider) {
            let remedy = match row.remedy {
                Remedy::Rebuild(flag) => format!("  — stand-in, rebuild with {flag}"),
                Remedy::Built => "  — stand-in: the real model did not load (see above)".into(),
                Remedy::Nothing => "  — stand-in".into(),
            };
            eprintln!("  {:<11}{}{}", row.pass, row.provider, remedy);
        } else {
            eprintln!("  {:<11}{}", row.pass, row.provider);
        }
    }
    if stand_ins > 0 {
        eprintln!(
            "  {stand_ins} pass(es) are running without a real model. They will \
             produce little or nothing, and the library will redo them by itself \
             once a real one is running."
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
    let mut passes: Vec<(Pass, String)> = vec![
        (Pass::Text, st.ocr.provider().to_string()),
        (Pass::Objects, st.objects.provider().to_string()),
        (Pass::Appearance, st.appearance.provider().to_string()),
    ];
    // Only when the owner has faces on: adopting with no detector attached
    // would throw away the face data of a library that merely turned them off.
    if let Some(faces) = st.faces.as_ref() {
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
