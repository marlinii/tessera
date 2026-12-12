//! Appearance storage: how a photo *looks* (spec §6 Pass 2: aesthetic
//! scoring, dominant colors, screenshot/document classification).
//!
//! Like [`crate::ocr`] and [`crate::tag`], this trait is AI-free: it stores
//! numbers and color names produced by `tessera-ai`. Two things fall out of
//! it that the rest of the app uses directly, **highlights** (ranked by
//! aesthetic score) and **color browse** ("show me the red ones"), plus one
//! privacy behavior: a photo classified as a document is auto-tiered to
//! `sensitive` (spec §9.1).

use serde::Serialize;

use crate::error::{Error, Result};
use crate::model::{PhotoId, Timestamp};

/// What kind of image this is. Photographs are the default; the other two
/// are synthetic images that happen to live in a photo library.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    /// A photograph taken with a camera.
    #[default]
    Photo,
    /// A capture of a screen (phone or desktop).
    Screenshot,
    /// A page of text: a scan, a receipt, a form, a whiteboard shot.
    Document,
}

impl MediaKind {
    /// The stable string stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Photo => "photo",
            MediaKind::Screenshot => "screenshot",
            MediaKind::Document => "document",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "photo" => MediaKind::Photo,
            "screenshot" => MediaKind::Screenshot,
            "document" => MediaKind::Document,
            other => return Err(Error::InvalidData(format!("unknown media kind: {other}"))),
        })
    }
}

/// One dominant color: a vocabulary name (searchable), the representative
/// pixel value, and how much of the frame it covers.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Swatch {
    /// Color-vocabulary name, e.g. `"teal"`: folded into full-text search.
    pub name: String,
    /// Representative color as `#rrggbb`, for painting a chip in the UI.
    pub hex: String,
    /// Share of the frame covered, in `0.0..=1.0`.
    pub fraction: f32,
}

/// Appearance facts for one photo, before a photo id is attached.
#[derive(Clone, PartialEq, Debug, Default, Serialize)]
pub struct NewAppearance {
    /// Photograph, screenshot, or document.
    pub kind: MediaKind,
    /// Focus/detail measure in `0.0..=1.0` (higher is sharper).
    pub sharpness: f32,
    /// Exposure quality in `0.0..=1.0` (higher is better exposed; both
    /// crushed blacks and blown highlights score low).
    pub exposure: f32,
    /// Color vividness in `0.0..=1.0`.
    pub colorfulness: f32,
    /// Composite aesthetic score in `0.0..=1.0`: what ranks highlights.
    pub aesthetic: f32,
    /// Dominant colors, largest share first.
    pub colors: Vec<Swatch>,
}

/// Stored appearance facts for a photo.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Appearance {
    /// The photo these facts describe.
    pub photo_id: PhotoId,
    /// Photograph, screenshot, or document.
    pub kind: MediaKind,
    /// Focus/detail measure in `0.0..=1.0`.
    pub sharpness: f32,
    /// Exposure quality in `0.0..=1.0`.
    pub exposure: f32,
    /// Color vividness in `0.0..=1.0`.
    pub colorfulness: f32,
    /// Composite aesthetic score in `0.0..=1.0`.
    pub aesthetic: f32,
    /// Dominant colors, largest share first.
    pub colors: Vec<Swatch>,
}

/// How many photos carry a color (the palette-browse view).
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct ColorCount {
    /// Color-vocabulary name.
    pub name: String,
    /// A representative hex value for the swatch chip.
    pub hex: String,
    /// Distinct photos where this color is dominant.
    pub photos: u64,
}

/// How many photos are of each kind (the overview view).
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct KindCount {
    /// Photograph, screenshot, or document.
    pub kind: MediaKind,
    /// Photos of this kind.
    pub photos: u64,
}

/// Storage for per-photo appearance facts. Unlike OCR and tags, every
/// analyzed photo gets exactly one row, so the row *is* the completion
/// marker: a newer `pass_version` marks it stale and the pass re-runs with
/// no re-ingest.
/// A forgotten gem (spec §10.4): a good photograph, old enough to have
/// been forgotten, never opened here, and what makes it more than a good
/// photograph, when anything does.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Gem {
    /// The photo.
    pub photo: PhotoId,
    /// When it was taken.
    pub taken_at: Timestamp,
    /// The trip or gathering it was taken at, when it was one.
    pub occasion: Option<String>,
    /// Whether a real caption says people are in it.
    pub people: bool,
}

pub trait AppearanceStore {
    /// Record appearance facts for `photo` at `pass_version`, replacing any
    /// previous analysis.
    fn put_appearance(
        &self,
        photo: PhotoId,
        pass_version: i64,
        appearance: &NewAppearance,
    ) -> Result<()>;

    /// The stored appearance facts for a photo, if it has been analyzed.
    fn appearance_for(&self, photo: PhotoId) -> Result<Option<Appearance>>;

    /// Active photos never analyzed, or analyzed before `pass_version`, up
    /// to `limit` (the appearance pass's work list).
    fn photos_needing_appearance(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>>;

    /// The number of those photos, counted without building the list.
    fn count_photos_needing_appearance(&self, pass_version: i64) -> Result<u64>;

    /// The best-looking photographs, highest aesthetic score first.
    /// Screenshots, documents, and vaulted photos never appear here: a
    /// highlight reel is photographs the owner would actually show.
    fn best_photos(&self, limit: usize) -> Result<Vec<PhotoId>>;

    /// Note that the owner opened `photo` at `at`.
    fn record_view(&self, photo: PhotoId, at: Timestamp) -> Result<()>;

    /// Forgotten gems (spec §10.4), best first: photographs among the
    /// library's best quarter, taken before `taken_before`, never opened
    /// here. Those at a trip or gathering, or with people in them, come ahead
    /// of the rest. Never work (a job's photos are not memories to
    /// resurface), never sensitive, one frame per burst, and at most two
    /// from any one day, so one good afternoon does not fill the list.
    fn forgotten_gems(&self, taken_before: Timestamp, limit: usize) -> Result<Vec<Gem>>;

    /// Photographs taken on this calendar day in earlier years ("On this
    /// day", spec §10.4), newest year first, the best-looking first within
    /// a year, at most `per_year` of each, one frame per burst. The day is
    /// the camera's own date: capture times are its wall clock.
    ///
    /// The same things stay out as from highlights (screenshots, documents,
    /// vaulted), and so does anything tiered sensitive: a memory surfaced
    /// unasked should not be a scan of a passport. A photo the appearance
    /// pass has not reached yet is let in, so this works before it runs.
    fn on_this_day(
        &self,
        month: u32,
        day: u32,
        before_year: i32,
        per_year: usize,
    ) -> Result<Vec<(i32, PhotoId)>>;

    /// Dominant colors across the library with photo counts, most-used
    /// first. Vaulted photos are excluded (Design Law 6).
    fn color_counts(&self, limit: usize) -> Result<Vec<ColorCount>>;

    /// How many photos of each kind, most-common first. Vaulted excluded.
    fn kind_counts(&self) -> Result<Vec<KindCount>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_str_roundtrip() {
        for k in [MediaKind::Photo, MediaKind::Screenshot, MediaKind::Document] {
            assert_eq!(MediaKind::parse(k.as_str()).unwrap(), k);
        }
        assert!(MediaKind::parse("painting").is_err());
        assert_eq!(MediaKind::default(), MediaKind::Photo);
    }
}
