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
//! And what never travels: the original itself. It is read, never written.
//! Committed files land in the library's own `tessera-edits` directory, not
//! in the folders the owner pointed Tessera at — Tessera does not rearrange
//! someone else's photo library.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use tessera_core::{
    EditStore, Error, PhotoId, PhotoStore, Result, SensitivityTier, VaultStore,
};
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
}

impl Workshop {
    /// Build a workshop whose drafts and committed edits live under `root`.
    pub fn new(store: Arc<SqliteStore>, root: impl Into<PathBuf>, thumbs: ThumbnailCache) -> Self {
        let root = root.into();
        Self {
            store,
            shop: EditWorkshop::new(root.join("drafts")),
            edits_dir: root.join("committed"),
            thumbs,
        }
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
        let parsed = tessera_index::edit::parse_ops(ops)?;
        let preview = self
            .shop
            .render(std::path::Path::new(&photo.file_path), &parsed)?;

        // A note beside the draft saying what it is. On disk rather than in
        // memory so a draft survives a restart, and so the drafts directory
        // is self-describing to anyone who opens it.
        let note = serde_json::json!({ "source_photo_id": photo.id.0, "ops": ops });
        std::fs::write(
            self.note_path(&preview.token),
            serde_json::to_vec_pretty(&note).unwrap_or_default(),
        )
        .map_err(|e| Error::InvalidData(format!("cannot record the draft's source: {e}")))?;

        Ok(Draft {
            url: format!("/api/edits/{}", preview.token),
            token: preview.token,
            width: preview.width,
            height: preview.height,
        })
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
        let landed = self.shop.accept(
            token,
            &self.edits_dir,
            std::path::Path::new(&source.file_path),
        )?;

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
        let _ = std::fs::remove_file(self.note_path(token));

        Ok(Committed {
            photo_id: photo_id.0,
            file_path: landed.to_string_lossy().to_string(),
        })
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
        let note =
            std::fs::read(self.note_path(token)).map_err(|_| Error::not_found("draft", token))?;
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
