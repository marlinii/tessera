//! The daemon's editing surface (spec §8.3): draft, confirm, commit.
//!
//! Commit is where the care goes. A committed edit is a **new** photo, and it
//! inherits what the original knew about itself:
//!
//! - **Sensitivity travels.** An edit of a `sensitive` photo is sensitive. A
//!   caption over a bank statement is still a bank statement, and the tier is
//!   what keeps it out of shares (spec §9.1).
//! - **Time travels.** The edit inherits the original's capture moment, so it
//!   sits beside it in the timeline instead of claiming to be new.
//! - **Place travels**, because it is the same scene.
//! - **Provenance is recorded**, permanently: which photo it came from, what
//!   was done, and who asked (spec §14.1 provenance, §8.3).
//!
//! - **What made it is recorded, and written into the file.** Every kept
//!   draft gets a signed C2PA manifest (spec §14.1): what was done, by
//!   what, from which original — and, for a Studio draft, whether a
//!   trained model generated any of it (Design Law 8). The same fact goes
//!   into the library's own record, which is what badges the photo.
//!
//! And what never travels: the original itself. It is read, never written.
//! Committed files land in the library's own `tessera-edits` directory, not
//! in the folders the owner pointed Tessera at — Tessera does not rearrange
//! someone else's photo library.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use tessera_ai::{PixelStudio, Studio, StudioOp, STUDIO_OPS};
use tessera_core::{EditStore, Error, PhotoId, PhotoStore, Result, SensitivityTier, VaultStore};
use tessera_export::provenance::{self, Claim, Credentials, How};
use tessera_index::{EditWorkshop, Indexer, Outcome, ThumbnailCache};
use tessera_mcp::{Committed, Draft};
use tessera_store::SqliteStore;

/// Drafts, and the rules for turning one into a photo.
#[derive(Clone)]
pub struct Workshop {
    store: Arc<SqliteStore>,
    shop: EditWorkshop,
    /// Where committed edits are written — inside the library's own storage.
    edits_dir: PathBuf,
    thumbs: ThumbnailCache,
    /// What makes Studio drafts (spec §11): pixel arithmetic, unless the
    /// owner added a painting brain. Shared by every clone, so adding one
    /// takes effect everywhere at once.
    studio: Arc<std::sync::RwLock<Arc<dyn Studio>>>,
    /// The library's C2PA identity, made on first use from the hub key.
    credentials: Arc<std::sync::Mutex<Option<Credentials>>>,
}

/// Where the library keeps its C2PA certificate chain.
const C2PA_CHAIN: &str = "c2pa_chain";
/// How much of a JPEG's detail a Studio draft keeps.
const JPEG_QUALITY: u8 = 93;

impl Workshop {
    /// Build a workshop whose drafts and committed edits live under `root`.
    pub fn new(store: Arc<SqliteStore>, root: impl Into<PathBuf>, thumbs: ThumbnailCache) -> Self {
        let root = root.into();
        // Drafts, their notes and committed edits are sealed in an
        // encrypted library, like everything else it keeps.
        if let Some(key) = store.file_key() {
            tessera_core::sealed::seal_folder(&root, Arc::new(key));
        }
        Self {
            store,
            shop: EditWorkshop::new(root.join("drafts")),
            edits_dir: root.join("committed"),
            thumbs,
            studio: Arc::new(std::sync::RwLock::new(Arc::new(PixelStudio::new()))),
            credentials: Arc::default(),
        }
    }

    /// Make Studio drafts with `studio` instead.
    pub fn with_studio(self, studio: Arc<dyn Studio>) -> Self {
        self.set_studio(studio);
        self
    }

    /// Make Studio drafts with `studio` from now on.
    pub fn set_studio(&self, studio: Arc<dyn Studio>) {
        *self.studio.write().unwrap_or_else(|e| e.into_inner()) = studio;
    }

