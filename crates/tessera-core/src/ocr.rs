//! OCR storage: text read out of the pixels (spec §6 Pass 2, §7.1 `ocr_text`).
//!
//! Like [`crate::caption`], this trait is AI-free: it stores plain text
//! produced by `tessera-ai` (the Pro tier). Signs, documents, whiteboards,
//! receipts, and (the Pure-Link launch case) equipment tags and serial
//! numbers all become keyword-searchable. Scans are versioned per photo, so
//! a stronger OCR model can re-run the pass with no re-ingest.

use serde::Serialize;

use crate::error::Result;
use crate::model::PhotoId;

/// One stored region of recognized text (usually a line).
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct OcrRegion {
    /// The photo the text was read from.
    pub photo_id: PhotoId,
    /// The recognized text.
    pub text: String,
    /// Region bounds as JSON `[x, y, w, h]` in pixels, when known.
    pub bbox: Option<String>,
    /// Recognition confidence in `0.0..=1.0`.
    pub confidence: f32,
}

/// A region to store, before it has a photo id attached.
#[derive(Clone, PartialEq, Debug)]
pub struct NewOcrRegion {
    /// The recognized text.
    pub text: String,
    /// Region bounds as JSON `[x, y, w, h]` in pixels, when known.
    pub bbox: Option<String>,
    /// Recognition confidence in `0.0..=1.0`.
    pub confidence: f32,
}

impl NewOcrRegion {
    /// A region with text only (no geometry, full confidence).
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bbox: None,
            confidence: 1.0,
        }
    }
}

/// An address as read off the face of a photo, before anything corrected it.
///
/// Kept apart from the photo's [`crate::Location`], which carries the name the
/// library settled on: the reading is the evidence, and a later look at the
/// photos around it may spell the same place better (spec §6 Pass 2).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PlaceReading {
    /// The town, as read.
    pub town: String,
    /// The county, as read, when the stamp carried one.
    pub county: Option<String>,
    /// The state, canonically spelled.
    pub state: String,
}

/// A stored reading, with what weighing it against its neighbours needs.
#[derive(Clone, PartialEq, Debug)]
pub struct StoredPlaceReading {
    /// The photo it was read off.
    pub photo_id: PhotoId,
    /// What was read.
    pub reading: PlaceReading,
    /// Where the photo was taken, from its EXIF.
    pub at: Option<(f64, f64)>,
    /// The town the photo is filed under now.
    pub place_name: Option<String>,
    /// The county and state it is filed under now.
    pub admin_area: Option<String>,
}

/// Storage for per-photo OCR results. Implementations fold recognized text
/// into full-text search, so an equipment tag is findable by keyword with
/// zero AI in the query path.
///
/// A scan is recorded even when it finds **no** text ("looked, nothing
/// there" is what keeps the pass from re-reading the whole library), and
/// re-recorded when `pass_version` moves past the stored scan.
pub trait OcrStore {
    /// Record a completed scan of `photo` at `pass_version`, replacing any
    /// previous regions.
    fn put_ocr(&self, photo: PhotoId, pass_version: i64, regions: &[NewOcrRegion]) -> Result<()>;

    /// The stored regions for a photo, in reading order.
    fn ocr_for(&self, photo: PhotoId) -> Result<Vec<OcrRegion>>;

    /// Active photos never scanned, or scanned before `pass_version`, up to
    /// `limit` (the OCR pass's work list).
    fn photos_needing_ocr(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>>;

    /// The number of those photos, counted without building the list.
    ///
    /// The interface asks this every few seconds while a library enriches.
    /// Answering it by materialising thirty-seven thousand ids and taking
    /// their length costs more than the question is worth.
    fn count_photos_needing_ocr(&self, pass_version: i64) -> Result<u64>;

    /// Number of photos with at least one region of recognized text.
    fn photos_with_text(&self) -> Result<u64>;

    /// Record the address read off `photo`, replacing any earlier reading.
    fn put_place_reading(&self, photo: PhotoId, reading: &PlaceReading) -> Result<()>;

    /// Every reading whose photo is still filed under a name read off it.
    ///
    /// Active photos outside any vault only: a vaulted photo's place is
    /// neither corrected by its neighbours nor lets them know it is there.
    fn place_readings(&self) -> Result<Vec<StoredPlaceReading>>;
}