    /// What makes Studio drafts here.
    pub fn studio(&self) -> Arc<dyn Studio> {
        self.studio
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The library's C2PA identity: its certificate chain over the hub
    /// key, made once and kept in the library. `None` until the hub has a
    /// key — then what is kept is recorded but carries no manifest.
    pub fn credentials(&self) -> Option<Credentials> {
        let mut held = self.credentials.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_none() {
            let hex = self.store.meta("hub_key").ok()??;
            let secret = tessera_share::key_from_hex(&hex).ok()?.to_bytes();
            let kept = self.store.meta(C2PA_CHAIN).ok()?;
            *held = match kept.and_then(|chain| Credentials::from_chain(&secret, &chain)) {
                Some(credentials) => Some(credentials),
                None => {
                    let made = Credentials::make(&secret).ok()?;
                    self.store
                        .set_meta(C2PA_CHAIN, Some(made.chain_pem()))
                        .ok()?;
                    Some(made)
                }
            };
        }
        held.clone()
    }

    /// The draft file for a token, for serving it back to the owner.
    pub fn draft_path(&self, token: &str) -> Option<PathBuf> {
        self.shop.draft_path(token)
    }

    /// Render a draft over `photo_id`.
    pub fn draft(&self, photo_id: PhotoId, ops: &Value) -> Result<Draft> {
        let photo = self
            .store
            .get_photo(photo_id)?
            .filter(|p| self.store.can_see(p).unwrap_or(false))
            .ok_or_else(|| Error::not_found("photo", photo_id.0))?;
        if let Some(op) = studio_op(ops)? {
            return self.studio_draft(&photo, &op, ops);
        }
        let parsed = tessera_index::edit::parse_ops(ops)?;
        let preview = self
            .shop
            .render(std::path::Path::new(&photo.file_path), &parsed)?;

        // A note beside the draft saying what it is. On disk rather than in
        // memory so a draft survives a restart, and so the drafts directory
        // is self-describing to anyone who opens it.
        let note = serde_json::json!({ "source_photo_id": photo.id.0, "ops": ops });
        tessera_core::sealed::write(
            &self.note_path(&preview.token),
            &serde_json::to_vec_pretty(&note).unwrap_or_default(),
        )
        .map_err(|e| Error::InvalidData(format!("cannot record the draft's source: {e}")))?;

        Ok(Draft {
            url: format!("/api/edits/{}", preview.token),
            token: preview.token,
            width: preview.width,
            height: preview.height,
            generated: self.is_generated(&photo),
        })
    }

    /// Have Studio make a draft from `photo`.
    ///
    /// The provider is handed decoded pixels — the right way up — and its
    /// result is written as a draft like any other. What it said about
    /// whether a model generated the picture goes into the draft's note,
    /// and from there into everything said about the photo it may become.
    fn studio_draft(
        &self,
        photo: &tessera_core::Photo,
        op: &StudioOp,
        ops: &Value,
    ) -> Result<Draft> {
        let source = tessera_index::decode::open(std::path::Path::new(&photo.file_path))?;
        let studio = self.studio();
        let mut made = studio.make(&source, op)?;
        // Generated is for good: whatever is made from a generated picture
        // is one, however plain the tool that made it.
        made.generated |= self.is_generated(photo);

        self.shop.sweep();
        let mut hasher = blake3::Hasher::new();
        hasher.update(photo.file_path.as_bytes());
        hasher.update(ops.to_string().as_bytes());
        hasher.update(studio.name().as_bytes());
        let token = hasher.finalize().to_hex()[..16].to_string();
        let dir = self.shop.draft_dir();
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::InvalidData(format!("cannot create draft dir: {e}")))?;
        // One draft a token: an earlier render of the same request goes.
        self.shop.discard(&token);
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
            .encode_image(&made.image)
            .map_err(|e| Error::InvalidData(format!("cannot write draft: {e}")))?;
        tessera_core::sealed::write(&dir.join(format!("{token}.jpg")), &jpeg)
            .map_err(|e| Error::InvalidData(format!("cannot write draft: {e}")))?;

        let note = serde_json::json!({
            "source_photo_id": photo.id.0,
            "ops": ops,
            "studio": {
                "model": studio.name(),
                "generated": made.generated,
                "what": op.describe(),
            },
        });
        tessera_core::sealed::write(
            &self.note_path(&token),
            &serde_json::to_vec_pretty(&note).unwrap_or_default(),
        )
        .map_err(|e| Error::InvalidData(format!("cannot record the draft's source: {e}")))?;

        Ok(Draft {
            url: format!("/api/edits/{token}"),
            token,
            width: made.image.width(),
            height: made.image.height(),
            generated: made.generated,
        })
    }

    /// What a draft's note says Studio did, if Studio made it: the
    /// provider, whether it generated, and the op in words.
    pub fn studio_note(&self, token: &str) -> Option<(String, bool, String)> {
        let note: Value =
            serde_json::from_slice(&tessera_core::sealed::read(&self.note_path(token)).ok()?)
                .ok()?;
        let studio = note.get("studio")?;
        Some((
            studio["model"].as_str()?.to_string(),
            studio["generated"].as_bool()?,
            studio["what"].as_str().unwrap_or("studio").to_string(),
        ))
    }

    /// Where a draft's note lives.
    fn note_path(&self, token: &str) -> PathBuf {
        self.shop.draft_dir().join(format!("{token}.json"))
    }

    /// Accept a draft into the library as a new photo derived from its source.
    ///
    /// `by` is recorded as the author — an agent's name, or `"owner"` when the
    /// confirmation came from the GUI.
    pub fn keep(&self, token: &str, by: &str) -> Result<Committed> {
        let (source, ops_json) = self.source_of(token)?;
        let studio = self.studio_note(token);
        let generated = studio.as_ref().is_some_and(|(_, generated, _)| *generated)
            || self.is_generated(&source);
        let landed = self.shop.accept(
            token,
            &self.edits_dir,
            std::path::Path::new(&source.file_path),
        )?;

        // Say what it is, inside the file, before the library takes it in:
        // signing changes the bytes, and the library should hold the file
        // that carries its own account of itself.
        let credentialed = self.credential(&landed, &source, studio.as_ref(), generated);

        let indexer = Indexer::new(self.store.as_ref()).with_thumbnails(self.thumbs.clone());
        let photo_id = match indexer.ingest_file(&landed)? {
            Outcome::Imported(id) | Outcome::Moved(id) => id,
            // A draft Tessera just rendered that it cannot read back is a bug
            // in the renderer, not a foreign format.
            Outcome::Unreadable(id) => id,
            // The same edit committed twice is the same bytes, so ingestion
            // dedups it back to the photo the library already holds.
            Outcome::SkippedDuplicate => {
                let hash = tessera_index::hash::content_hash_file(&landed)?;
                self.store
                    .find_by_content_hash(&hash)?
                    .map(|p| p.id)
                    .ok_or_else(|| {
                        Error::InvalidData("the committed edit could not be read back".into())
                    })?
            }
        };

        // What the original knew about itself travels with the edit.
        if let Some(taken_at) = source.taken_at {
            self.store.set_taken_at(photo_id, Some(taken_at))?;
        }
        if source.sensitivity_tier != SensitivityTier::Personal {
            self.store
                .set_sensitivity(photo_id, source.sensitivity_tier)?;
        }
        if let Some(location) = self.store.get_location(source.id)? {
            self.store.set_location(photo_id, &location)?;
        }
        self.store
            .record_derivation(photo_id, source.id, &ops_json, by)?;
        self.store.mark_made(
            photo_id,
            studio.as_ref().map(|(model, _, _)| model.as_str()),
            generated,
            credentialed,
        )?;
        let _ = std::fs::remove_file(self.note_path(token));

        Ok(Committed {
            photo_id: photo_id.0,
            file_path: landed.to_string_lossy().to_string(),
        })
    }

    /// Write a signed C2PA manifest into a file about to be kept. Returns
    /// whether it could: a library with no key yet, or a format C2PA does
    /// not carry, keeps the file without one — and the record says so.
    fn credential(
        &self,
        landed: &std::path::Path,
        source: &tessera_core::Photo,
        studio: Option<&(String, bool, String)>,
        generated: bool,
    ) -> bool {
        let format = match landed.extension().and_then(|e| e.to_str()) {
            Some("jpg") => "image/jpeg",
            Some("png") => "image/png",
            _ => return false,
        };
        let Some(credentials) = self.credentials() else {
            return false;
        };
        let Ok(bytes) = tessera_core::sealed::read(landed) else {
            return false;
        };
        let source_hash = source.content_hash.to_hex();
        let how = if generated {
            How::Generated
        } else {
            How::Edited
        };
        let claim = match studio {
            Some((model, _, what)) => Claim {
                how,
                what,
                tool: model,
                source: Some(&source_hash),
            },
            None => Claim {
                how,
                what: "caption",
                tool: "tessera",
                source: Some(&source_hash),
            },
        };
        match provenance::sign(&credentials, &claim, format, &bytes) {
            Ok(signed) => tessera_core::sealed::write(landed, &signed).is_ok(),
            Err(_) => false,
        }
    }

    /// Whether a draft's source is a generated picture — so that even a
    /// caption drawn on one is offered as what it is.
    pub fn draft_from_generated(&self, token: &str) -> bool {
        self.source_of(token)
            .is_ok_and(|(source, _)| self.is_generated(&source))
    }

    /// Whether `photo` is itself a picture a model generated.
    fn is_generated(&self, photo: &tessera_core::Photo) -> bool {
        self.store
            .derivation_of(photo.id)
            .ok()
            .flatten()
            .is_some_and(|d| d.generated)
    }

    /// Throw a draft away, note and all.
    pub fn drop_draft(&self, token: &str) -> bool {
        let dropped = self.shop.discard(token);
        let _ = std::fs::remove_file(self.note_path(token));
        dropped
    }

    /// Which photo a draft was composed from, and what was applied.
    ///
    /// Read from the draft's own note rather than taken from the caller, so a
    /// token can only ever commit the edit it actually names — and only of a
    /// photo the library still holds and still shows.
    fn source_of(&self, token: &str) -> Result<(tessera_core::Photo, String)> {
        if self.shop.draft_path(token).is_none() {
            return Err(Error::not_found("draft", token));
        }
        let note = tessera_core::sealed::read(&self.note_path(token))
            .map_err(|_| Error::not_found("draft", token))?;
        let note: Value = serde_json::from_slice(&note)
            .map_err(|e| Error::InvalidData(format!("unreadable draft note: {e}")))?;
        let source_id = note
            .get("source_photo_id")
            .and_then(Value::as_i64)
            .ok_or_else(|| Error::InvalidData("draft note has no source".into()))?;
        let photo = self
            .store
            .get_photo(PhotoId(source_id))?
            .filter(|p| self.store.can_see(p).unwrap_or(false))
            .ok_or_else(|| Error::not_found("photo", source_id))?;
        let ops_json = note.get("ops").cloned().unwrap_or(Value::Null).to_string();
        Ok((photo, ops_json))
    }
}

impl tessera_mcp::Editor for Workshop {
    fn preview(&self, photo_id: PhotoId, ops: &Value) -> std::result::Result<Draft, String> {
        self.draft(photo_id, ops).map_err(|e| e.to_string())
    }

    fn commit(&self, token: &str, by: &str) -> std::result::Result<Committed, String> {
        self.keep(token, by).map_err(|e| e.to_string())
    }

    fn discard(&self, token: &str) -> bool {
        self.drop_draft(token)
    }
}

/// The Studio op in a list of ops, if it is one. Studio does one thing at
/// a time, and not mixed with ordinary edits: what a draft is has to be
/// sayable in a line.
fn studio_op(ops: &Value) -> Result<Option<StudioOp>> {
    let list: Vec<&Value> = match ops {
        Value::Array(list) => list.iter().collect(),
        one @ Value::Object(_) => vec![one],
        _ => return Ok(None),
    };
    let is_studio = |op: &&Value| {
        op["op"]
            .as_str()
            .is_some_and(|name| STUDIO_OPS.contains(&name))
    };
    if !list.iter().any(is_studio) {
        return Ok(None);
    }
    if list.len() != 1 {
        return Err(Error::InvalidData(
            "Studio does one thing at a time — restore, stylize or expand, by itself".into(),
        ));
    }
    StudioOp::parse(list[0]).map(Some)
}
